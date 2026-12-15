//! PDCCH section: CORESETs and search spaces from the MIB (metadata), SIB1 and RRC setup / reconfiguration

use super::History;
use crate::data::{AdditionalInfos, Trace};
use crate::interface::coreset::{Coreset, PdcchConfig, initial_bwp_start};
use crate::interface::interface_file::merged::node_label;
use crate::interface::parse_config::FileMetadata;
use crate::interface::types::SourceLog;
use std::collections::{BTreeMap, HashMap};

/// Cell-wide PDCCH configuration (MIB, SIB1) and per-UE configuration (RRC setup / reconfiguration)
#[derive(Debug, Clone, Default)]
pub struct PdcchSection {
    /// PCI: default interleaver shift of RRC-configured CORESETs
    pci: Option<u16>,
    /// First PRB of the initial DL BWP, from SIB1
    bwp_start: u16,
    /// Cell-wide PDCCH configuration by trace index, seeded with search space 0 / CORESET0 from the MIB
    cell: History<PdcchConfig>,
    /// True once a SIB1 has been applied (it is broadcast repeatedly and rarely changes)
    sib1_seen: bool,
    /// Per-UE PDCCH configuration by trace index, overriding the cell-wide one, by (Node, `ue_id`):
    /// in a merged log each Node numbers its UEs on its own
    ue: HashMap<(Option<SourceLog>, u64), History<PdcchConfig>>,
}

impl PdcchSection {
    /// Seed the section from the file metadata: CORESET0 and search space 0 come from the MIB
    pub fn set_metadata(&mut self, metadata: &FileMetadata) {
        self.pci = metadata.pci;
        if let Some(coreset0) = Coreset::coreset0(metadata) {
            // Search space 0 always uses CORESET0; its first symbol is assumed to be 0
            // (the real value comes from the searchSpaceZero table)
            let mut cell = PdcchConfig::default();
            cell.search_spaces.insert(0, (0, 0));
            cell.coresets.insert(0, coreset0);
            self.cell.push(0, cell);
        }
    }

    /// Update the section with the trace at `index`. Must be called on traces in order.
    pub fn apply(&mut self, trace: &Trace, index: usize) {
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
            let mut cell = self.cell.latest().cloned().unwrap_or_default();
            if cell.apply_rrc(&json, self.bwp_start, self.pci) {
                self.cell.push(index, cell);
            }
        } else if let Some(ue) = trace.ue_id {
            // RRC setup starts a new configuration; a reconfiguration is a delta on the current one
            let history = self.ue.entry((trace.node(), ue)).or_default();
            let mut cfg = history.latest().filter(|_| !is_setup).cloned().unwrap_or_default();
            if cfg.apply_rrc(&json, self.bwp_start, self.pci) || is_setup {
                history.push(index, cfg);
            }
        }
    }

    /// Cell-wide configuration in force at trace `index`
    pub fn cell_at(&self, index: usize) -> Option<&PdcchConfig> {
        self.cell.at(index)
    }

    /// Configurations of the UEs in force at trace `index`, by (Node, `ue_id`), in that order
    pub fn ues_at(&self, index: usize) -> BTreeMap<(Option<&'static str>, u64), &PdcchConfig> {
        self.ue
            .iter()
            .filter_map(|(&(node, ue), history)| Some(((node.map(node_label), ue), history.at(index)?)))
            .collect()
    }

    /// (PRB, symbol) cells of a PDCCH logged by `node` (`Trace::node`) right after the last applied trace, or empty if its search space
    /// or CORESET is unknown (unknown configurations are never guessed)
    pub fn cells(&self, node: Option<SourceLog>, ue_id: Option<u64>, ss_id: u8, cce_index: u16, al: u16) -> Vec<(u16, u16)> {
        let ue = ue_id.and_then(|ue| self.ue.get(&(node, ue))?.latest());
        let configs = [ue, self.cell.latest()];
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
        let mut state = PdcchSection::default();
        assert!(state.cells(None, None, 0, 0, 4).is_empty());
        // gnb-64.log: coreset0_prb=0:48 idx=10 pci=200, "ss_id=0 cce_index=0 al=4"
        state.set_metadata(&FileMetadata {
            pci: Some(200),
            dl_mu: Some(1),
            ssb_mu: Some(1),
            coreset0_prb: Some((0, 48)),
            coreset0_idx: Some(10),
            ..Default::default()
        });
        let prbs: Vec<u16> = state.cells(None, None, 0, 0, 4).iter().map(|&(prb, _)| prb).collect();
        let expected: Vec<u16> = [0..6, 24..30, 6..12, 30..36].into_iter().flatten().collect();
        assert_eq!(prbs, expected);
        // Unknown search spaces are not painted
        assert!(state.cells(None, None, 2, 0, 4).is_empty());
    }
}
