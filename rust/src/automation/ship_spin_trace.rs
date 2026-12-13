//! Evidence for one explicitly selected Arilou dispatch in a single run.

pub(crate) const ARILOU_SHIP_INDEX: u16 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    feature = "debug-process",
    derive(serde::Serialize, serde::Deserialize)
)]
#[cfg_attr(feature = "debug-process", serde(deny_unknown_fields))]
pub struct Invocation {
    pub ship_index: u16,
    pub sequence: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    feature = "debug-process",
    derive(serde::Serialize, serde::Deserialize)
)]
#[cfg_attr(feature = "debug-process", serde(rename_all = "snake_case"))]
pub enum Outcome {
    Natural,
    Cancelled,
    Interrupted,
    Unavailable,
    NotVideo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    feature = "debug-process",
    derive(serde::Serialize, serde::Deserialize)
)]
#[cfg_attr(
    feature = "debug-process",
    serde(tag = "phase", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum Checkpoint {
    Started {
        invocation: Invocation,
    },
    Terminal {
        invocation: Invocation,
        outcome: Outcome,
    },
}

impl Outcome {
    /// Natural end or the player's exit from a playing movie.
    pub(crate) fn is_completed(self) -> bool {
        matches!(self, Self::Natural | Self::Cancelled)
    }
}

/// Match exactly one Started and one completed terminal (natural end or player
/// exit) for the selected invocation. The iterator is in trace order;
/// unrelated invocations provide no evidence.
pub(crate) fn completed_arilou(
    expected: Invocation,
    checkpoints: impl IntoIterator<Item = Checkpoint>,
) -> bool {
    if expected.ship_index != ARILOU_SHIP_INDEX || expected.sequence == 0 {
        return false;
    }

    let mut matching = checkpoints
        .into_iter()
        .filter(|checkpoint| match *checkpoint {
            Checkpoint::Started { invocation } | Checkpoint::Terminal { invocation, .. } => {
                invocation == expected
            }
        });
    matches!(matching.next(), Some(Checkpoint::Started { .. }))
        && matches!(
            matching.next(),
            Some(Checkpoint::Terminal { outcome, .. }) if outcome.is_completed()
        )
        && matching.next().is_none()
}

#[cfg(feature = "debug-process")]
impl From<uqm_engine::observe::ShipSpinInvocation> for Invocation {
    fn from(value: uqm_engine::observe::ShipSpinInvocation) -> Self {
        Self {
            ship_index: value.ship_index,
            sequence: value.sequence(),
        }
    }
}

#[cfg(feature = "debug-process")]
impl From<uqm_engine::observe::ShipSpinOutcome> for Outcome {
    fn from(value: uqm_engine::observe::ShipSpinOutcome) -> Self {
        use uqm_engine::observe::ShipSpinOutcome;
        match value {
            ShipSpinOutcome::Natural => Self::Natural,
            ShipSpinOutcome::Cancelled => Self::Cancelled,
            ShipSpinOutcome::Interrupted => Self::Interrupted,
            ShipSpinOutcome::Unavailable => Self::Unavailable,
            ShipSpinOutcome::NotVideo => Self::NotVideo,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const EXPECTED: Invocation = Invocation {
        ship_index: ARILOU_SHIP_INDEX,
        sequence: 42,
    };
    const START: Checkpoint = Checkpoint::Started {
        invocation: EXPECTED,
    };
    const NATURAL: Checkpoint = terminal(EXPECTED, Outcome::Natural);
    const CANCELLED: Checkpoint = terminal(EXPECTED, Outcome::Cancelled);

    const fn terminal(invocation: Invocation, outcome: Outcome) -> Checkpoint {
        Checkpoint::Terminal {
            invocation,
            outcome,
        }
    }

    #[test]
    fn a_single_ordered_natural_pair_qualifies() {
        assert!(completed_arilou(EXPECTED, [START, NATURAL]));
        assert!(!completed_arilou(EXPECTED, [START]));
    }

    #[test]
    fn a_single_ordered_player_exit_pair_qualifies() {
        assert!(completed_arilou(EXPECTED, [START, CANCELLED]));
        assert!(!completed_arilou(EXPECTED, [CANCELLED, START]));
        assert!(!completed_arilou(EXPECTED, [START, CANCELLED, CANCELLED]));
        assert!(!completed_arilou(EXPECTED, [START, CANCELLED, NATURAL]));
    }

    #[test]
    fn wrong_ship_does_not_qualify_even_with_same_sequence() {
        let other = Invocation {
            ship_index: 2,
            ..EXPECTED
        };
        let pair = [
            Checkpoint::Started { invocation: other },
            terminal(other, Outcome::Natural),
        ];
        assert!(!completed_arilou(EXPECTED, [START, pair[1]]));
        assert!(!completed_arilou(other, pair));
    }

    #[test]
    fn stale_or_wrong_invocation_cannot_supply_either_boundary() {
        for sequence in [41, 43] {
            let other = Invocation {
                sequence,
                ..EXPECTED
            };
            let start = Checkpoint::Started { invocation: other };
            let end = terminal(other, Outcome::Natural);
            assert!(!completed_arilou(EXPECTED, [start, NATURAL]));
            assert!(!completed_arilou(EXPECTED, [START, end]));
            assert!(!completed_arilou(EXPECTED, [start, end]));
            assert!(completed_arilou(EXPECTED, [start, end, START, NATURAL]));
        }
    }

    #[test]
    fn duplicate_terminal_invalidates_the_pair() {
        assert!(!completed_arilou(EXPECTED, [START, NATURAL, NATURAL]));
        assert!(!completed_arilou(EXPECTED, [START, NATURAL, CANCELLED]));
        assert!(!completed_arilou(EXPECTED, [START, START, NATURAL]));
    }

    #[test]
    fn terminal_before_start_never_qualifies() {
        assert!(!completed_arilou(EXPECTED, [NATURAL, START]));
        assert!(!completed_arilou(EXPECTED, [NATURAL, START, NATURAL]));
    }

    #[test]
    fn abort_unavailable_and_non_video_outcomes_never_qualify() {
        for outcome in [
            Outcome::Interrupted,
            Outcome::Unavailable,
            Outcome::NotVideo,
        ] {
            assert!(!completed_arilou(
                EXPECTED,
                [START, terminal(EXPECTED, outcome)]
            ));
        }
        let interrupted = terminal(EXPECTED, Outcome::Interrupted);
        assert!(!completed_arilou(EXPECTED, [START, interrupted, NATURAL]));
        assert!(!completed_arilou(EXPECTED, [START, interrupted, CANCELLED]));
    }

    #[test]
    fn no_ship_spin_evidence_cannot_qualify() {
        assert!(!completed_arilou(EXPECTED, []));
    }
}
