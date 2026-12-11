//! Hyper frame number (HFN) of PHY events
//!
//! The System Frame Number (frame, slot) wraps every 1024 frames. Events are replayed in order, so the
//! HFN is inferred by following the frame number: a jump from ~1023 to ~0 starts a new HFN, while an
//! event far ahead of the last one belongs to the previous HFN (anti-wrap).

/// Half of the 1024-frame SFN cycle: frame distances above this are considered wraparounds
const HALF_SFN_CYCLE: u16 = 512;

/// Tracks the HFN of consecutive PHY events from their (frame, slot)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HfnTracker {
    /// (hfn, frame, slot) of the latest event seen, `None` before the first one
    last: Option<(u32, u16, u8)>,
}

impl HfnTracker {
    /// Forget the previous events: the next event starts at HFN 0
    pub fn reset(&mut self) {
        self.last = None;
    }

    /// (hfn, frame, slot) of the latest event seen, `(0, 0, 0)` before the first one
    pub fn latest(&self) -> (u32, u16, u8) {
        self.last.unwrap_or_default()
    }

    /// HFN of an event at (`frame`, `slot`), in the order the events are added
    pub fn update(&mut self, frame: u16, slot: u8) -> u32 {
        let Some((mut hfn, end_frame, end_slot)) = self.last else {
            self.last = Some((0, frame, slot));
            return 0;
        };
        if (frame, slot) > (end_frame, end_slot) {
            // Numerically ahead: newer, or an out-of-order event from the previous HFN
            if frame > end_frame && frame - end_frame > HALF_SFN_CYCLE {
                hfn = hfn.saturating_sub(1);
            } else {
                self.last = Some((hfn, frame, slot));
            }
        } else if (frame, slot) < (end_frame, end_slot) && frame < end_frame && end_frame - frame > HALF_SFN_CYCLE {
            // Wrapped around (e.g. 1023 -> 0): new HFN
            hfn += 1;
            self.last = Some((hfn, frame, slot));
        }
        hfn
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::missing_panics_doc)]
    use super::*;

    #[test]
    fn frame_wraparound_starts_new_hfn() {
        let mut hfn = HfnTracker::default();
        assert_eq!(hfn.update(1020, 0), 0);
        assert_eq!(hfn.update(1023, 19), 0);
        assert_eq!(hfn.update(0, 0), 1);
        assert_eq!(hfn.update(5, 3), 1);
        assert_eq!(hfn.latest(), (1, 5, 3));
    }

    #[test]
    fn out_of_order_event_from_previous_hfn() {
        let mut hfn = HfnTracker::default();
        hfn.update(0, 0);
        hfn.update(1023, 0);
        // Frame 1000 arriving after frame 0 of HFN 1: it belongs to HFN 0
        assert_eq!(hfn.update(1000, 0), 0);
    }

    #[test]
    fn reset_restarts_at_zero() {
        let mut hfn = HfnTracker::default();
        hfn.update(1023, 0);
        hfn.update(0, 0);
        hfn.reset();
        assert_eq!(hfn.latest(), (0, 0, 0));
        assert_eq!(hfn.update(0, 0), 0);
    }
}
