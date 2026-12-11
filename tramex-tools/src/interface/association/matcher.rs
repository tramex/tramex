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
    /// * `order` - [`CaptureOrder`] of `events`. A row of a merged log is searched
    ///   among the rows of its own Node (Merged rows included), in that Node's
    ///   Capture order; other Nodes' rows do not count in the window.
    /// * `perspective` - Node that produced the logs (UE/eNB/MME). A row of a
    ///   merged log uses its own Node instead.
    pub fn find_relative(
        source_index: usize,
        events: &[Trace],
        order: &CaptureOrder,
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
                Self::search_backward(source_index, events, order, rule, steps)
            } else {
                Self::search_forward(source_index, events, order, rule, steps)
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
    /// `window_size` rows before the source in its Capture order
    fn search_backward(
        index: usize,
        events: &[Trace],
        order: &CaptureOrder,
        rule: &dyn AssociationRule,
        steps: &mut usize,
    ) -> Option<usize> {
        match order.rows_around(&events[index], index) {
            Some((before, _)) => Self::first_match(before.iter().rev().copied(), events, &events[index], rule, steps),
            None => Self::first_match((0..index).rev(), events, &events[index], rule, steps),
        }
    }

    /// Search forward (next traces) for a matching trace among the
    /// `window_size` rows after the source in its Capture order
    fn search_forward(
        index: usize,
        events: &[Trace],
        order: &CaptureOrder,
        rule: &dyn AssociationRule,
        steps: &mut usize,
    ) -> Option<usize> {
        match order.rows_around(&events[index], index) {
            Some((_, after)) => Self::first_match(after.iter().copied(), events, &events[index], rule, steps),
            None => Self::first_match(index + 1..events.len(), events, &events[index], rule, steps),
        }
    }

    /// First of the `window_size` candidates that matches the rule
    fn first_match(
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
            if candidate.layer == target_layer && rule.matches(source, candidate) {
                return Some(idx);
            }
        }
        None
    }
}

/// The rows of each Node of a merged log in that Node's Capture order.
///
/// The merged log follows the gNB order, which can move UE rows (Merged rows
/// included) relative to each other. Association runs on each Node's own Capture
/// order, so every row gets the links it has when its Capture is loaded alone.
/// Empty for ordinary logs, which are searched in file order.
#[derive(Debug, Default)]
pub struct CaptureOrder {
    /// Per Node: its rows' event indices, by line in its Capture
    rows: Vec<(SourceLog, Vec<usize>)>,
    /// Per Node: for each event index, its position in that Node's rows
    positions: Vec<(SourceLog, Vec<Option<usize>>)>,
}

impl CaptureOrder {
    /// Index the rows of each Node found in `events`
    pub fn new(events: &[Trace]) -> Self {
        // Every row of a merged log carries its Node; ordinary logs have none.
        if events.first().is_none_or(|trace| trace.merged.is_none()) {
            return Self::default();
        }
        let mut order = Self::default();
        for node in [SourceLog::ENB, SourceLog::UE, SourceLog::MME] {
            let mut rows: Vec<(usize, usize)> = events
                .iter()
                .enumerate()
                .filter_map(|(idx, trace)| trace.line_in(node).map(|line| (line, idx)))
                .collect();
            rows.sort_unstable();
            let mut positions = vec![None; events.len()];
            for (position, (_, idx)) in rows.iter().enumerate() {
                positions[*idx] = Some(position);
            }
            order.rows.push((node, rows.into_iter().map(|(_, idx)| idx).collect()));
            order.positions.push((node, positions));
        }
        order
    }

    /// The rows before and after `source` (at event `index`) in its Node's Capture
    /// order, or `None` outside a merged log
    fn rows_around(&self, source: &Trace, index: usize) -> Option<(&[usize], &[usize])> {
        let node = source.node()?;
        let (_, rows) = self.rows.iter().find(|(other, _)| *other == node)?;
        let (_, positions) = self.positions.iter().find(|(other, _)| *other == node)?;
        let position = (*positions.get(index)?)?;
        Some((&rows[..position], &rows[position + 1..]))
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
