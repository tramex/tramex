//! Scheduling links: each PDCCH to the PDSCH/PUSCH it schedules (5G only)
//!
//! A PDCCH with a DCI `0_x` sent at `frame.slot` with `k2=N` schedules the PUSCH sent `N`
//! slots later, one with a DCI `1_x` the PDSCH sent [`k0`](super::k0) slots later, for
//! the same cell and RNTI. Both rows are logged by the same Node; a Merged row belongs
//! to both Nodes. No link is made when several rows qualify, or when the HARQ process
//! or the redundancy version of both rows are logged and differ.

use std::collections::{BTreeSet, HashMap};

use super::feedback::{phy, slot_in_cycle};
use super::k0::K0Lists;
use super::relation::AssociationStatus;
use crate::data::Trace;
use crate::interface::parse_config::Technology;
use crate::interface::parser::parser_phy::{PHYChannelData, PHYInfos};
use crate::interface::types::SourceLog;

/// How far apart a PDCCH and the data it schedules can be logged, in either order. Above
/// the largest `k2` (32 slots, 32 ms at 15 kHz) and well below an SFN cycle (10.24 s), so
/// a slot number names a single slot.
pub const SCHEDULING_WINDOW_MS: i64 = 50;

/// Channel of the data a PDCCH schedules
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum DataChannel {
    /// DL data, scheduled by a DCI `1_x`
    Pdsch,
    /// UL data, scheduled by a DCI `0_x`
    Pusch,
}

/// Where data is sent, as seen by one Node
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct DataSlot {
    /// Node that logged the row
    node: Option<SourceLog>,
    /// RNTI
    rnti: Option<u64>,
    /// Channel of the data
    channel: DataChannel,
    /// Slot of the data in the SFN cycle
    slot: u32,
}

impl DataSlot {
    /// `self` as each Node of `trace` sees it
    fn for_nodes_of(self, trace: &Trace) -> impl Iterator<Item = Self> + use<> {
        nodes(trace).map(move |node| Self { node, ..self })
    }
}

/// Links PDCCHs to the data they schedule as traces are loaded
#[derive(Debug, Default)]
pub(super) struct SchedulingLinker {
    /// PDSCHs and PUSCHs, by slot
    data: HashMap<DataSlot, Vec<usize>>,
    /// PDCCHs, by slot of the data they schedule
    grants: HashMap<DataSlot, Vec<usize>>,
    /// PDCCHs whose window is not fully loaded, with the slot of the data they schedule
    waiting_grants: Vec<(usize, DataSlot)>,
    /// PDSCHs and PUSCHs that a PDCCH can still be linked to
    waiting_data: Vec<usize>,
    /// Latest timestamp loaded, per Node
    latest: HashMap<Option<SourceLog>, i64>,
    /// Time domain allocation lists, for `k0`
    k0: K0Lists,
}

impl SchedulingLinker {
    /// Take the traces from `from` on into account and link every PDCCH whose window is
    /// now loaded. Traces whose relation changed go to `updated`.
    pub(super) fn advance(
        &mut self,
        events: &mut [Trace],
        from: usize,
        slots_per_frame: u32,
        technology: Technology,
        updated: &mut BTreeSet<usize>,
    ) {
        for (index, trace) in events.iter_mut().enumerate().skip(from) {
            if technology == Technology::LTE {
                trace.relation.schedules = AssociationStatus::NotApplicable;
                trace.relation.scheduled_by = AssociationStatus::NotApplicable;
                continue;
            }
            for node in nodes(trace) {
                let latest = self.latest.entry(node).or_insert(trace.timestamp);
                *latest = (*latest).max(trace.timestamp);
            }
            self.k0.apply(trace);
            let Some(phy) = phy(trace) else { continue };
            let slot = |channel, delay: u8| DataSlot {
                node: trace.node(),
                rnti: phy.rnti,
                channel,
                slot: slot_in_cycle(phy, u32::from(delay), slots_per_frame),
            };
            let data = match &phy.channel_data {
                PHYChannelData::Pdsch { .. } => slot(DataChannel::Pdsch, 0),
                PHYChannelData::Pusch { .. } => slot(DataChannel::Pusch, 0),
                PHYChannelData::Pdcch { .. } => {
                    let Some((channel, delay)) = self.scheduled(trace, phy) else {
                        trace.relation.schedules = AssociationStatus::NotApplicable;
                        continue;
                    };
                    let target = slot(channel, delay);
                    for target in target.for_nodes_of(trace) {
                        self.grants.entry(target).or_default().push(index);
                    }
                    self.waiting_grants.push((index, target));
                    trace.relation.schedules = AssociationStatus::Pending;
                    continue;
                }
                _ => continue,
            };
            for data in data.for_nodes_of(trace) {
                self.data.entry(data).or_default().push(index);
            }
            self.waiting_data.push(index);
            trace.relation.scheduled_by = AssociationStatus::Pending;
        }
        self.settle(events, false, updated);
    }

    /// No more traces will be loaded: settle every waiting trace
    pub(super) fn finish(&mut self, events: &mut [Trace], updated: &mut BTreeSet<usize>) {
        self.settle(events, true, updated);
    }

