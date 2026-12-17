//! Kinds of link between traces, with the signs every panel shows for them

/// Kind of link from a trace to another one
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinkKind {
    /// The trace carrying this one (a PHY channel, an RRC message...)
    Carrier,
    /// The traces this one carries
    Carried,
    /// On a PDCCH: the PDSCH/PUSCH it schedules
    Schedules,
    /// On a PDSCH/PUSCH: the PDCCH scheduling it
    ScheduledBy,
    /// On a PDSCH: the uplink row carrying its HARQ ACK
    FeedbackAt,
    /// On an uplink row carrying HARQ ACK bits: the PDSCHs it answers
    FeedbackFor,
}

impl LinkKind {
    /// Sign of the link
    pub(crate) fn sign(self) -> &'static str {
        match self {
            LinkKind::Carrier => "⬆",
            LinkKind::Carried => "⬇",
            LinkKind::Schedules => "➡",
            LinkKind::ScheduledBy => "⬅",
            LinkKind::FeedbackAt => "↪",
            LinkKind::FeedbackFor => "↩",
        }
    }

    /// Name of the link, read from the trace it starts from
    pub(crate) fn name(self) -> &'static str {
        match self {
            LinkKind::Carrier => "carrier",
            LinkKind::Carried => "carries",
            LinkKind::Schedules => "schedules",
            LinkKind::ScheduledBy => "scheduled by",
            LinkKind::FeedbackAt => "feedback at",
            LinkKind::FeedbackFor => "feedback for",
        }
    }
}

impl std::fmt::Display for LinkKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.sign(), self.name())
    }
}
