//! Prepared-workspace handoff resolution for `review-comments` (#4692).
//!
//! Today only validates the future `analysis_index_handoff` envelope on
//! `--check-output` and returns `None` so guidance keeps the documented
//! compatibility recompute route. Loading a prepared workspace from disk or
//! arena bytes is a follow-up slice.

use crate::analysis::PreparedDiffScopedClassifiedWorkspace;
use crate::config::RiprConfig;
use std::path::Path;

pub(crate) enum ReviewGuidancePreparedWorkspace<'a> {
    Recompute {
        /// Human-readable reason the compatibility route was taken.
        reason: &'static str,
    },
    Reuse {
        prepared: &'a PreparedDiffScopedClassifiedWorkspace,
    },
}

/// Resolve whether guidance may reuse a prepared workspace for this dispatch.
pub(crate) fn resolve_review_guidance_prepared_workspace<'a>(
    check_output: Option<&Path>,
    _root: &Path,
    _base: &str,
    _head: &str,
    _config: &RiprConfig,
    in_memory: Option<&'a PreparedDiffScopedClassifiedWorkspace>,
) -> Result<ReviewGuidancePreparedWorkspace<'a>, String> {
    if let Some(prepared) = in_memory {
        return Ok(ReviewGuidancePreparedWorkspace::Reuse { prepared });
    }
    let Some(path) = check_output else {
        return Ok(ReviewGuidancePreparedWorkspace::Recompute {
            reason: "no_check_output_handoff_requested",
        });
    };
    let text = crate::bounded_input::read_regular_artifact_text(path).map_err(|err| {
        format!(
            "review-comments --check-output {} {}",
            crate::output::pr_inline_comment_publish_plan::display_path(path),
            crate::bounded_input::unreadable_input_phrase(
                &err,
                "pass the file written by `ripr check --json`"
            )
        )
    })?;
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|err| {
        format!(
            "review-comments --check-output {} is not valid JSON ({err}); pass the file written by `ripr check --json`",
            crate::output::pr_inline_comment_publish_plan::display_path(path)
        )
    })?;
    if value.get("analysis_index_handoff").is_some() {
        return Err(format!(
            "review-comments --check-output {} carries analysis_index_handoff but this ripr build cannot load it yet; regenerate check output without the field or upgrade ripr",
            crate::output::pr_inline_comment_publish_plan::display_path(path)
        ));
    }
    Ok(ReviewGuidancePreparedWorkspace::Recompute {
        reason: "missing_analysis_index_handoff",
    })
}

pub(crate) fn took_index_recompute_compatibility_route(
    decision: &ReviewGuidancePreparedWorkspace<'_>,
    check_output: Option<&Path>,
) -> bool {
    matches!(
        (decision, check_output),
        (ReviewGuidancePreparedWorkspace::Recompute { .. }, Some(_))
    )
}

/// Whether the completed receipt should disclose index recompute (#4692).
///
/// The compatibility route can still take the no-impact fast path without
/// building an index; [`ScopedClassifiedSeamInventory::consumed_sources`] stays
/// empty in that case.
pub(crate) fn should_record_index_recompute_compatibility(
    took_compat_route: bool,
    inventory: &crate::analysis::ScopedClassifiedSeamInventory,
) -> bool {
    took_compat_route && !inventory.consumed_sources.is_empty()
}

#[cfg(test)]
mod tests;