    /// Channel of the data the PDCCH `trace` schedules, and its delay in slots. `None`
    /// when it schedules nothing (DCI `2_x`) or does not log its delay.
    fn scheduled(&self, trace: &Trace, phy: &PHYInfos) -> Option<(DataChannel, u8)> {
        let PHYChannelData::Pdcch {
            dci,
            k2,
            time_domain_rsc,
            harq_process,
            ..
        } = &phy.channel_data
        else {
            return None;
        };
        match dci.split_once('_')?.0 {
            "0" => k2.map(|k2| (DataChannel::Pusch, k2)),
            "1" => {
                let k0 = self.k0.k0(trace, phy.rnti, *time_domain_rsc, harq_process.is_some());
                Some((DataChannel::Pdsch, k0))
            }
            _ => None,
        }
    }

    /// Link (or give up on) each waiting trace whose window is loaded, all of them when
    /// `all` is set
    fn settle(&mut self, events: &mut [Trace], all: bool, updated: &mut BTreeSet<usize>) {
        // The data can be logged up to a window after its PDCCH, and another PDCCH for the
        // same data up to a window after the data: two windows
        for (grant, target) in std::mem::take(&mut self.waiting_grants) {
            if !all && !self.is_loaded(&events[grant], 2) {
                self.waiting_grants.push((grant, target));
                continue;
            }
            events[grant].relation.schedules = AssociationStatus::NotFound;
            for target in target.for_nodes_of(&events[grant]) {
                if let Some(data) = self.data_of(grant, target, events) {
                    events[grant].relation.schedules.add_index(data);
                    events[data].relation.scheduled_by.add_index(grant);
                    updated.insert(data);
                }
            }
            updated.insert(grant);
        }
        // The PDCCH of the data can be logged up to a window after it: three windows until
        // it is settled
        for data in std::mem::take(&mut self.waiting_data) {
            if events[data].relation.scheduled_by != AssociationStatus::Pending {
                continue;
            }
            if !all && !self.is_loaded(&events[data], 3) {
                self.waiting_data.push(data);
                continue;
            }
            events[data].relation.scheduled_by = AssociationStatus::NotFound;
            updated.insert(data);
        }
    }

    /// Whether every Node of `trace` is loaded past `windows` windows after it
    fn is_loaded(&self, trace: &Trace, windows: i64) -> bool {
        let deadline = trace.timestamp + windows * SCHEDULING_WINDOW_MS;
        nodes(trace).all(|node| self.latest.get(&node).is_some_and(|latest| *latest > deadline))
    }

    /// The data sent at `target` that the PDCCH at `grant` schedules, if there is exactly
    /// one, no other PDCCH schedules it, and the two rows agree
    fn data_of(&self, grant: usize, target: DataSlot, events: &[Trace]) -> Option<usize> {
        let data = only_near(self.data.get(&target)?, grant, target.node, events)?;
        only_near(self.grants.get(&target)?, data, target.node, events)?;
        agree(phy(&events[grant])?, phy(&events[data])?).then_some(data)
    }
}

/// The only one of `rows` logged close to the row at `index` and on its cell, as seen by `node`
fn only_near(rows: &[usize], index: usize, node: Option<SourceLog>, events: &[Trace]) -> Option<usize> {
    let trace = &events[index];
    let mut near = rows.iter().copied().filter(|row| {
        let row = &events[*row];
        (row.timestamp - trace.timestamp).abs() <= SCHEDULING_WINDOW_MS && same_cell(row, trace, node)
    });
    let only = near.next()?;
    near.next().is_none().then_some(only)
}

/// Whether two rows are on the same cell, as seen by `node`. Each Node numbers its cells
/// on its own and a Merged row only has the gNB's number, which says nothing to the UE.
fn same_cell(one: &Trace, other: &Trace, node: Option<SourceLog>) -> bool {
    let cell = |trace: &Trace| phy(trace).filter(|_| trace.node() == node).map(|phy| phy.cell);
    match (cell(one), cell(other)) {
        (Some(one), Some(other)) => one == other,
        _ => true,
    }
}

/// Whether nothing logged on both a PDCCH and the data differs
fn agree(grant: &PHYInfos, data: &PHYInfos) -> bool {
    let PHYChannelData::Pdcch {
        harq_process,
        rv_idx: grant_rv,
        ..
    } = &grant.channel_data
    else {
        return false;
    };
    let (PHYChannelData::Pdsch { rv_idx, .. } | PHYChannelData::Pusch { rv_idx, .. }) = &data.channel_data else {
        return false;
    };
    let same = |one: Option<u8>, other: Option<u8>| one.zip(other).is_none_or(|(one, other)| one == other);
    same(*harq_process, data.harq) && same(*grant_rv, *rv_idx)
}

/// Nodes whose Capture has `trace`: two for a Merged row
fn nodes(trace: &Trace) -> impl Iterator<Item = Option<SourceLog>> + use<> {
    let counterpart = trace.merged.as_ref().and_then(|merged| merged.counterpart);
    std::iter::once(trace.node()).chain(counterpart.map(|(node, _)| Some(node)))
}
