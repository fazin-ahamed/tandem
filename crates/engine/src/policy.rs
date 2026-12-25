// SPDX-License-Identifier: AGPL-3.0-only
//! Published, versioned crediting policies. A policy's digest travels with every figure computed under it.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub id: String,
    /// "pilot" or "approved" may be published; "shadow" never reaches a program.
    pub approval: Approval,
    pub metric_definition: String,
    pub evidence: Evidence,
    pub allowance: Allowance,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Approval {
    Pilot,
    Approved,
    Shadow,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub direct_hold_ms: i64,
    pub bridge_gap_ms: i64,
    pub heartbeat_gap_ms: i64,
    pub reading_cap_ms: i64,
    pub reading_words_per_minute: i64,
    pub reading_base_ms: i64,
    pub focus_validity_ms: i64,
    pub liveness_ms: i64,
    pub liveness_tolerance_ms: i64,
    pub clock_tolerance_ms: i64,
    /// Absent from the policies that came before it, whose digests must not move.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attention: Option<Attention>,
}

/// Ties time to what a person did, not only to signs that somebody was at the computer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attention {
    /// While an agent works on the project, a quiet gap of yours closes only when it is this short.
    pub run_bridge_ms: i64,
    /// Leaving for another window this briefly, with no agent at work, isn't leaving.
    pub trip_ms: i64,
    /// Input with nothing done counts only this close to something you did.
    pub presence_reach_ms: i64,
    /// Moving through files counts only this close to a prompt, an edit, a check or an agent's reply.
    pub navigation_reach_ms: i64,
    /// Reading time for each line the agent changed, on top of its reply.
    pub line_read_ms: i64,
    /// A reply can wait this long for you to come back and read it.
    pub reply_expiry_ms: i64,
    /// Enables device-scoped corroboration and bounds inferred review by measured input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_multiple: Option<i64>,
    /// Enables context-sensitive gaps and a separate review rate for named follow-ups.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub followup_words_per_minute: Option<i64>,
    /// Maximum additional review supported by a measured follow-up on the same task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reflection_cap_ms: Option<i64>,
}

