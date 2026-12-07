//! Capture topology validation and end-to-end correlation.

use tramex_tools::interface::parse_config::Technology;
use tramex_tools::interface::types::SourceLog;

use crate::capture::Capture;
use crate::ngap::{Calibration, ngap_match};
use crate::radio::{RadioObservation, extract_radio, radio_match};

/// Optional manually supplied clock offsets, in milliseconds.
#[derive(Clone, Copy, Debug, Default)]
pub struct Offsets {
    /// UE clock correction added to UE times.
    pub ue_ms: Option<i64>,
    /// MME clock correction added to MME times.
    pub mme_ms: Option<i64>,
}

/// Reciprocal index pairing between two original capture event arrays.
#[derive(Debug)]
pub struct Pairing {
    /// Left-event to right-event index.
    pub left_to_right: Vec<Option<usize>>,
    /// Right-event to left-event index.
    pub right_to_left: Vec<Option<usize>>,
    /// Left events with ambiguous candidate sets.
    pub left_ambiguous: Vec<bool>,
    /// Right events with ambiguous candidate sets.
    pub right_ambiguous: Vec<bool>,
}

impl Pairing {
    pub(crate) fn new(left_len: usize, right_len: usize) -> Self {
        Self {
            left_to_right: vec![None; left_len],
            right_to_left: vec![None; right_len],
            left_ambiguous: vec![false; left_len],
            right_ambiguous: vec![false; right_len],
        }
    }
}

/// Complete correlation result indexed to original capture events.
#[derive(Debug)]
pub struct Correlation {
    /// Applied UE display offset.
    pub ue_offset_ms: i64,
    /// Applied MME display offset.
    pub mme_offset_ms: i64,
    /// Uplink radio calibration.
    pub ul: Option<Calibration>,
    /// Downlink radio calibration.
    pub dl: Option<Calibration>,
    /// Core NGAP calibration.
    pub core: Option<Calibration>,
    /// Number of slots in one radio frame.
    pub slots_per_frame: u8,
    /// UE radio observations indexed by capture event.
    pub ue_radio: Vec<Option<RadioObservation>>,
    /// gNB radio observations indexed by capture event.
    pub gnb_radio: Vec<Option<RadioObservation>>,
    /// Resolved UE hyper-frame numbers indexed by capture event.
    pub ue_hfn: Vec<Option<u32>>,
    /// Resolved gNB hyper-frame numbers indexed by capture event.
    pub gnb_hfn: Vec<Option<u32>>,
    /// Radio pairing, left gNB and right UE.
    pub radio: Pairing,
    /// NGAP pairing, left gNB and right MME.
    pub ngap: Pairing,
}

