//! Input-level validation for the immutable Git candidate subject
//! (#3237 / #3276 R1).
//!
//! The subject value types in `domain::git_candidate` carry their own
//! structural validity. This module owns the remaining judgments at the
//! `CheckInput` boundary: the subject is mutually exclusive with the
//! external-diff and top-level-base inputs, its repository root must name
//! an existing directory, and — until the Git object producer lands
//! (#3277) — a subject input binds and defers execution to the object producer instead of ever reaching
//! worktree diff analysis.

use crate::app::CheckInput;
use crate::domain::GitCandidateSubjectError;

/// Validate a `CheckInput`'s candidate-subject dimension.
///
/// Returns `Ok(())` when no subject is set (every existing caller). When a
/// subject is set, returns the first named failure: an input conflict, an
/// invalid repository root, or — for a fully valid subject —
/// [`GitCandidateSubjectError::ExecutionUnsupported`], because this build
/// binds and validates subjects but cannot execute them. A subject input
/// must never be translated into ordinary worktree analysis or an empty
/// diff.
pub(crate) fn validate_input_subject(input: &CheckInput) -> Result<(), GitCandidateSubjectError> {
    let Some(subject) = input.git_candidate.as_ref() else {
        return Ok(());
    };
    if let Some(diff_file) = input.diff_file.as_ref() {
        return Err(GitCandidateSubjectError::DiffFileConflict {
            diff_file: diff_file.to_string_lossy().to_string(),
        });
    }
    if let Some(base) = input.base.as_ref() {
        return Err(GitCandidateSubjectError::BaseConflict { base: base.clone() });
    }
    if subject.repository_root.as_os_str().is_empty() || !subject.repository_root.is_dir() {
        return Err(GitCandidateSubjectError::RepositoryRootInvalid {
            root: subject.repository_root.to_string_lossy().to_string(),
        });
    }
    // #3277: binding is complete and the object producer now executes
    // the subject in the diff pipeline; no rejection here.
    Ok(())
}

#[cfg(test)]
mod tests;
