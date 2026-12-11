//! Trace matcher for finding related traces

use super::relation::AssociationStatus;
use super::rules::{AssociationRule, SearchDirection};
use crate::data::Trace;
use crate::interface::types::SourceLog;

/// Matcher for finding related trace relationships
/// Provides functionality to search for related traces (parent/child relationships)
/// based on configurable association rules and search directions.
pub struct TraceMatcher;

impl TraceMatcher {
    /// Find a relative trace using the rule's source and target layers
    /// This is the main public API - the rule defines what we're searching for
    ///
    /// # Arguments
    /// * `source_index` - Index of the source trace in the events vector
    /// * `events` - Reference to all traces
    /// * `rule` - The association rule to use for matching
    /// * `perspective` - Node that produced the logs (UE/eNB/MME). A row of a
    ///   merged log uses its own Node instead, and only rows of that Node are
    ///   searched: other Nodes' rows are skipped and do not count in the window.
    pub fn find_relative(
        source_index: usize,
        events: &[Trace],
        rule: &dyn AssociationRule,
        perspective: SourceLog,
    ) -> AssociationStatus {
        let source = match events.get(source_index) {
            Some(t) => t,
            None => return AssociationStatus::NotFound,
        };

        // Check if this trace's layer matches the expected source layer
        if !rule.applies_to(source) {
            return AssociationStatus::NotApplicable;
        }
        let perspective = source.node().unwrap_or(perspective);

        let direction = rule.preferred_direction(source, perspective);
        let mut steps = 0;

        // Search based on preferred direction: (search backward first?, fall back to the other side?)
        let (backward_first, fallback) = match direction {
            SearchDirection::BackwardFirst => (true, true),
            SearchDirection::ForwardFirst => (false, true),
            SearchDirection::BackwardOnly => (true, false),
            SearchDirection::ForwardOnly => (false, false),
        };
        let search = |backward: bool, steps: &mut usize| {
            if backward {
                Self::search_backward(source_index, events, source, rule, steps)
            } else {
                Self::search_forward(source_index, events, source, rule, steps)
            }
        };
        let mut found = search(backward_first, &mut steps);
        if found.is_none() && fallback {
            found = search(!backward_first, &mut steps);
        }

        match found {
            Some(idx) => {
                // log::debug!(
                //     "Relative found {:?}->{:?}: source={} relative={} steps={} direction={:?}",
                //     rule.source_layer(),
                //     rule.target_layer(),
                //     source_index,
                //     idx,
                //     steps,
                //     direction
                // );
                AssociationStatus::Found(vec![idx])
            }
            None => {
                // Forward window cut by the end of the loaded events: the relative may be in the
                // next batch (searched again through the lookback), so don't log it as not found.
                let searched_forward = !backward_first || fallback;
                let batch_end_cut = searched_forward && source_index + rule.window_size() >= events.len();
                if !batch_end_cut {
                    log::debug!(
                        "Relative search {:?}->{:?}: source={} not found after steps={} direction={:?}",
                        rule.source_layer(),
                        rule.target_layer(),
                        source_index,
                        steps,
                        direction
                    );
                }
                AssociationStatus::NotFound
            }
        }
    }

    /// Search backward (previous traces) for a matching trace among the
    /// `window_size` previous rows of the source's Node
    fn search_backward(
        index: usize,
        events: &[Trace],
        source: &Trace,
        rule: &dyn AssociationRule,
        steps: &mut usize,
    ) -> Option<usize> {
        let candidates = (0..index).rev().filter(|idx| Self::same_capture(source, &events[*idx]));
        Self::first_match(index, candidates, events, source, rule, steps)
    }

    /// Search forward (next traces) for a matching trace among the
    /// `window_size` next rows of the source's Node
    fn search_forward(
        index: usize,
        events: &[Trace],
        source: &Trace,
        rule: &dyn AssociationRule,
        steps: &mut usize,
    ) -> Option<usize> {
        let candidates = (index + 1..events.len()).filter(|idx| Self::same_capture(source, &events[*idx]));
        Self::first_match(index, candidates, events, source, rule, steps)
    }

    /// Whether `candidate` is a row of the source's Capture: always for ordinary
    /// logs; in a merged log, a row of the source's Node or a Merged row whose
    /// Anchor includes that Node
    fn same_capture(source: &Trace, candidate: &Trace) -> bool {
        match source.node() {
            Some(node) => candidate.line_in(node).is_some(),
            None => candidate.node().is_none(),
        }
    }

