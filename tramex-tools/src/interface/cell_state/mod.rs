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
    pub fn apply(&mut self, trace: &Trace, index: usize) {
        self.pdcch.apply(trace);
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
}
