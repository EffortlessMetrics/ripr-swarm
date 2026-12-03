//! Provenance-bound results from an explicitly executed [`CommandSpec`].
//!
//! This type records process observations; it does not execute commands and
//! does not decide whether static RIPR evidence improved. Consumers must
//! validate a result against the producer-owned command spec and the exact
//! repository identities they observed around the run.

use super::{CommandAuthorityBoundary, CommandRole, CommandSpec};
use std::fmt;

const SHA256_PREFIX: &str = "sha256:";
const SHA256_HEX_LENGTH: usize = 64;

/// The schema version for [`VerificationExecutionResultV1`].
pub const VERIFICATION_EXECUTION_RESULT_SCHEMA_VERSION: &str = "1";

pub(crate) trait CommandSpecDigest {
    fn command_spec_sha256(&self) -> Result<String, String>;
}

/// The process-level disposition observed by a bounded command runner.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationProcessDispositionV1 {
    Completed,
    FailedToStart,
    Cancelled,
    TimedOut,
    OutputLimitExceeded,
}

/// The repository currentness classification attached to an execution result.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationCurrentnessV1 {
    Current,
    DirtyWorktree,
    HistoricalNoncurrent,
    Unavailable,
}

/// A bounded observation from one explicitly executed, producer-owned command.
///
/// A completed process is not proof that a static gap closed, that tests are
/// sufficient, or that runtime mutation was confirmed. The result only binds
/// the process observation to its command specification and repository state.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct VerificationExecutionResultV1 {
    pub schema_version: String,
    pub root_identity: String,
    pub head_before: String,
    pub head_after: String,
    pub command_spec_sha256: String,
    pub process_disposition: VerificationProcessDispositionV1,
    pub exit_status: Option<i32>,
    pub stdout_sha256: String,
    pub stderr_sha256: String,
    pub currentness: VerificationCurrentnessV1,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub exit_signal: Option<i32>,
    #[serde(default)]
    pub stdout_bytes: u64,
    #[serde(default)]
    pub stderr_bytes: u64,
    #[serde(default)]
    pub stdout_truncated: bool,
    #[serde(default)]
    pub stderr_truncated: bool,
    #[serde(default)]
    pub cancellation_requested: bool,
}

/// Validation failures for a transported execution result.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum VerificationExecutionResultValidationError {
    EmptyField(&'static str),
    InvalidSchemaVersion(String),
    InvalidHead {
        field: &'static str,
        value: String,
    },
    InvalidSha256 {
        field: &'static str,
        value: String,
    },
    RootIdentityMismatch {
        expected: String,
        actual: String,
    },
    HeadMismatch {
        field: &'static str,
        expected: String,
        actual: String,
    },
    CommandSpecInvalid(String),
    CommandSpecDigestMismatch {
        expected: String,
        actual: String,
    },
    NonVerificationCommandRole {
        role: CommandRole,
        authority_boundary: CommandAuthorityBoundary,
    },
    MissingExitStatus,
    UnexpectedExitStatus,
    CurrentnessUnavailable,
    CurrentnessHeadMismatch {
        before: String,
        after: String,
    },
}

impl fmt::Display for VerificationExecutionResultValidationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyField(field) => write!(formatter, "{field} must not be empty"),
            Self::InvalidSchemaVersion(version) => {
                write!(
                    formatter,
                    "unsupported verification result schema version {version:?}"
                )
            }
            Self::InvalidHead { field, value } => {
                write!(
                    formatter,
                    "{field} must be a full 40-character Git SHA, got {value:?}"
                )
            }
            Self::InvalidSha256 { field, value } => {
                write!(
                    formatter,
                    "{field} must be sha256:<64 lowercase hex>, got {value:?}"
                )
            }
            Self::RootIdentityMismatch { expected, actual } => write!(
                formatter,
                "verification result root identity mismatch: expected {expected:?}, got {actual:?}"
            ),
            Self::HeadMismatch {
                field,
                expected,
                actual,
            } => write!(
                formatter,
                "verification result {field} mismatch: expected {expected:?}, got {actual:?}"
            ),
            Self::CommandSpecInvalid(error) => {
                write!(
                    formatter,
                    "verification result command spec is invalid: {error}"
                )
            }
            Self::CommandSpecDigestMismatch { expected, actual } => write!(
                formatter,
                "verification result command spec digest mismatch: expected {expected}, got {actual}"
            ),
            Self::NonVerificationCommandRole {
                role,
                authority_boundary,
            } => write!(
                formatter,
                "verification result requires a verify command with verification_route_only, got role {role:?} and authority {authority_boundary:?}"
            ),
            Self::MissingExitStatus => {
                write!(
                    formatter,
                    "completed verification result is missing exit_status"
                )
            }
            Self::UnexpectedExitStatus => write!(
                formatter,
                "non-completed verification result must not carry exit_status"
            ),
            Self::CurrentnessUnavailable => write!(
                formatter,
                "verification result currentness is unavailable and cannot be validated as current"
            ),
            Self::CurrentnessHeadMismatch { before, after } => write!(
                formatter,
                "current verification result changed HEAD during execution: before {before}, after {after}"
            ),
        }
    }
}

impl std::error::Error for VerificationExecutionResultValidationError {}

impl VerificationExecutionResultV1 {
    pub const SCHEMA_VERSION: &'static str = VERIFICATION_EXECUTION_RESULT_SCHEMA_VERSION;