    /// Whether `candidate` is on the same side of the source in the merged log as in
    /// the source's Capture. The gNB order can move UE rows; a link across such a
    /// move would pair rows that the UE logged the other way round.
    fn keeps_capture_order(source_index: usize, source: &Trace, candidate_index: usize, candidate: &Trace) -> bool {
        let Some(node) = source.node() else {
            return true;
        };
        match (source.line_in(node), candidate.line_in(node)) {
            (Some(source_line), Some(candidate_line)) => (candidate_index < source_index) == (candidate_line < source_line),
            _ => true,
        }
    }

    /// First of the `window_size` candidates that matches the rule
    fn first_match(
        source_index: usize,
        candidates: impl Iterator<Item = usize>,
        events: &[Trace],
        source: &Trace,
        rule: &dyn AssociationRule,
        steps: &mut usize,
    ) -> Option<usize> {
        let target_layer = rule.target_layer();
        for idx in candidates.take(rule.window_size()) {
            *steps += 1;
            let candidate = &events[idx];
            if candidate.layer == target_layer
                && rule.matches(source, candidate)
                && Self::keeps_capture_order(source_index, source, idx, candidate)
            {
                return Some(idx);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::missing_panics_doc)]
    use super::*;
    use crate::interface::layer::Layer;

    #[test]
    fn configured_windows_are_used_by_each_rule() {
        let rules = super::super::rules::AssociationRules::with_windows(17, 91);
        assert_eq!(rules.max_window_size(), 91);
        for layer in [Layer::NAS, Layer::NGAP, Layer::RRC, Layer::MAC, Layer::RLC, Layer::PDCP] {
            for rule in rules.rules_for_layer(&layer) {
                assert_eq!(rule.window_size(), if rule.target_layer() == Layer::PHY { 91 } else { 17 });
            }
        }
    }

    #[test]
    fn test_for_relation_direction() {
        use crate::interface::types::Direction;

        let parent = true;
        let child = false;
        // gNB: UL received (carrier before), DL sent (carrier after)
        assert_eq!(
            SearchDirection::for_relation(SourceLog::ENB, &Direction::UL, parent),
            SearchDirection::BackwardFirst
        );
        assert_eq!(
            SearchDirection::for_relation(SourceLog::ENB, &Direction::DL, parent),
            SearchDirection::ForwardFirst
        );
        // UE: DL received (carrier before), UL sent (carrier after)
        assert_eq!(
            SearchDirection::for_relation(SourceLog::UE, &Direction::DL, parent),
            SearchDirection::BackwardFirst
        );
        assert_eq!(
            SearchDirection::for_relation(SourceLog::UE, &Direction::UL, parent),
            SearchDirection::ForwardFirst
        );
        // Searching for the child reverses the direction
        assert_eq!(
            SearchDirection::for_relation(SourceLog::ENB, &Direction::TO, child),
            SearchDirection::BackwardFirst
        );
        assert_eq!(
            SearchDirection::for_relation(SourceLog::ENB, &Direction::FROM, child),
            SearchDirection::ForwardFirst
        );
        assert_eq!(
            SearchDirection::for_relation(SourceLog::MME, &Direction::FROM, child),
            SearchDirection::ForwardFirst
        );
        assert_eq!(
            SearchDirection::for_relation(SourceLog::MME, &Direction::TO, child),
            SearchDirection::BackwardFirst
        );
        // MME: UL received (carrier before)
        assert_eq!(
            SearchDirection::for_relation(SourceLog::MME, &Direction::UL, parent),
            SearchDirection::BackwardFirst
        );
        // Unknown direction falls back to BackwardFirst
        assert_eq!(
            SearchDirection::for_relation(SourceLog::ENB, &Direction::NA, parent),
            SearchDirection::BackwardFirst
        );
    }

    #[test]
    fn test_strict() {
        assert_eq!(SearchDirection::BackwardFirst.strict(), SearchDirection::BackwardOnly);
        assert_eq!(SearchDirection::ForwardFirst.strict(), SearchDirection::ForwardOnly);
        assert_eq!(SearchDirection::BackwardOnly.strict(), SearchDirection::BackwardOnly);
        assert_eq!(SearchDirection::ForwardOnly.strict(), SearchDirection::ForwardOnly);
    }
}
