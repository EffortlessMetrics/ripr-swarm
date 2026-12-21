//! Compile-time distinct command, repair-receipt, and attempt-bound receipt
//! identities (#4808 / ID05).
//!
//! Wire spellings stay compatible with #4804; these wrappers reject cross-class
//! aliases at parse time. [`RepairAttemptId`] remains in `app::repair_attempt`;
//! receipt status tools name the same attempt-bound wire as [`ReceiptId`].

use std::fmt;

const REPAIR_ATTEMPT_ID_PREFIX: &str = "repair-attempt-";
const REPAIR_ATTEMPT_ID_HEX_LEN: usize = 24;

/// Semantic command-route identity carried on [`crate::domain::CommandSpec`].
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, serde::Serialize)]
#[serde(transparent)]
pub struct CommandId(String);

/// Exact evidence receipt handle for one durable repair attempt (MCP/CLI
/// `receipt_id` reads). Distinct from [`RepairAttemptId`] at compile time even
/// when the attempt-bound wire spelling matches.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, serde::Serialize)]
#[serde(transparent)]
pub struct ReceiptId(String);

/// Why a value was refused as one of the operational identities in this module.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OperationalIdentityParseError {
    /// The value was blank after trimming.
    Empty,
    /// The value has the wrong shape for the requested identity, often because
    /// it is another identity class.
    WrongClass {
        /// The trimmed value that was refused.
        value: String,
        /// The identity or field the parser expected, for the message.
        expected: &'static str,
    },
    /// A textual field contains a NUL byte.
    EmbeddedNul,
}

impl std::error::Error for OperationalIdentityParseError {}

impl fmt::Display for OperationalIdentityParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => formatter.write_str("identity value must not be empty"),
            Self::WrongClass { value, expected } => {
                write!(formatter, "value `{value}` is not a {expected}")
            }
            Self::EmbeddedNul => formatter.write_str("identity value must not contain NUL"),
        }
    }
}

impl<'de> serde::Deserialize<'de> for CommandId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::parse(&value).map_err(serde::de::Error::custom)
    }
}

impl<'de> serde::Deserialize<'de> for ReceiptId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::parse(&value).map_err(serde::de::Error::custom)
    }
}

fn nonempty_trimmed(value: &str) -> Result<String, OperationalIdentityParseError> {
    if value.contains('\0') {
        return Err(OperationalIdentityParseError::EmbeddedNul);
    }
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(OperationalIdentityParseError::Empty);
    }
    Ok(trimmed.to_string())
}

fn is_snapshot_or_gap_prefix(value: &str) -> bool {
    value.starts_with("snapshot:") || value.starts_with("gap:")
}

fn is_diagnostic_result_prefix(value: &str) -> bool {
    value.starts_with("ripr-document-diagnostics-v2:")
        || value.starts_with("ripr-workspace-diagnostics-v2:")
}

fn is_repair_attempt_wire(value: &str) -> bool {
    let Some(suffix) = value.strip_prefix(REPAIR_ATTEMPT_ID_PREFIX) else {
        return false;
    };
    suffix.len() == REPAIR_ATTEMPT_ID_HEX_LEN
        && suffix
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

impl CommandId {
    /// Parse the governed `command_id` wire field.
    pub fn parse(value: &str) -> Result<Self, OperationalIdentityParseError> {
        let trimmed = nonempty_trimmed(value)?;
        if is_snapshot_or_gap_prefix(&trimmed)
            || trimmed.starts_with(REPAIR_ATTEMPT_ID_PREFIX)
            || trimmed.starts_with("instruction-")
            || trimmed.starts_with("action:")
            || trimmed.starts_with("probe:")
            || is_diagnostic_result_prefix(&trimmed)
        {
            return Err(OperationalIdentityParseError::WrongClass {
                value: trimmed,
                expected: "CommandId",
            });
        }
        Ok(Self(trimmed))
    }

    /// The trimmed id string.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Store a wire that already passed [`Self::parse`] or an equivalent
    /// producer check.
    pub fn from_stored(value: impl Into<String>) -> Self {
        Self(value.into())
    }
}

impl fmt::Display for CommandId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl PartialEq<str> for CommandId {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for CommandId {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<String> for CommandId {
    fn eq(&self, other: &String) -> bool {
        self.as_str() == other.as_str()
    }
}

impl ReceiptId {
    /// Parse an attempt-bound receipt handle (`receipt_id` on MCP/CLI reads).
    pub fn parse(value: &str) -> Result<Self, OperationalIdentityParseError> {
        let trimmed = nonempty_trimmed(value)?;
        if !is_repair_attempt_wire(&trimmed) {
            return Err(OperationalIdentityParseError::WrongClass {
                value: trimmed,
                expected: "ReceiptId (attempt-bound `repair-attempt-<24 lowercase hex>` handle)",
            });
        }
        Ok(Self(trimmed))
    }

    /// The trimmed id string.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Attempt-bound receipt handle for an already-validated durable attempt id.
    pub fn from_attempt_bound_wire(wire: &str) -> Result<Self, OperationalIdentityParseError> {
        Self::parse(wire)
    }
}

impl fmt::Display for ReceiptId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// `RepairAttemptId` wire validation shared with `app::repair_attempt` so both
/// authorities agree on the attempt-bound spelling (#2927 / #4808).
pub fn repair_attempt_wire_is_valid(value: &str) -> bool {
    is_repair_attempt_wire(value.trim())
}

#[cfg(test)]
mod tests;
