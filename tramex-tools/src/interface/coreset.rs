//! CORESET0 and PDCCH CCE-to-resource mapping (TS 38.213 §13, TS 38.211 §7.3.2.2)

use crate::interface::parse_config::FileMetadata;

/// REGs per CCE, and REG bundle size L of CORESET0
const REGS_PER_CCE: u16 = 6;
/// Interleaver size R of CORESET0
const INTERLEAVER_SIZE: u16 = 2;

/// CORESET0 as configured by the MIB (`pdcch-ConfigSIB1.controlResourceSetZero`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Coreset0 {
    /// First PRB on the carrier
    pub prb_start: u16,
    /// Number of PRBs
    pub n_rb: u16,
    /// Number of OFDM symbols, assumed to start at symbol 0 (searchSpaceZero first symbol)
    pub n_symb: u16,
    /// Interleaver shift, equal to the PCI
    pub n_shift: u16,
}

impl Coreset0 {
    /// Build CORESET0 from the `coreset0_prb` / `coreset0_idx` header fields.
    ///
    /// The duration comes from TS 38.213 Tables 13-1 (SSB/PDCCH 15/15 kHz) and 13-4 (30/30 kHz);
    /// other SCS combinations are not supported. The table PRB count must match `coreset0_prb`.
    pub fn from_metadata(metadata: &FileMetadata) -> Option<Self> {
        let (prb_start, n_rb) = metadata.coreset0_prb?;
        let (table_rb, n_symb) = match (metadata.ssb_mu?, metadata.dl_mu?, metadata.coreset0_idx?) {
            (0, 0, 0..=2) | (1, 1, 0..=4) => (24, 2),
            (0, 0, 3..=5) | (1, 1, 5..=9) => (24, 3),
            (0, 0, 6..=8) | (1, 1, 10..=12) => (48, 1),
            (0, 0, 9..=11) | (1, 1, 13..=15) => (48, 2),
            (0, 0, 12..=14) => (48, 3),
            _ => return None,
        };
        (table_rb == n_rb).then_some(Self {
            prb_start,
            n_rb,
            n_symb,
            n_shift: metadata.pci?,
        })
    }

    /// (PRB, symbol) cells of a PDCCH using `al` CCEs from `cce_index`.
    ///
    /// CORESET0 is interleaved with L=6, R=2, n_shift=PCI; REGs are numbered time-first.
    pub fn pdcch_cells(&self, cce_index: u16, al: u16) -> impl Iterator<Item = (u16, u16)> + '_ {
        let n_bundles = self.n_rb * self.n_symb / REGS_PER_CCE;
        let c = n_bundles / INTERLEAVER_SIZE;
        (cce_index..cce_index.saturating_add(al))
            .filter(move |&cce| cce < n_bundles)
            .flat_map(move |cce| {
                let (r, col) = (cce % INTERLEAVER_SIZE, cce / INTERLEAVER_SIZE);
                let bundle = (r * c + col + self.n_shift) % n_bundles;
                (bundle * REGS_PER_CCE..(bundle + 1) * REGS_PER_CCE)
                    .map(move |reg| (self.prb_start + reg / self.n_symb, reg % self.n_symb))
            })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::missing_panics_doc)]
    use super::*;

    fn coreset0(prb: (u16, u16), idx: u8, pci: u16) -> Option<Coreset0> {
        Coreset0::from_metadata(&FileMetadata {
            pci: Some(pci),
            dl_mu: Some(1),
            ssb_mu: Some(1),
            coreset0_prb: Some(prb),
            coreset0_idx: Some(idx),
            ..Default::default()
        })
    }

    #[test]
    fn table_13_4_index_10_is_48_rb_one_symbol() {
        let cs = coreset0((3, 48), 10, 500).unwrap();
        assert_eq!((cs.n_rb, cs.n_symb, cs.n_shift), (48, 1, 500));
        assert_eq!(coreset0((3, 24), 10, 500), None); // PRB count disagrees with the table
    }

    #[test]
    fn interleaved_cce_mapping() {
        // gnb-64.log: coreset0_prb=0:48 idx=10 pci=200, "ss_id=0 cce_index=0 al=4"
        // 8 bundles, C=4, shift=200%8=0 -> bundles 0,4,1,5
        let cs = coreset0((0, 48), 10, 200).unwrap();
        let prbs: Vec<u16> = cs.pdcch_cells(0, 4).map(|(prb, _)| prb).collect();
        let expected: Vec<u16> = [0..6, 24..30, 6..12, 30..36].into_iter().flatten().collect();
        assert_eq!(prbs, expected);
        assert!(cs.pdcch_cells(0, 4).all(|(_, symb)| symb == 0));
    }

    #[test]
    fn two_symbol_coreset_is_time_first() {
        // idx 13: 48 RB x 2 symbols; each 6-REG bundle spans 3 PRBs x 2 symbols
        let cs = coreset0((0, 48), 13, 0).unwrap();
        let cells: Vec<_> = cs.pdcch_cells(0, 1).collect();
        assert_eq!(cells, vec![(0, 0), (0, 1), (1, 0), (1, 1), (2, 0), (2, 1)]);
    }
}
