//! Trace matcher for finding related traces

use super::relation::AssociationStatus;
use super::rules::{AssociationRule, SearchDirection, SearchWindow};
use crate::data::Trace;
use crate::interface::parse_config::ClockOffsets;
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

        let perspective = source.node().unwrap_or(perspective);
        if !rule.applies_to(source, perspective) {
            return AssociationStatus::NotApplicable;
        }

        // Search based on preferred direction: (search backward first?, fall back to the other side?)
        let direction = rule.preferred_direction(source, perspective);
        let (backward_first, fallback) = match direction {
            SearchDirection::BackwardFirst => (true, true),
            SearchDirection::ForwardFirst => (false, true),
            SearchDirection::BackwardOnly => (true, false),
            SearchDirection::ForwardOnly => (false, false),
        };
        let rows = order.rows_around(source, source_index);
        let search = |backward: bool| match (rows, backward) {
            (Some((before, _)), true) => Self::search(before.iter().rev().copied(), events, source, order, rule),
            (Some((_, after)), false) => Self::search(after.iter().copied(), events, source, order, rule),
            (None, true) => Self::search((0..source_index).rev(), events, source, order, rule),
            (None, false) => Self::search(source_index + 1..events.len(), events, source, order, rule),
        };

        // The forward window reaches past the loaded events: the relative may come later
        let mut pending = false;
        let sides = if fallback { 2 } else { 1 };
        for backward in [backward_first, !backward_first].into_iter().take(sides) {
            match search(backward) {
                Search::Found(idx) => return AssociationStatus::Found(vec![idx]),
                Search::OutOfTraces => pending |= !backward,
                Search::WindowSearched => {}
            }
        }
        if pending {
            return AssociationStatus::Pending;
        }
        log::debug!(
            "Relative search {:?}->{:?}: source={} not found in {:?} direction={:?}",
            rule.source_layer(),
            rule.target_layer(),
            source_index,
            rule.window(),
            direction
        );
        AssociationStatus::NotFound
    }

    /// Search `candidates`, nearest to the source first, until one matches the rule or
    /// the rule's window ends
    fn search(
        candidates: impl Iterator<Item = usize>,
        events: &[Trace],
        source: &Trace,
        order: &CaptureOrder,
        rule: &dyn AssociationRule,
    ) -> Search {
        let target_layer = rule.target_layer();
        let window = rule.window();
        let mut searched = 0;
        for idx in candidates {
            let candidate = &events[idx];
            let in_window = match window {
                SearchWindow::Traces(traces) => searched < traces,
                SearchWindow::Milliseconds(ms) => order.gap_ms(source, candidate) <= ms,
            };
            if !in_window {
                return Search::WindowSearched;
            }
            if candidate.layer == target_layer && rule.matches(source, candidate) {
                return Search::Found(idx);
            }
            searched += 1;
        }
        if window == SearchWindow::Traces(searched) {
            Search::WindowSearched
        } else {
            Search::OutOfTraces
        }
    }
}

/// How a search in one direction ended
enum Search {
    /// On the event at this index
    Found(usize),
    /// Nothing matches in the rule's window
    WindowSearched,
    /// Nothing matches yet, but the window reaches past the loaded events
    OutOfTraces,
}

/// Milliseconds in a day
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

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
    /// Clock offset of each Node
    clock_offsets: ClockOffsets,
}

impl CaptureOrder {
    /// Index the rows of each Node found in `events`, whose clocks differ by `clock_offsets`
    pub fn new(events: &[Trace], clock_offsets: ClockOffsets) -> Self {
        // Every row of a merged log carries its Node; ordinary logs have none.
        if events.first().is_none_or(|trace| trace.merged.is_none()) {
            return Self::default();
        }
        let mut order = Self {
            clock_offsets,
            ..Self::default()
        };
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

    /// Time between two rows, whichever comes first. A Merged row has the gNB's
    /// timestamp, so both rows are put on the gNB's clock; a gap over midnight is short.
    fn gap_ms(&self, one: &Trace, other: &Trace) -> i64 {
        let time = |trace: &Trace| trace.timestamp + self.clock_offsets.of(trace.node());
        let gap = (time(one) - time(other)).rem_euclid(DAY_MS);
        gap.min(DAY_MS - gap)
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
        for layer in [Layer::NAS, Layer::NGAP, Layer::RRC, Layer::MAC, Layer::RLC, Layer::PDCP] {
            for rule in rules.rules_for_layer(&layer) {
                let expected = if rule.target_layer() == Layer::PHY {
                    SearchWindow::Milliseconds(91)
                } else {
                    SearchWindow::Traces(17)
                };
                assert_eq!(rule.window(), expected);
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
