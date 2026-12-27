//! Shared rules for when a capped analysis omits findings from PR-facing text.
//!
//! `analysis_scope.cap_omitted_seams_may_include_changed_lines` records whether
//! any seam left out by the item limit can sit on a changed line (#17806). PR
//! surfaces that mention cap omissions use the same predicate so they cannot drift.

use serde_json::Value;

/// A cap that dropped seams hides something from a pull-request reader only
/// when a dropped seam can sit on a changed line (#17806). The producer says
/// so explicitly; a document without that statement keeps the conservative
/// reading that any cap omission may.
pub(crate) fn cap_may_hide_changed_lines(scope: &Value) -> bool {
    scope
        .get("cap_omitted_seams")
        .is_some_and(|v| v.as_u64() != Some(0))
        && scope.get("cap_omitted_seams_may_include_changed_lines") != Some(&Value::Bool(false))
}

#[cfg(test)]
#[path = "cap_omitted_scope_tests.rs"]
mod tests;