/// Correlate the three node captures.
///
/// # Errors
/// Returns a payload-free error when capture roles, cell metadata, numerologies, or clock calibration are invalid.
pub fn correlate(gnb: &Capture, ue: &Capture, mme: &Capture, offsets: Offsets) -> Result<Correlation, String> {
    if gnb.source != SourceLog::ENB || ue.source != SourceLog::UE || mme.source != SourceLog::MME {
        return Err("captures must be supplied in gNB, UE, MME roles".to_owned());
    }
    for value in [offsets.ue_ms, offsets.mme_ms].into_iter().flatten() {
        if value.unsigned_abs() > (i64::MAX / 4) as u64 {
            return Err("manual clock offset is outside supported bounds".to_owned());
        }
    }
    let Some(dl_mu) = gnb.metadata.dl_mu.filter(|mu| matches!(*mu, 0 | 1)) else {
        return Err("gNB capture must declare NR downlink numerology 0 or 1".to_owned());
    };
    if gnb.metadata.technology != Technology::NR {
        return Err("gNB capture is not declared as NR".to_owned());
    }
    if ue.metadata.technology == Technology::LTE {
        return Err("UE capture is LTE while the gNB capture is NR".to_owned());
    }
    if let Some(ue_mu) = ue.metadata.dl_mu
        && ue_mu != dl_mu
    {
        return Err("UE and gNB downlink numerologies differ".to_owned());
    }
    if let (Some(a), Some(b)) = (gnb.metadata.pci, ue.metadata.pci)
        && a != b
    {
        return Err("UE and gNB PCI metadata differ".to_owned());
    }
    if let (Some(a), Some(b)) = (gnb.metadata.arfcn, ue.metadata.arfcn)
        && a != b
    {
        return Err("UE and gNB frequency metadata differ".to_owned());
    }
    if [gnb.ul_mu, ue.ul_mu].into_iter().flatten().any(|mu| mu != dl_mu) {
        return Err("UE and gNB uplink numerologies differ from the downlink grid".to_owned());
    }
    let slots_per_frame = 10u8 << dl_mu;
    let ue_radio = extract_radio(ue, slots_per_frame);
    let gnb_radio = extract_radio(gnb, slots_per_frame);
    for (capture, radio) in [(gnb, &gnb_radio), (ue, &ue_radio)] {
        let mut cells = radio.iter().flatten().filter_map(|obs| obs.local_cell).collect::<Vec<_>>();
        cells.sort_unstable();
        cells.dedup();
        if cells.len() > 1 {
            return Err(format!("{} capture has more than one observed local cell", capture.basename));
        }
    }
    let (radio, ul, dl, ue_hfn, gnb_hfn) = radio_match(gnb, ue, &gnb_radio, &ue_radio, slots_per_frame, offsets.ue_ms)?;
    let (ngap, core) = ngap_match(gnb, mme, offsets.mme_ms)?;
    let ue_offset_ms = offsets.ue_ms.unwrap_or(match (ul, dl) {
        (Some(a), Some(b)) => (a.center_ms + b.center_ms) / 2,
        (Some(a), None) => a.center_ms,
        (None, Some(b)) => b.center_ms,
        (None, None) => 0,
    });
    let mme_offset_ms = offsets.mme_ms.or(core.map(|c| c.center_ms)).unwrap_or(0);
    Ok(Correlation {
        ue_offset_ms,
        mme_offset_ms,
        ul,
        dl,
        core,
        slots_per_frame,
        ue_radio,
        gnb_radio,
        ue_hfn,
        gnb_hfn,
        radio,
        ngap,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time(ms: i64) -> String {
        format!("00:{:02}:{:02}.{:03}", ms / 60000, (ms / 1000) % 60, ms % 1000)
    }

    fn phy(direction: &str, ue: &str, frame: u16, slot: u8, channel: &str, ms: i64, tb: u32) -> String {
        format!(
            "{} [PHY] {} {} {} 479f {:>5}.{} {}: harq=0 prb=3 symb=0:14 k1=2 CW0: tb_len={} mod=2 rv_idx=0 crc=OK ack=1\n",
            time(ms),
            direction,
            ue,
            if ue == "019f" { "01" } else { "00" },
            frame,
            slot,
            channel,
            tb
        )
    }

    fn pdu(direction: &str, ms: i64, procedure: u8) -> String {
        format!(
            "{} [NGAP] {} 0080 003d 127.0.0.1:38412 Test message\n  initiatingMessage: {{\n    procedureCode: {},\n    value: \"v{}\"\n  }}\n",
            time(ms),
            direction,
            procedure,
            procedure
        )
    }

    fn cell() -> &'static str {
        "# Cell 0x01: nr_arfcn=632628 pci=500 mode=TDD n_rb_dl=51 n_rb_ul=51 dl_mu=1 ul_mu=1\n"
    }

    #[test]
    fn end_to_end_synthetic_correlation() {
        let mut g = Vec::new();
        let mut u = Vec::new();
        let mut m = Vec::new();
        for i in 0..3u16 {
            let frame = i + 1;
            let base = 1000 + i64::from(i) * 10;
            g.push(phy("UL", "0001", frame, 0, "PUSCH", base, 100 + u32::from(i)));
            u.push(phy("UL", "019f", frame, 0, "PUSCH", base + 4, 100 + u32::from(i)));
            g.push(phy("DL", "0001", frame, 10, "PDSCH", base + 5, 200 + u32::from(i)));
            u.push(phy("DL", "019f", frame, 10, "PDSCH", base + 2, 200 + u32::from(i)));
            g.push(pdu("TO", 2000 + i64::from(i) * 10, i as u8 + 1));
            m.push(pdu("FROM", 2005 + i64::from(i) * 10, i as u8 + 1));
        }
        let gnb = Capture::parse(SourceLog::ENB, "g.log".to_owned(), format!("{}{}", cell(), g.concat())).unwrap();
        let ue = Capture::parse(SourceLog::UE, "u.log".to_owned(), format!("{}{}", cell(), u.concat())).unwrap();
        let mme = Capture::parse(SourceLog::MME, "m.log".to_owned(), m.concat()).unwrap();
        let result = correlate(&gnb, &ue, &mme, Offsets::default()).unwrap();
        assert_eq!(result.ul.unwrap().center_ms, -4);
        assert_eq!(result.dl.unwrap().center_ms, 3);
        assert_eq!(result.core.unwrap().center_ms, -5);
        assert_eq!(result.radio.left_to_right.iter().filter(|v| v.is_some()).count(), 6);
        assert_eq!(result.ngap.left_to_right.iter().filter(|v| v.is_some()).count(), 3);
        assert!(result.radio.left_ambiguous.iter().all(|v| !*v));
    }

    #[test]
    fn missing_automatic_evidence_requests_manual_offsets() {
        let row = phy("UL", "0001", 1, 0, "PUSCH", 1000, 100);
        let gnb = Capture::parse(SourceLog::ENB, "g.log".to_owned(), format!("{}{}", cell(), row)).unwrap();
        let ue = Capture::parse(
            SourceLog::UE,
            "u.log".to_owned(),
            format!("{}{}", cell(), phy("UL", "019f", 1, 0, "PUSCH", 1004, 100)),
        )
        .unwrap();
        let mme = Capture::parse(SourceLog::MME, "m.log".to_owned(), pdu("FROM", 1000, 1)).unwrap();
        let err = correlate(&gnb, &ue, &mme, Offsets::default()).unwrap_err();
        assert!(err.contains("--ue-offset-ms"));
    }
}
