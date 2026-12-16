//! `k0`: slots from a PDCCH to the PDSCH it schedules
//!
//! No PHY row logs it. It is an optional field of the entry that the DCI points to
//! (`time_domain_rsc`) in `pdsch-TimeDomainAllocationList`, and 0 when absent.

use std::collections::HashMap;

use crate::data::{AdditionalInfos, Trace};
use crate::interface::coreset::{as_u8, find_key};
use crate::interface::types::SourceLog;
use serde_json::Value;

/// RNTI of system information. SIB1 is read before its list is known, so no list applies.
const SI_RNTI: u64 = 0xffff;

/// `k0` of each entry of a time domain allocation list
type K0List = Vec<u8>;

/// The time domain allocation lists in force while traces are read in order
#[derive(Debug, Default)]
pub(super) struct K0Lists {
    /// List of SIB1, per Node (broadcast repeatedly: the first one is kept)
    cell: HashMap<Option<SourceLog>, K0List>,
    /// Lists of the UEs, by (Node, `ue_id`)
    ue: HashMap<(Option<SourceLog>, u64), K0List>,
}

impl K0Lists {
    /// Take the list of an RRC message into account
    pub(super) fn apply(&mut self, trace: &Trace) {
        let AdditionalInfos::RRCInfos(rrc) = &trace.additional_infos else {
            return;
        };
        let is = |name: &str| rrc.canal_msg.eq_ignore_ascii_case(name);
        let node = trace.node();
        if is("SIB1") {
            if !self.cell.contains_key(&node)
                && let Some(json) = trace.parse_asn1_to_json()
            {
                let list = list_of(&json, "pdsch-ConfigCommon");
                self.cell.insert(node, list.map(k0_list).unwrap_or_default());
            }
            return;
        }
        let Some(ue) = trace.ue_id.map(|ue| (node, ue)) else {
            return;
        };
        // RRC setup starts a new configuration; a reconfiguration is a delta on the current one
        if is("RRC setup") {
            self.ue.remove(&ue);
        } else if !is("RRC reconfiguration") {
            return;
        }
        let Some(json) = trace.parse_asn1_to_json() else {
            return;
        };
        // Absent: unchanged
        if let Some(list) = list_of(&json, "pdsch-Config") {
            match list.get("setup") {
                Some(list) => self.ue.insert(ue, k0_list(list)),
                None => self.ue.remove(&ue),
            };
        }
    }

    /// `k0` of the PDSCH scheduled by the PDCCH `trace`. A `dedicated` PDCCH (data of one
    /// UE) uses the list of the UE when it has one, any other the list of SIB1.
    pub(super) fn k0(&self, trace: &Trace, rnti: Option<u64>, time_domain_rsc: Option<u8>, dedicated: bool) -> u8 {
        if rnti == Some(SI_RNTI) {
            return 0;
        }
        let ue = trace.ue_id.filter(|_| dedicated);
        ue.and_then(|ue| self.ue.get(&(trace.node(), ue)))
            .or_else(|| self.cell.get(&trace.node()))
            .and_then(|list| list.get(usize::from(time_domain_rsc?)))
            .copied()
            .unwrap_or(0)
    }
}

/// Time domain allocation list of the configuration (a `SetupRelease`) at `key`
fn list_of<'a>(json: &'a Value, key: &str) -> Option<&'a Value> {
    find_key(json, key)?.get("setup")?.get("pdsch-TimeDomainAllocationList")
}

/// `k0` of each entry of a list, 0 where absent
fn k0_list(list: &Value) -> K0List {
    let entries = list.as_array().into_iter().flatten();
    entries.map(|entry| entry.get("k0").and_then(as_u8).unwrap_or(0)).collect()
}
