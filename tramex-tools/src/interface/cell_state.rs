//! Cell and UE configuration tracked while traces are replayed in order.
//!
//! The state is updated trace by trace, so at any point it is the configuration in force for the
//! trace being processed: consumers resolve what they need when an event is added, no history needed.

use crate::data::{AdditionalInfos, Trace};
use crate::interface::coreset::{Coreset, PdcchConfig, initial_bwp_start};
use crate::interface::parse_config::FileMetadata;
use std::collections::HashMap;

/// Cell-wide configuration (MIB, SIB1) and per-UE configuration (RRC setup / reconfiguration)
#[derive(Debug, Clone, Default)]
pub struct CellState {
    /// PCI: default interleaver shift of RRC-configured CORESETs
    pci: Option<u16>,
    /// First PRB of the initial DL BWP, from SIB1
    bwp_start: u16,
    /// Cell-wide PDCCH configuration, seeded with search space 0 / CORESET0 from the MIB
    cell_pdcch: PdcchConfig,
    /// True once a SIB1 has been applied (it is broadcast repeatedly and rarely changes)
    sib1_seen: bool,
    /// Per-UE PDCCH configuration, overriding the cell-wide one
    ue_pdcch: HashMap<u64, PdcchConfig>,
}

impl CellState {
    /// Reset the state from the file metadata: CORESET0 and search space 0 come from the MIB
    pub fn set_metadata(&mut self, metadata: &FileMetadata) {
        *self = Self {
            pci: metadata.pci,
            ..Self::default()
        };
        if let Some(coreset0) = Coreset::coreset0(metadata) {
            // Search space 0 always uses CORESET0; its first symbol is assumed to be 0
            // (the real value comes from the searchSpaceZero table)
            self.cell_pdcch.search_spaces.insert(0, (0, 0));
            self.cell_pdcch.coresets.insert(0, coreset0);
        }
    }

    /// Forget everything
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Update the state with a trace. Must be called on traces in order.
    pub fn apply(&mut self, trace: &Trace) {
        let AdditionalInfos::RRCInfos(rrc) = &trace.additional_infos else {
            return;
        };
        let msg = rrc.canal_msg.as_str();
        let is_sib1 = msg.eq_ignore_ascii_case("SIB1");
        let is_setup = msg.eq_ignore_ascii_case("RRC setup");
        if (is_sib1 && self.sib1_seen) || !(is_sib1 || is_setup || msg.eq_ignore_ascii_case("RRC reconfiguration")) {
            return;
        }
        let Some(json) = trace.parse_asn1_to_json() else {
            return;
        };
        if is_sib1 {
            self.sib1_seen = true;
            self.bwp_start = initial_bwp_start(&json).unwrap_or(0);
            self.cell_pdcch.apply_rrc(&json, self.bwp_start, self.pci);
        } else if let Some(ue) = trace.ue_id {
            // RRC setup starts a new configuration; a reconfiguration is a delta on the current one
            let cfg = self.ue_pdcch.entry(ue).or_default();
            if is_setup {
                *cfg = PdcchConfig::default();
            }
            cfg.apply_rrc(&json, self.bwp_start, self.pci);
        }
    }

    /// (PRB, symbol) cells of a PDCCH, or empty if its search space or CORESET is unknown
    /// (unknown configurations are never guessed)
    pub fn pdcch_cells(&self, ue_id: Option<u64>, ss_id: u8, cce_index: u16, al: u16) -> Vec<(u16, u16)> {
        let ue = ue_id.and_then(|ue| self.ue_pdcch.get(&ue));
        let configs = [ue, Some(&self.cell_pdcch)];
        let Some(&(coreset_id, first_symb)) = configs.iter().flatten().find_map(|c| c.search_spaces.get(&ss_id)) else {
            return Vec::new();
        };
        configs
            .iter()
            .flatten()
            .find_map(|c| c.coresets.get(&coreset_id))
            .map_or_else(Vec::new, |coreset| coreset.pdcch_cells(cce_index, al, first_symb))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::missing_panics_doc)]
    use super::*;

    #[test]
    fn search_space_0_comes_from_the_mib_metadata() {
        let mut state = CellState::default();
        assert!(state.pdcch_cells(None, 0, 0, 4).is_empty());
        // gnb-64.log: coreset0_prb=0:48 idx=10 pci=200, "ss_id=0 cce_index=0 al=4"
        state.set_metadata(&FileMetadata {
            pci: Some(200),
            dl_mu: Some(1),
            ssb_mu: Some(1),
            coreset0_prb: Some((0, 48)),
            coreset0_idx: Some(10),
            ..Default::default()
        });
        let prbs: Vec<u16> = state.pdcch_cells(None, 0, 0, 4).iter().map(|&(prb, _)| prb).collect();
        let expected: Vec<u16> = [0..6, 24..30, 6..12, 30..36].into_iter().flatten().collect();
        assert_eq!(prbs, expected);
        // Unknown search spaces are not painted
        assert!(state.pdcch_cells(None, 2, 0, 4).is_empty());
        state.clear();
        assert!(state.pdcch_cells(None, 0, 0, 4).is_empty());
    }
}
