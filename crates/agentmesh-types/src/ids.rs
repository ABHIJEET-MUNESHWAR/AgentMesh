//! Strongly-typed identifiers. UUID-backed ids are opaque; string-backed ids
//! validate their invariants on construction so a malformed id cannot exist.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::InvalidInput;

/// Maximum length of a tenant identifier.
pub const MAX_TENANT_LEN: usize = 64;
/// Maximum length of a tool name.
pub const MAX_TOOL_NAME_LEN: usize = 64;

macro_rules! uuid_id {
    ($(#[$m:meta])* $name:ident) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(Uuid);

        impl $name {
            /// Generates a fresh random identifier.
            #[must_use]
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }

            /// Wraps an existing UUID.
            #[must_use]
            pub const fn from_uuid(id: Uuid) -> Self {
                Self(id)
            }

            /// Returns the underlying UUID.
            #[must_use]
            pub const fn as_uuid(&self) -> Uuid {
                self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.0)
            }
        }

        impl FromStr for $name {
            type Err = InvalidInput;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Uuid::parse_str(s)
                    .map(Self)
                    .map_err(|_| InvalidInput::InvalidId(s.to_owned()))
            }
        }
    };
}

uuid_id!(
    /// Identifies a registered agent configuration.
    AgentId
);
uuid_id!(
    /// Identifies a single agent run (one task execution).
    RunId
);
uuid_id!(
    /// Identifies a single step within a run.
    StepId
);

/// A validated tenant identifier used for isolation and per-tenant limits.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct TenantId(String);

impl TenantId {
    /// Creates a tenant id, rejecting empty or over-long values.
    ///
    /// # Errors
    /// Returns [`InvalidInput`] if empty or longer than [`MAX_TENANT_LEN`].
    pub fn new(raw: impl Into<String>) -> Result<Self, InvalidInput> {
        let raw = raw.into();
        if raw.is_empty() {
            return Err(InvalidInput::Empty { field: "tenant_id" });
        }
        if raw.len() > MAX_TENANT_LEN {
            return Err(InvalidInput::TooLong {
                field: "tenant_id",
                max: MAX_TENANT_LEN,
            });
        }
        Ok(Self(raw))
    }

    /// Borrows the string value.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TenantId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for TenantId {
    type Error = InvalidInput;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<TenantId> for String {
    fn from(value: TenantId) -> Self {
        value.0
    }
}

/// A validated tool name: lower-case identifier of `[a-z0-9_.-]`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ToolName(String);

impl ToolName {
    /// Creates a tool name, enforcing the identifier charset and length.
    ///
    /// # Errors
    /// Returns [`InvalidInput`] if empty, too long, or containing invalid chars.
    pub fn new(raw: impl Into<String>) -> Result<Self, InvalidInput> {
        let raw = raw.into();
        if raw.is_empty() {
            return Err(InvalidInput::Empty { field: "tool_name" });
        }
        if raw.len() > MAX_TOOL_NAME_LEN {
            return Err(InvalidInput::TooLong {
                field: "tool_name",
                max: MAX_TOOL_NAME_LEN,
            });
        }
        if !raw
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '.' | '-'))
        {
            return Err(InvalidInput::InvalidToolName(raw));
        }
        Ok(Self(raw))
    }

    /// Borrows the string value.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ToolName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for ToolName {
    type Error = InvalidInput;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<ToolName> for String {
    fn from(value: ToolName) -> Self {
        value.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuid_id_roundtrips_through_string() {
        let id = RunId::new();
        let parsed: RunId = id.to_string().parse().unwrap();
        assert_eq!(id, parsed);
    }

    #[test]
    fn bad_uuid_is_rejected() {
        let err = "not-a-uuid".parse::<RunId>().unwrap_err();
        assert_eq!(err.code(), "invalid_id");
    }

    #[test]
    fn tenant_id_rejects_empty_and_long() {
        assert_eq!(TenantId::new("").unwrap_err().code(), "empty");
        let long = "x".repeat(MAX_TENANT_LEN + 1);
        assert_eq!(TenantId::new(long).unwrap_err().code(), "too_long");
        assert_eq!(TenantId::new("acme").unwrap().as_str(), "acme");
    }

    #[test]
    fn tool_name_enforces_charset() {
        assert!(ToolName::new("http.get").is_ok());
        assert!(ToolName::new("web_search-v2").is_ok());
        assert_eq!(
            ToolName::new("BadName").unwrap_err().code(),
            "invalid_tool_name"
        );
        assert_eq!(ToolName::new("").unwrap_err().code(), "empty");
    }

    #[test]
    fn tool_name_serde_transparent() {
        let name = ToolName::new("web_search").unwrap();
        let json = serde_json::to_string(&name).unwrap();
        assert_eq!(json, "\"web_search\"");
        let back: ToolName = serde_json::from_str(&json).unwrap();
        assert_eq!(back, name);
    }
}