/// What, if anything, a policy adds for time no person occupied.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "model", rename_all = "snake_case")]
pub enum Allowance {
    /// Human time only.
    None,
    /// PRD v3 section 9.3: small task-linked shares with a daily ceiling.
    TaskLinked(TaskLinked),
    /// PRD v3.1 section 9.7: evaluated delegated execution with diminishing credit in a rolling window.
    Diminishing(Diminishing),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskLinked {
    pub attended_waiting: bool,
    pub delegated: bool,
    pub human_share: (i64, i64),
    pub waiting_share: (i64, i64),
    pub agent_share: (i64, i64),
    pub review_multiple: i64,
    pub task_cap_ms: i64,
    pub daily_cap_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Diminishing {
    pub window_ms: i64,
    /// Rising limits on the execution that earned credit inside the window. Beyond the last one, nothing.
    pub tiers: Vec<Step>,
    /// A task's delegated credit stays within this multiple of the human time put into it.
    pub human_multiple: i64,
    /// How long after a run a direction or evaluation can still speak for it.
    pub evaluation_horizon_ms: i64,
    /// Your credited time on the task after a run before it counts as evaluated.
    pub min_evaluation_ms: i64,
    /// How long delegated execution still counts after the last operation that moved the work on.
    pub progress_window_ms: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub upto_ms: i64,
    pub share: (i64, i64),
}

#[derive(Debug, thiserror::Error)]
pub enum PolicyError {
    #[error("not a policy file: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("policy value out of range: {0}")]
    Range(&'static str),
}

impl Policy {
    pub fn from_toml(text: &str) -> Result<Self, PolicyError> {
        let policy: Policy = toml::from_str(text)?;
        let e = &policy.evidence;
        if [
            e.direct_hold_ms,
            e.bridge_gap_ms,
            e.heartbeat_gap_ms,
            e.reading_cap_ms,
            e.focus_validity_ms,
            e.liveness_ms,
        ]
        .iter()
        .any(|v| !(0..=3_600_000).contains(v))
        {
            return Err(PolicyError::Range(
                "evidence windows must be at most an hour",
            ));
        }
        if let Some(a) = &e.attention {
            if let Some(rate) = a.followup_words_per_minute
                && (rate <= 0 || a.review_multiple.is_some())
            {
                return Err(PolicyError::Range("follow-up review"));
            }
            if let Some(cap) = a.reflection_cap_ms
                && (!(1..=90_000).contains(&cap) || a.followup_words_per_minute.is_none())
            {
                return Err(PolicyError::Range("task reflection"));
            }
            let windows = [
                a.run_bridge_ms,
                a.trip_ms,
                a.presence_reach_ms,
                a.navigation_reach_ms,
                a.line_read_ms,
            ];
            if windows.iter().any(|v| !(0..=3_600_000).contains(v))
                // A history is cut where nothing reaches across.
                || a.review_multiple.is_some_and(|n| !(1..=60).contains(&n))
                || !(0..crate::checkpoint::QUIET_MS).contains(&a.reply_expiry_ms)
            {
                return Err(PolicyError::Range("attention windows"));
            }
        }
        if e.reading_words_per_minute <= 0 {
            return Err(PolicyError::Range("reading speed"));
        }
        let fraction = |(n, d): (i64, i64)| d > 0 && (0..=d).contains(&n);
        match &policy.allowance {
            Allowance::None => {}
            Allowance::TaskLinked(a) => {
                if ![a.human_share, a.waiting_share, a.agent_share]
                    .into_iter()
                    .all(fraction)
                {
                    return Err(PolicyError::Range("shares must be fractions of one"));
                }
            }
            Allowance::Diminishing(d) => {
                let rising = d.tiers.windows(2).all(|w| w[0].upto_ms < w[1].upto_ms);
                if d.window_ms <= 0 || d.tiers.is_empty() || !rising || d.tiers[0].upto_ms <= 0 {
                    return Err(PolicyError::Range(
                        "tiers must rise inside a positive window",
                    ));
                }
                if !d.tiers.iter().all(|t| fraction(t.share)) || d.human_multiple < 0 {
                    return Err(PolicyError::Range("shares must be fractions of one"));
                }
            }
        }
        Ok(policy)
    }

    pub fn strict() -> Self {
        Self::from_toml(include_str!("../../../policies/strict-v1.toml"))
            .expect("built-in policy is valid")
    }

    /// Shared default for the server, recorder and tray. Keep strict() pinned to v1 for replay and models.
    pub fn published_strict() -> Self {
        Self::strict_v5()
    }

    /// Human time with measured typing and evidence of attention.
    pub fn strict_v2() -> Self {
        Self::from_toml(include_str!("../../../policies/strict-v2.toml"))
            .expect("built-in policy is valid")
    }

    /// Experimental. Never select this through published_strict without validation.
    pub fn strict_v3() -> Self {
        Self::from_toml(include_str!("../../../policies/strict-v3.toml"))
            .expect("built-in policy is valid")
    }

    /// Device-scoped review with explicit project-switch boundaries.
    pub fn strict_v4() -> Self {
        Self::from_toml(include_str!("../../../policies/strict-v4.toml"))
            .expect("built-in policy is valid")
    }

    /// Review and investigation linked to sustained activity on a task.
    pub fn strict_v5() -> Self {
        Self::from_toml(include_str!("../../../policies/strict-v5.toml"))
            .expect("built-in policy is valid")
    }

    /// Strict rules under their own name, for official figures a signed model estimates.
    pub fn model() -> Self {
        Self::from_toml(include_str!("../../../policies/model-v1.toml"))
            .expect("built-in policy is valid")
    }

    pub fn attended() -> Self {
        Self::from_toml(include_str!("../../../policies/attended-v1.toml"))
            .expect("built-in policy is valid")
    }

    pub fn delegated() -> Self {
        Self::from_toml(include_str!("../../../policies/delegated-v1.toml"))
            .expect("built-in policy is valid")
    }

    /// The proposal waiting for approval. Shadow until Hack Club agrees.
    pub fn diminishing() -> Self {
        Self::from_toml(include_str!("../../../policies/delegated-v2.toml"))
            .expect("built-in policy is valid")
    }

    /// SHA-256 over the canonical JSON form, so formatting changes don't change it.
    pub fn digest(&self) -> String {
        let canonical = serde_json::to_value(self)
            .expect("policies serialize")
            .to_string();
        format!("sha256:{:x}", Sha256::digest(canonical.as_bytes()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_policies_load_and_only_strict_may_be_published() {
        let strict = Policy::strict();
        assert_eq!(strict.id, "strict-v1");
        assert_eq!(strict.allowance, Allowance::None);
        // The model policy is the strict rules under its own name.
        let model = Policy::model();
        assert_eq!(model.evidence, strict.evidence);
        assert_eq!(model.allowance, strict.allowance);
        assert_ne!(model.digest(), strict.digest());
        assert!(
            !serde_json::to_string(&strict)
                .unwrap()
                .contains("attention")
        );
        let published = Policy::published_strict();
        assert_eq!(published.id, "strict-v5");
        assert_eq!(published.approval, Approval::Pilot);
        assert_eq!(published.allowance, Allowance::None);
        assert_ne!(published.digest(), strict.digest());
        for shadow in [
            Policy::strict_v3(),
            Policy::attended(),
            Policy::delegated(),
            Policy::diminishing(),
        ] {
            assert_eq!(shadow.approval, Approval::Shadow, "{}", shadow.id);
            assert_ne!(strict.digest(), shadow.digest());
        }
        assert!(matches!(Policy::delegated().allowance, Allowance::TaskLinked(a) if a.delegated));
        assert!(matches!(Policy::attended().allowance, Allowance::TaskLinked(a) if !a.delegated));
        let Allowance::Diminishing(d) = Policy::diminishing().allowance else {
            panic!("delegated-v2 is diminishing")
        };
        assert_eq!(
            d.tiers
                .iter()
                .map(|t| (t.upto_ms / 60_000, t.share))
                .collect::<Vec<_>>(),
            vec![(60, (1, 1)), (180, (1, 2)), (300, (1, 4))]
        );
        assert_eq!(strict.digest(), Policy::strict().digest());
    }

    #[test]
    fn followup_rate_is_positive_and_cannot_select_two_review_rules() {
        let policy = include_str!("../../../policies/strict-v4.toml");
        for value in ["0", "-1", "110\nreview_multiple = 18"] {
            assert!(
                Policy::from_toml(&policy.replace(
                    "followup_words_per_minute = 230",
                    &format!("followup_words_per_minute = {value}")
                ))
                .is_err()
            );
        }
    }

    #[test]
    fn reflection_requires_scoped_followups_and_a_bounded_window() {
        let policy = include_str!("../../../policies/strict-v5.toml");
        for cap in ["0", "90_001", "-1"] {
            assert!(
                Policy::from_toml(&policy.replace("90_000\nfollowup", &format!("{cap}\nfollowup")))
                    .is_err()
            );
        }
        assert!(Policy::from_toml(&policy.replace("followup_words_per_minute = 230", "")).is_err());
    }

    #[test]
    fn unknown_policy_fields_and_falling_tiers_are_refused() {
        let text = include_str!("../../../policies/delegated-v2.toml");
        assert!(
            Policy::from_toml(
                &text.replace("human_multiple = 3", "human_multiple = 3\nsecret_bonus = 2")
            )
            .is_err()
        );
        assert!(Policy::from_toml(&text.replace("upto_ms = 10_800_000", "upto_ms = 1")).is_err());
        assert!(Policy::from_toml(&text.replace("share = [1, 4]", "share = [3, 2]")).is_err());
    }
}
