//! HARQ feedback links: each PDSCH to the PUCCH/PUSCH carrying its ACK bits
//!
//! A PDSCH sent at `frame.slot` with `k1=N` is answered at the slot `N` slots later.
//! The answer is the one uplink row carrying `ack=` bits on that slot, for the same
//! UE, cell and RNTI, logged by the same Node. Which bit answers which PDSCH needs
//! the HARQ-ACK codebook and is not resolved: every PDSCH pointing to a row is
//! linked to it.

use std::collections::{BTreeSet, HashMap};

use super::relation::AssociationStatus;
use crate::data::{AdditionalInfos, Trace};
use crate::interface::parser::parser_phy::{PHYChannelData, PHYChannelType, PHYInfos};
use crate::interface::types::{Direction, SourceLog};

/// Frames in an SFN cycle
const FRAMES_PER_CYCLE: u32 = 1024;

/// How long after a PDSCH its feedback can be logged. Well above the largest `k1`
/// (15 slots, 15 ms at 15 kHz) and well below an SFN cycle (10.24 s), so a slot
/// number names a single occasion.
pub const FEEDBACK_WINDOW_MS: i64 = 100;

/// Slots in a frame for a numerology `dl_mu`; 1 (30 kHz, 20 slots) when the
/// capture does not say
pub fn slots_per_frame(dl_mu: Option<u8>) -> u32 {
    10 << dl_mu.unwrap_or(1)
}

/// A slot where a UE answers: who answers, and when in the SFN cycle
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Occasion {
    /// Node that logged the row
    node: Option<SourceLog>,
    /// UE
    ue_id: Option<u64>,
    /// Cell
    cell: Option<u64>,
    /// RNTI
    rnti: Option<u64>,
    /// Slot in the SFN cycle
    slot: u32,
}

impl Occasion {
    /// Occasion of `trace` shifted by `slots`
    fn of(trace: &Trace, phy: &PHYInfos, slots: u32, slots_per_frame: u32) -> Self {
        Self {
            node: trace.node(),
            ue_id: trace.ue_id,
            cell: phy.cell,
            rnti: phy.rnti,
            slot: slot_in_cycle(phy, slots, slots_per_frame),
        }
    }
}

/// Slot of `phy` in the SFN cycle, shifted by `slots`
pub(super) fn slot_in_cycle(phy: &PHYInfos, slots: u32, slots_per_frame: u32) -> u32 {
    let slot = u32::from(phy.frame) * slots_per_frame + u32::from(phy.slot);
    (slot + slots) % (FRAMES_PER_CYCLE * slots_per_frame)
}

/// PHY infos of a trace
pub(super) fn phy(trace: &Trace) -> Option<&PHYInfos> {
    match &trace.additional_infos {
        AdditionalInfos::PHYInfos(phy) => Some(phy),
        _ => None,
    }
}

/// Uplink row carrying HARQ ACK bits
fn carries_ack(trace: &Trace, phy: &PHYInfos) -> bool {
    trace.direction == Direction::UL
        && matches!(
            &phy.channel_data,
            PHYChannelData::Pucch { ack: Some(_), .. } | PHYChannelData::Pusch { ack: Some(_), .. }
        )
}

/// `k1` of a PDSCH, `None` for any other trace
fn k1(phy: &PHYInfos) -> Option<Option<u8>> {
    match (&phy.channel_type, &phy.channel_data) {
        (PHYChannelType::PDSCH, PHYChannelData::Pdsch { k1, .. }) => Some(*k1),
        _ => None,
    }
}

/// Links PDSCHs to their feedback as traces are loaded
#[derive(Debug, Default)]
pub(super) struct FeedbackLinker {
    /// Uplink rows carrying ACK bits, by occasion
    acks: HashMap<Occasion, Vec<usize>>,
    /// PDSCHs whose feedback window is not fully loaded
    waiting: Vec<usize>,
    /// Latest timestamp loaded, per Node
    latest: HashMap<Option<SourceLog>, i64>,
}

impl FeedbackLinker {
    /// Take the traces from `from` on into account and link every PDSCH whose
    /// feedback window is now loaded. Traces whose relation changed go to `updated`.
    pub(super) fn advance(
        &mut self,
        events: &mut [Trace],
        from: usize,
        slots_per_frame: u32,
        updated: &mut BTreeSet<usize>,
    ) {
        for (index, trace) in events.iter_mut().enumerate().skip(from) {
            let latest = self.latest.entry(trace.node()).or_insert(trace.timestamp);
            *latest = (*latest).max(trace.timestamp);
            let Some(phy) = phy(trace) else { continue };
            if carries_ack(trace, phy) {
                let occasion = Occasion::of(trace, phy, 0, slots_per_frame);
                self.acks.entry(occasion).or_default().push(index);
            }
            match k1(phy) {
                Some(Some(k1)) if k1 > 0 => {
                    trace.relation.feedback_at = AssociationStatus::Pending;
                    self.waiting.push(index);
                }
                Some(_) => trace.relation.feedback_at = AssociationStatus::NotApplicable,
                None => {}
            }
        }
        self.settle(events, slots_per_frame, false, updated);
    }

    /// No more traces will be loaded: settle every waiting PDSCH
    pub(super) fn finish(&mut self, events: &mut [Trace], slots_per_frame: u32, updated: &mut BTreeSet<usize>) {
        self.settle(events, slots_per_frame, true, updated);
    }

    /// Link (or give up on) each waiting PDSCH whose window is loaded, all of them
    /// when `all` is set
    fn settle(&mut self, events: &mut [Trace], slots_per_frame: u32, all: bool, updated: &mut BTreeSet<usize>) {
        let waiting = std::mem::take(&mut self.waiting);
        for pdsch in waiting {
            let trace = &events[pdsch];
            let deadline = trace.timestamp + FEEDBACK_WINDOW_MS;
            let loaded_until = self.latest.get(&trace.node()).copied().unwrap_or(i64::MIN);
            if !all && loaded_until <= deadline {
                self.waiting.push(pdsch);
                continue;
            }
            let Some(phy) = phy(trace) else { continue };
            let Some(Some(k1)) = k1(phy) else { continue };
            let occasion = Occasion::of(trace, phy, u32::from(k1), slots_per_frame);
            let answers: Vec<usize> = self
                .acks
                .get(&occasion)
                .into_iter()
                .flatten()
                .copied()
                .filter(|ack| (trace.timestamp..=deadline).contains(&events[*ack].timestamp))
                .collect();
            if let [answer] = answers[..] {
                events[pdsch].relation.feedback_at = AssociationStatus::Found(vec![answer]);
                events[answer].relation.feedback_for.add_index(pdsch);
                updated.insert(answer);
            } else {
                events[pdsch].relation.feedback_at = AssociationStatus::NotFound;
            }
            updated.insert(pdsch);
        }
    }
}
