// SPDX-License-Identifier: AGPL-3.0-only
//! Offline only. A receipt links an existing measured interval to a draft.
//! It cannot turn an input point, device presence or the return itself into time.
use super::guard::{Binding, Epoch, Evidence, Mask, Reason, Sample, Scope, index, resolve};
use tandem_engine::Span;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Draft {
    pub epoch: Epoch,
    pub checkout: u32,
    pub attempt: u32,
    pub revision: u32,
    pub draft: u32,
    pub scope: Scope,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Return {
    pub parent: Draft,
    pub at: i64,
}

// Only native measurements whose original immutable identity survived the
// detour can participate. Two reports from the same origin don't make a match.
pub fn reconnect(
    grant: Option<u32>,
    window: Span,
    bindings: &[Binding],
    measurements: &[(Draft, Sample)],
    actions: &[Return],
    interruptions: &[Sample],
) -> Result<Mask, Reason> {
    let Some(g) = grant else {
        return Ok(Mask::default());
    };
    let actions = index(actions.iter().filter(|r| r.parent.epoch.grant == g), |r| {
        (r.parent.epoch, r.parent.draft)
    })?;
    let rows = index(
        measurements.iter().filter(|(_, s)| s.epoch.grant == g),
        |(_, s)| (s.epoch, s.occurrence),
    )?;
    let stops = index(interruptions.iter().filter(|s| s.epoch.grant == g), |s| {
        (s.epoch, s.occurrence)
    })?;
    if rows.len() + stops.len() + actions.len() > super::guard::LIMIT {
        return Err(Reason::Capacity);
    }
    let mut samples: Vec<Sample> = vec![];
    for stop in stops.into_values() {
        if !matches!(stop.evidence, Evidence::Interrupted | Evidence::Unavailable) {
            return Err(Reason::Conflict);
        }
        samples.push(*stop);
    }
    for &(draft, mut sample) in rows.into_values() {
        if draft.epoch != sample.epoch
            || draft.scope.task.is_none()
            || sample.evidence != Evidence::Measured(draft.scope)
        {
            return Err(Reason::Conflict);
        }
        let linked = actions.get(&(draft.epoch, draft.draft)).is_some_and(|r| {
            r.parent == draft
                && r.at >= sample.monotonic.end
                && r.at.saturating_sub(sample.monotonic.start) < 900_000
                && bindings.iter().any(|b| {
                    b.epoch == draft.epoch
                        && r.at < b.monotonic.end
                        && b.utc_start
                            .checked_add(r.at.saturating_sub(b.monotonic.start))
                            .is_some_and(|at| at < window.end)
                })
                && !samples.iter().any(|s| {
                    s.epoch == draft.epoch
                        && matches!(s.evidence, Evidence::Interrupted | Evidence::Unavailable)
                        && s.monotonic.start <= r.at
                })
        });
        if !linked {
            sample.evidence = Evidence::Unbound;
        }
        samples.push(sample);
    }
    resolve(grant, window, bindings, &samples)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EPOCH, REVIEW, WINDOW, binding, sample};

    #[test]
    fn hide_the_middle_and_swap_the_parent_without_changing_time() {
        let d = Draft {
            epoch: EPOCH,
            checkout: 1,
            attempt: 2,
            revision: 3,
            draft: 4,
            scope: REVIEW,
        };
        let first = sample(Span::new(0, 4000), Evidence::Measured(REVIEW));
        let last = Sample {
            occurrence: 2,
            ..sample(Span::new(22000, 28000), Evidence::Measured(REVIEW))
        };
        let back = Return {
            parent: d,
            at: 28000,
        };
        let check = |parent, stops: &[Sample]| {
            reconnect(
                Some(1),
                WINDOW,
                &[binding(REVIEW)],
                &[(d, last), (d, first), (d, last)],
                &[Return { parent, ..back }],
                stops,
            )
            .unwrap()
            .support
            .iter()
            .map(|s| s.0.len())
            .sum::<i64>()
        };
        assert_eq!(check(d, &[]), 10000);
        for other in [
            Draft { attempt: 1, ..d },
            Draft { revision: 4, ..d },
            Draft { checkout: 2, ..d },
            Draft { draft: 5, ..d },
            Draft {
                scope: Scope {
                    task: Some(3),
                    ..REVIEW
                },
                ..d
            },
        ] {
            assert_eq!(check(other, &[]), 0);
        }
        let stop = Sample {
            occurrence: 3,
            ..sample(Span::new(11000, 12000), Evidence::Interrupted)
        };
        assert_eq!(check(d, &[stop]), 0);
        let other = Sample {
            epoch: Epoch {
                device: crate::B,
                ..EPOCH
            },
            ..stop
        };
        let linked = reconnect(
            Some(1),
            WINDOW,
            &[
                binding(REVIEW),
                Binding {
                    epoch: other.epoch,
                    ..binding(REVIEW)
                },
            ],
            &[(d, first), (d, last)],
            &[back],
            &[other],
        )
        .unwrap();
        assert_eq!(linked.support.iter().map(|s| s.0.len()).sum::<i64>(), 10000);
        let unmeasured = Sample {
            evidence: Evidence::DeviceInput,
            ..first
        };
        assert_eq!(
            reconnect(
                Some(1),
                WINDOW,
                &[binding(REVIEW)],
                &[(d, unmeasured)],
                &[back],
                &[]
            ),
            Err(Reason::Conflict)
        );
        assert_eq!(
            reconnect(
                None,
                WINDOW,
                &[binding(REVIEW)],
                &[(d, first)],
                &[back],
                &[]
            ),
            Ok(Mask::default())
        );
    }
}
