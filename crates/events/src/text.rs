// SPDX-License-Identifier: AGPL-3.0-only
//! The only kinds of string an event may carry. None allows a slash, so no path fits.

use serde::{Deserialize, Deserializer, Serialize};

macro_rules! restricted {
    ($(#[$doc:meta])* $name:ident, $max:literal, $allowed:expr) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
        pub struct $name(String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Option<Self> {
                let value = value.into();
                let allowed: fn(char) -> bool = $allowed;
                (!value.is_empty() && value.len() <= $max && value.chars().all(allowed) && !value.contains(".."))
                    .then_some(Self(value))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let value = String::deserialize(deserializer)?;
                Self::new(value).ok_or_else(|| serde::de::Error::custom("string not allowed here"))
            }
        }
    };
}

restricted!(
    /// A random or keyed identifier.
    Opaque, 128, |c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':')
);
restricted!(
    /// A lowercase name such as an adapter or capability.
    Slug, 48, |c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.')
);
restricted!(
    /// A short display label such as a language, version or model name.
    Label, 48, |c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '+' | '#' | '*' | '(' | ')')
);
