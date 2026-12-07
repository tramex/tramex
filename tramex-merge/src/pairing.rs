//! Shared reciprocal-choice resolution.

use crate::correlate::Pairing;

/// Candidate choice for one side of a pairing.
#[derive(Clone, Copy)]
pub(crate) enum Choice {
    /// No eligible candidate.
    None,
    /// Exactly one eligible candidate index.
    One(usize),
    /// Too many eligible candidates.
    Many,
}

/// Resolve reciprocal unique choices into a pairing.
pub(crate) fn resolve(left: &[Choice], right: &[Choice]) -> Pairing {
    let mut p = Pairing::new(left.len(), right.len());
    for (i, v) in left.iter().enumerate() {
        match *v {
            Choice::One(j) if matches!(right.get(j), Some(Choice::One(k)) if *k == i) => {
                p.left_to_right[i] = Some(j);
                p.right_to_left[j] = Some(i);
            }
            Choice::Many | Choice::One(_) => p.left_ambiguous[i] = true,
            Choice::None => {}
        }
    }
    for (j, v) in right.iter().enumerate() {
        p.right_ambiguous[j] = p.right_to_left[j].is_none() && !matches!(v, Choice::None);
    }
    p
}
