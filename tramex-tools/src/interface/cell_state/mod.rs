//! Cell and UE state tracked while traces are replayed in order.
//!
//! The state is split in sections (PDCCH, RRC, bearers, identity, RAN config), each one updated trace by
//! trace. At any point of the replay a section holds the configuration in force for the trace being
//! processed, so consumers can resolve what they need when an event is added. Sections that panels
//! navigate back in time (RRC, bearers, identity, RAN config) also keep a [`History`] by trace index.

pub mod bearers;
pub mod identity;
pub mod pdcch;
pub mod ran_config;
pub mod rrc;

use crate::data::Trace;
use crate::interface::parse_config::FileMetadata;
pub use bearers::BearerSection;
pub use identity::IdentitySection;
pub use pdcch::PdcchSection;
pub use ran_config::RanConfigSection;
pub use rrc::RrcSection;

/// Values of a section by trace index, in increasing index order
#[derive(Debug, Clone)]
pub struct History<T>(Vec<(usize, T)>);

impl<T> Default for History<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> History<T> {
    /// Record the value in force from trace `index`. Entries must be pushed in order: an entry at the
    /// same index replaces the previous one, an older index is ignored (trace already processed).
    pub fn push(&mut self, index: usize, value: T) {
        match self.0.last_mut() {
            Some((last, v)) if *last == index => *v = value,
            Some((last, _)) if *last > index => {}
            _ => self.0.push((index, value)),
        }
    }

    /// Value in force at trace `index` (the last entry at or before it)
    pub fn at(&self, index: usize) -> Option<&T> {
        let pos = self.0.partition_point(|(i, _)| *i <= index);
        pos.checked_sub(1).map(|i| &self.0[i].1)
    }

    /// Most recent value
    pub fn latest(&self) -> Option<&T> {
        self.0.last().map(|(_, v)| v)
    }

    /// Whether trace `index` itself changed the value
    pub fn changed_at(&self, index: usize) -> bool {
        self.0.binary_search_by_key(&index, |(i, _)| *i).is_ok()
    }
}

/// Cell-wide and per-UE state, in sections
#[derive(Debug, Clone, Default)]
pub struct CellState {
    /// PDCCH search spaces and CORESETs (MIB, SIB1, RRC)
    pub pdcch: PdcchSection,
    /// RRC connection state
    pub rrc: RrcSection,
    /// SRB / DRB state
    pub bearers: BearerSection,
    /// NAS identity information
    pub identity: IdentitySection,
    /// SIB fields and NSSAI
    pub ran_config: RanConfigSection,
}

impl CellState {
    /// Reset the state from the file metadata
    pub fn set_metadata(&mut self, metadata: &FileMetadata) {
        *self = Self::default();
        self.pdcch.set_metadata(metadata);
        self.rrc.set_technology(metadata.technology);
    }

    /// Forget everything
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Update the state with the trace at `index`. Must be called on traces in order.
    ///
    /// The PDCCH section takes the rows of every Node: a SIB1 describes the same cell and per-UE
    /// configurations are kept per Node. In a merged log the other sections only take Backbone rows,
    /// as the gNB Capture alone would.
    pub fn apply(&mut self, trace: &Trace, index: usize) {
        self.pdcch.apply(trace);
        if !trace.is_backbone() {
            return;
        }
        self.rrc.apply(trace, index);
        self.bearers.apply(trace, index);
        self.identity.apply(trace, index);
        self.ran_config.apply(trace, index);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::missing_panics_doc)]
    use super::*;
    use crate::data::AdditionalInfos;
    use crate::interface::association::TraceRelation;
    use crate::interface::interface_file::merged::MergedContext;
    use crate::interface::layer::Layer;
    use crate::interface::parser::parser_rrc::RRCInfos;
    use crate::interface::types::{Direction, SourceLog};

    #[test]
    fn history_lookup_and_replace() {
        let mut h = History::default();
        assert_eq!(h.at(3), None);
        h.push(2, 'a');
        h.push(5, 'b');
        h.push(5, 'c');
        h.push(1, 'z'); // older: ignored
        assert_eq!(
            (h.at(1), h.at(2), h.at(4), h.at(9)),
            (None, Some(&'a'), Some(&'a'), Some(&'c'))
        );
        assert!(h.changed_at(5) && !h.changed_at(4));
        assert_eq!(h.latest(), Some(&'c'));
    }

    fn ue_row(layer: Layer, canal_msg: &str, text: Vec<String>) -> Trace {
        Trace {
            timestamp: 0,
            layer,
            direction: Direction::DL,
            ue_id: Some(1),
            additional_infos: AdditionalInfos::RRCInfos(RRCInfos {
                direction: Direction::DL,
                canal: "BCCH-NR".into(),
                canal_msg: canal_msg.into(),
            }),
            text: Some(text),
            binary: None,
            relation: TraceRelation::default(),
            merged: Some(Box::new(MergedContext {
                node: SourceLog::UE,
                line: 40,
                counterpart: None,
                fields: Vec::new(),
            })),
        }
    }

    #[test]
    fn a_sib1_of_the_ue_capture_gives_the_cell_its_common_search_spaces() {
        let mut state = CellState::default();
        // CORESET0 comes from the gNB header of the merged log (enb-export.log)
        state.set_metadata(&FileMetadata {
            pci: Some(500),
            dl_mu: Some(1),
            ssb_mu: Some(1),
            coreset0_prb: Some((3, 48)),
            coreset0_idx: Some(10),
            ..Default::default()
        });
        assert!(state.pdcch.cells(Some(SourceLog::UE), Some(1), 1, 0, 4).is_empty());
        // SIB1 of ue-export.log (lines 40-232): commonSearchSpaceList has search space 1 on CORESET0
        let capture = include_str!("../../../tests/full/ue-export.log");
        let sib1: Vec<String> = capture.lines().skip(39).take(193).map(String::from).collect();
        state.apply(&ue_row(Layer::RRC, "SIB1", sib1), 0);
        assert!(!state.pdcch.cells(Some(SourceLog::UE), Some(1), 1, 0, 4).is_empty());
    }
}