    /// Validate the result against the exact execution context observed by a
    /// producer. This is the only domain entry point for accepting a result.
    pub fn validate_against(
        &self,
        command_spec: &CommandSpec,
        expected_root_identity: &str,
        expected_head_before: &str,
        expected_head_after: &str,
    ) -> Result<(), VerificationExecutionResultValidationError> {
        if self.schema_version != Self::SCHEMA_VERSION {
            return Err(
                VerificationExecutionResultValidationError::InvalidSchemaVersion(
                    self.schema_version.clone(),
                ),
            );
        }
        validate_non_empty("root_identity", &self.root_identity)?;
        validate_non_empty("command_spec_sha256", &self.command_spec_sha256)?;
        validate_non_empty("stdout_sha256", &self.stdout_sha256)?;
        validate_non_empty("stderr_sha256", &self.stderr_sha256)?;
        validate_head("head_before", &self.head_before)?;
        validate_head("head_after", &self.head_after)?;
        validate_sha256("command_spec_sha256", &self.command_spec_sha256)?;
        validate_sha256("stdout_sha256", &self.stdout_sha256)?;
        validate_sha256("stderr_sha256", &self.stderr_sha256)?;
        validate_non_empty("expected_root_identity", expected_root_identity)?;
        validate_head("expected_head_before", expected_head_before)?;
        validate_head("expected_head_after", expected_head_after)?;

        if self.root_identity != expected_root_identity {
            return Err(
                VerificationExecutionResultValidationError::RootIdentityMismatch {
                    expected: expected_root_identity.to_string(),
                    actual: self.root_identity.clone(),
                },
            );
        }
        if self.head_before != expected_head_before {
            return Err(VerificationExecutionResultValidationError::HeadMismatch {
                field: "head_before",
                expected: expected_head_before.to_string(),
                actual: self.head_before.clone(),
            });
        }
        if self.head_after != expected_head_after {
            return Err(VerificationExecutionResultValidationError::HeadMismatch {
                field: "head_after",
                expected: expected_head_after.to_string(),
                actual: self.head_after.clone(),
            });
        }

        command_spec.validate().map_err(|error| {
            VerificationExecutionResultValidationError::CommandSpecInvalid(error.to_string())
        })?;
        if command_spec.role != CommandRole::Verify
            || command_spec.authority_boundary != CommandAuthorityBoundary::VerificationRouteOnly
        {
            return Err(
                VerificationExecutionResultValidationError::NonVerificationCommandRole {
                    role: command_spec.role,
                    authority_boundary: command_spec.authority_boundary,
                },
            );
        }
        let expected_digest = command_spec_sha256(command_spec)?;
        if self.command_spec_sha256 != expected_digest {
            return Err(
                VerificationExecutionResultValidationError::CommandSpecDigestMismatch {
                    expected: expected_digest,
                    actual: self.command_spec_sha256.clone(),
                },
            );
        }

        match self.process_disposition {
            VerificationProcessDispositionV1::Completed if self.exit_status.is_none() => {
                Err(VerificationExecutionResultValidationError::MissingExitStatus)
            }
            VerificationProcessDispositionV1::Completed => Ok(()),
            VerificationProcessDispositionV1::FailedToStart
            | VerificationProcessDispositionV1::Cancelled
            | VerificationProcessDispositionV1::TimedOut
            | VerificationProcessDispositionV1::OutputLimitExceeded
                if self.exit_status.is_some() =>
            {
                Err(VerificationExecutionResultValidationError::UnexpectedExitStatus)
            }
            VerificationProcessDispositionV1::FailedToStart
            | VerificationProcessDispositionV1::Cancelled
            | VerificationProcessDispositionV1::TimedOut
            | VerificationProcessDispositionV1::OutputLimitExceeded => Ok(()),
        }?;

        if self.currentness == VerificationCurrentnessV1::Unavailable {
            return Err(VerificationExecutionResultValidationError::CurrentnessUnavailable);
        }
        if matches!(
            self.currentness,
            VerificationCurrentnessV1::Current | VerificationCurrentnessV1::DirtyWorktree
        ) && self.head_before != self.head_after
        {
            return Err(
                VerificationExecutionResultValidationError::CurrentnessHeadMismatch {
                    before: self.head_before.clone(),
                    after: self.head_after.clone(),
                },
            );
        }
        Ok(())
    }
}

/// Hash the canonical serialized command specification used by the result
/// binding. The human display string is excluded: it may name the concrete
/// checkout root, and consumers never reconstruct argv from it (#3999).
pub fn command_spec_sha256(
    command_spec: &CommandSpec,
) -> Result<String, VerificationExecutionResultValidationError> {
    command_spec
        .command_spec_sha256()
        .map_err(VerificationExecutionResultValidationError::CommandSpecInvalid)
}

fn validate_non_empty(
    field: &'static str,
    value: &str,
) -> Result<(), VerificationExecutionResultValidationError> {
    if value.trim().is_empty() {
        Err(VerificationExecutionResultValidationError::EmptyField(
            field,
        ))
    } else {
        Ok(())
    }
}

fn validate_head(
    field: &'static str,
    value: &str,
) -> Result<(), VerificationExecutionResultValidationError> {
    if value.len() == 40
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        Ok(())
    } else {
        Err(VerificationExecutionResultValidationError::InvalidHead {
            field,
            value: value.to_string(),
        })
    }
}

fn validate_sha256(
    field: &'static str,
    value: &str,
) -> Result<(), VerificationExecutionResultValidationError> {
    let digest = value.strip_prefix(SHA256_PREFIX).unwrap_or_default();
    if digest.len() == SHA256_HEX_LENGTH
        && digest
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        Ok(())
    } else {
        Err(VerificationExecutionResultValidationError::InvalidSha256 {
            field,
            value: value.to_string(),
        })
    }
}

#[cfg(test)]
mod tests;
