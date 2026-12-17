//! Association module for parent/child trace relationships
//!
//! This module provides the logic for associating traces that are logically related:
//! a message and the one carrying it (e.g. NAS in RRC, MAC on a PHY channel), a PDSCH
//! and the uplink row carrying its HARQ feedback, and a PDCCH and the data it schedules.

mod feedback;
mod k0;
mod matcher;
mod relation;
mod rules;
mod scheduling;

pub use matcher::{CaptureOrder, TraceMatcher};
pub use relation::{AssociationStatus, TraceRelation};
pub use rules::{
    ASSOCIATION_SEARCH_WINDOW, AssociationRule, AssociationRules, NasToRrcRule, PHY_CARRIER_WINDOW_MS, SearchDirection,
    SearchWindow, ToPhyRule,
};

use std::collections::BTreeSet;

use crate::data::Trace;
use crate::interface::parse_config::FileMetadata;
pub use feedback::{FEEDBACK_WINDOW_MS, slots_per_frame};
pub use scheduling::SCHEDULING_WINDOW_MS;

/// Associates traces as they are loaded, batch after batch.
///
/// Each trace is searched once, when its batch is loaded. A search whose window
/// reaches past the loaded traces is `Pending` and searched again with every new
/// batch, until its window is loaded or [`Associator::finish`] is called. Loading
/// in batches therefore gives the same links as loading at once.
#[derive(Debug, Default)]
pub struct Associator {
    /// Traces with a parent search whose window was not fully loaded
    pending: Vec<usize>,
    /// HARQ feedback links
    feedback: feedback::FeedbackLinker,
    /// Scheduling links
    scheduling: scheduling::SchedulingLinker,
    /// Slots per frame of the capture, for the feedback slot
    slots_per_frame: u32,
}

impl Associator {
    /// Nothing associated yet
    pub fn new() -> Self {
        Self::default()
    }

    /// Associate the traces loaded from `from` on, and search again the ones still
    /// pending. `metadata` gives the capture's numerology (1 when unknown), technology and
    /// clock offsets.
    ///
    /// Returns the traces loaded before `from` whose relation changed.
    pub fn advance(
        &mut self,
        events: &mut [Trace],
        rules: &AssociationRules,
        from: usize,
        metadata: &FileMetadata,
    ) -> Vec<usize> {
        self.slots_per_frame = slots_per_frame(metadata.dl_mu);
        let mut updated = BTreeSet::new();
        let order = CaptureOrder::new(events, metadata.clock_offsets);
        let retried = std::mem::take(&mut self.pending);
        for index in retried.into_iter().chain(from..events.len()) {
            self.associate(index, events, rules, &order, &mut updated);
        }
        self.feedback.advance(events, from, self.slots_per_frame, &mut updated);
        self.scheduling
            .advance(events, from, self.slots_per_frame, metadata.technology, &mut updated);
        updated.into_iter().filter(|index| *index < from).collect()
    }

    /// No more traces will be loaded: every pending search ends.
    ///
    /// Returns the traces whose relation changed.
    pub fn finish(&mut self, events: &mut [Trace]) -> Vec<usize> {
        let mut updated = BTreeSet::new();
        for index in std::mem::take(&mut self.pending) {
            if let Some(trace) = events.get_mut(index)
                && trace.relation.parent == AssociationStatus::Pending
            {
                trace.relation.parent = AssociationStatus::NotFound;
                updated.insert(index);
            }
        }
        self.feedback.finish(events, self.slots_per_frame, &mut updated);
        self.scheduling.finish(events, &mut updated);
        updated.into_iter().collect()
    }

    /// Run every rule of the trace at `index`, linking what they find
    fn associate(
        &mut self,
        index: usize,
        events: &mut [Trace],
        rules: &AssociationRules,
        order: &CaptureOrder,
        updated: &mut BTreeSet<usize>,
    ) {
        let Some(layer) = events.get(index).map(|trace| trace.layer.clone()) else {
            return;
        };
        let applicable_rules = rules.rules_for_layer(&layer);
        if applicable_rules.is_empty() {
            events[index].relation.set_parent_not_applicable();
            return;
        }
        let mut pending = false;
        for rule in applicable_rules {
            match TraceMatcher::find_relative(index, events, order, rule, rules.perspective()) {
                AssociationStatus::Found(targets) => {
                    for target in targets {
                        // Source is child, target is parent (e.g. NAS→RRC), or the reverse (e.g. NGAP→NAS)
                        let (child, parent) = if rule.source_is_child() {
                            (index, target)
                        } else {
                            (target, index)
                        };
                        if !events[child].relation.parent.contains(parent) {
                            events[child].relation.add_parent(parent);
                            events[parent].relation.add_child(child);
                            updated.extend([child, parent]);
                        }
                    }
                }
                AssociationStatus::Pending => pending = true,
                _ => {}
            }
        }
        if pending {
            self.pending.push(index);
        }
        let relation = &mut events[index].relation;
        if !relation.parent.is_found() {
            let settled = if pending {
                AssociationStatus::Pending
            } else {
                AssociationStatus::NotFound
            };
            if relation.parent != settled {
                relation.parent = settled;
                updated.insert(index);
            }
        }
    }
}
