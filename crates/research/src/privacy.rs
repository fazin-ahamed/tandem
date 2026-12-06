// SPDX-License-Identifier: AGPL-3.0-only

//! The rule that says a stored answer names no person and carries no fixture text.
//!
//! `jsonb_holds_no_person_keys` enforces this in SQL (0012) over nested objects and arrays alike. This is the
//! same vocabulary on the Rust side, so a writer refuses what the database would refuse and names the word it
//! refused on, and so an answer can be checked once more on its way out of a process.
//!
//! It lives here rather than beside the shadow tables because it guards more than them: the research registry,
//! the evidence pack and the operator answers are all checked with it.

use anyhow::{Result, ensure};
use serde_json::Value;

/// The same vocabulary `jsonb_holds_no_person_keys` enforces in 0012, so the Rust writer refuses what the
/// database would refuse and says which word it refused on.
pub const BANNED_KEYS: &[&str] = &[
    "user_id",
    "handle",
    "member",
    "participant",
    "email",
    "device_id",
    "prompt",
    "code",
    "command",
    "command_text",
    "file_path",
    "diff",
    "free_text",
];

/// Walks a value and refuses a banned key at any depth. A key is what is refused, never a value: the rule is
/// about attribution and fixture text, and it says nothing about a number.
pub fn check_person_free(field: &str, value: &Value) -> Result<()> {
    match value {
        Value::Object(entries) => {
            for (key, child) in entries {
                ensure!(
                    !BANNED_KEYS.contains(&key.as_str()),
                    "{field} may not carry a {key} key"
                );
                check_person_free(field, child)?;
            }
            Ok(())
        }
        Value::Array(items) => {
            for child in items {
                check_person_free(field, child)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}
