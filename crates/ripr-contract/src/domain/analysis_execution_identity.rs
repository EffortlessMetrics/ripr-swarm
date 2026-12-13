//! Compile-time distinct analysis execution, completed snapshot, diagnostic
//! result, and continuation identities (#4807 / ID04).
//!
//! Wire spellings stay compatible with #4804; these wrappers reject cross-class
//! aliases at parse time.

use std::fmt;

/// One refresh/analysis execution echoed on agent surfaces as `snapshot_id`.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct AnalysisAttemptId(String);

/// Immutable completed analysis meaning for one snapshot handle.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct CompletedAnalysisSnapshotId(String);

/// One bounded standard-LSP diagnostic projection for a completed snapshot.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct DiagnosticResultId(String);

/// One deterministic pagination/continuation page over an immutable snapshot.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ContinuationId(String);

/// Why a value was refused as one of the execution identities in this module.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AnalysisExecutionIdentityParseError {
    /// The value was blank after trimming, or was `snapshot:` with no
    /// generation.
    Empty,
    /// The value has the wrong shape for the requested identity, often
    /// because it is another identity class.
    WrongClass {
        /// The trimmed value that was refused.
        value: String,
        /// The identity or field the parser expected, for the message.
        expected: &'static str,
    },
}

impl std::error::Error for AnalysisExecutionIdentityParseError {}

impl fmt::Display for AnalysisExecutionIdentityParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("identity value must not be empty"),
            Self::WrongClass { value, expected } => {
                write!(f, "value `{value}` is not a {expected}")
            }
        }
    }
}

fn nonempty_trimmed(
    value: &str,
    _label: &'static str,
) -> Result<String, AnalysisExecutionIdentityParseError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(AnalysisExecutionIdentityParseError::Empty);
    }
    Ok(trimmed.to_string())
}

fn is_refresh_generation_echo(value: &str) -> bool {
    let Some(rest) = value.strip_prefix("snapshot:") else {
        return false;
    };
    !rest.is_empty() && rest.chars().all(|ch| ch.is_ascii_digit())
}

fn is_completed_snapshot_handle(value: &str) -> bool {
    if is_refresh_generation_echo(value) {
        return false;
    }
    value.starts_with("snapshot:sha256:")
        || value.starts_with("snapshot:input:")
        || (value.starts_with("snapshot:") && value.matches(':').count() >= 2)
}

impl AnalysisAttemptId {
    /// Builds the `snapshot:<generation>` id for a refresh generation.
    pub fn from_refresh_generation(generation: u64) -> Self {
        Self(format!("snapshot:{generation}"))
    }

    /// Parses a `snapshot_id` echoed by an agent. The trimmed value must be
    /// `snapshot:` followed by a `u64` generation.
    pub fn parse_agent_snapshot_id(
        value: &str,
    ) -> Result<Self, AnalysisExecutionIdentityParseError> {
        let trimmed = nonempty_trimmed(value, "AnalysisAttemptId")?;
        let generation = trimmed.strip_prefix("snapshot:").ok_or_else(|| {
            AnalysisExecutionIdentityParseError::WrongClass {
                value: trimmed.clone(),
                expected: "refresh-generation AnalysisAttemptId (`snapshot_id` echo)",
            }
        })?;
        if generation.is_empty() {
            return Err(AnalysisExecutionIdentityParseError::Empty);
        }
        if generation.parse::<u64>().is_err() {
            return Err(AnalysisExecutionIdentityParseError::WrongClass {
                value: trimmed,
                expected: "refresh-generation AnalysisAttemptId (`snapshot:{generation}`)",
            });
        }
        Ok(Self(trimmed))
    }

    /// The trimmed id string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl CompletedAnalysisSnapshotId {
    /// Parses a completed snapshot handle: a trimmed `snapshot:` value with
    /// at least two colons, such as `snapshot:sha256:...` or
    /// `snapshot:input:...`. A refresh-generation echo (`snapshot:<digits>`)
    /// is refused.
    pub fn parse(value: &str) -> Result<Self, AnalysisExecutionIdentityParseError> {
        let trimmed = nonempty_trimmed(value, "CompletedAnalysisSnapshotId")?;
        if !is_completed_snapshot_handle(&trimmed) {
            return Err(AnalysisExecutionIdentityParseError::WrongClass {
                value: trimmed,
                expected: "CompletedAnalysisSnapshotId (completed snapshot handle)",
            });
        }
        Ok(Self(trimmed))
    }

    /// The trimmed id string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl DiagnosticResultId {
    /// Parses a diagnostic result id: `ripr-document-diagnostics-v2` or
    /// `ripr-workspace-diagnostics-v2`, a colon, and 16 hex digits.
    pub fn from_producer_id(value: &str) -> Result<Self, AnalysisExecutionIdentityParseError> {
        let trimmed = nonempty_trimmed(value, "DiagnosticResultId")?;
        let Some((prefix, digest)) = trimmed.split_once(':') else {
            return Err(AnalysisExecutionIdentityParseError::WrongClass {
                value: trimmed,
                expected: "DiagnosticResultId (`<prefix>:<digest>`)",
            });
        };
        let valid_prefix = matches!(
            prefix,
            "ripr-document-diagnostics-v2" | "ripr-workspace-diagnostics-v2"
        );
        let valid_digest = digest.len() == 16 && digest.chars().all(|ch| ch.is_ascii_hexdigit());
        if !(valid_prefix && valid_digest) {
            return Err(AnalysisExecutionIdentityParseError::WrongClass {
                value: trimmed,
                expected: "DiagnosticResultId",
            });
        }
        Ok(Self(trimmed))
    }

    /// The trimmed id string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl ContinuationId {
    /// Parses a request's `continuation_id`. Any nonblank value is accepted
    /// unless it starts with another identity's prefix (`snapshot:`, `gap:`,
    /// `action:`, `instruction-`, or a diagnostic result prefix).
    pub fn parse_request(value: &str) -> Result<Self, AnalysisExecutionIdentityParseError> {
        Self::parse_shared(value, "continuation_id")
    }

    /// Parses a success response's `continuation_identity` alias, with the
    /// same rules as [`Self::parse_request`].
    pub fn parse_success_alias(value: &str) -> Result<Self, AnalysisExecutionIdentityParseError> {
        Self::parse_shared(value, "continuation_identity")
    }

    fn parse_shared(
        value: &str,
        label: &'static str,
    ) -> Result<Self, AnalysisExecutionIdentityParseError> {
        let trimmed = nonempty_trimmed(value, "ContinuationId")?;
        if trimmed.starts_with("snapshot:")
            || trimmed.starts_with("gap:")
            || trimmed.starts_with("action:")
            || trimmed.starts_with("instruction-")
            || trimmed.starts_with("ripr-document-diagnostics-v2:")
            || trimmed.starts_with("ripr-workspace-diagnostics-v2:")
        {
            return Err(AnalysisExecutionIdentityParseError::WrongClass {
                value: trimmed,
                expected: label,
            });
        }
        Ok(Self(trimmed))
    }

    /// The trimmed id string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests;
