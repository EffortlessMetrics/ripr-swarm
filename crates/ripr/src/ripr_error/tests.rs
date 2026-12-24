#![cfg(not(ripr_lib_test_skip = "ripr_error"))]
use super::{RiprError, RiprErrorCategory};
use crate::core_error::CoreError;
use std::error::Error;

#[test]
fn categories_and_codes_do_not_depend_on_message_text() {
    let error = RiprError::from_core(CoreError::base_unresolvable(
        "the base `main` does not resolve to a commit",
    ));
    assert_eq!(error.category(), RiprErrorCategory::RepositoryOrGit);
    assert_eq!(error.code(), "base_unresolvable");
    let rewritten =
        RiprError::from_core(CoreError::base_unresolvable("completely different prose"));
    assert_eq!(error.category(), rewritten.category());
    assert_eq!(error.code(), rewritten.code());
}

#[test]
fn human_output_matches_core_display_for_check_failures() {
    let detail = "ripr.toml: invalid ripr.toml: key=value\nsecret=1";
    let core = CoreError::config_invalid(detail);
    let public = RiprError::from_core(core.clone());
    assert_eq!(public.to_string(), core.to_string());
}

#[test]
fn cancellation_is_not_an_internal_invariant() {
    let cancelled = RiprError::from_core(CoreError::from(
        crate::analysis::cancellation::AnalysisCancellation {
            kind: crate::analysis::cancellation::AnalysisAbortKind::Superseded,
        },
    ));
    assert!(cancelled.is_analysis_cancelled());
    assert_ne!(cancelled.category(), RiprErrorCategory::InternalInvariant);
    assert_eq!(cancelled.code(), "analysis_cancelled");
}

#[test]
fn limitation_is_not_an_internal_invariant() {
    let limited = RiprError::from_core(CoreError::seam_not_actionable(
        "seam s is not actionable under current policy",
    ));
    assert!(limited.is_supported_limitation());
    assert_eq!(limited.category(), RiprErrorCategory::UnsupportedOrLimited);
}

#[test]
fn wrapped_errors_preserve_source_and_category() {
    let wrapped = RiprError::from_core(
        CoreError::base_unresolvable("missing base").with_context("check failed"),
    );
    assert_eq!(wrapped.category(), RiprErrorCategory::RepositoryOrGit);
    assert_eq!(wrapped.code(), "base_unresolvable");
    assert!(wrapped.source().is_some());
}

#[test]
fn unmigrated_message_uses_honest_analysis_fallback_not_internal_invariant() {
    let error = RiprError::from_core(CoreError::message("diff file missing.patch does not exist"));
    assert_eq!(error.category(), RiprErrorCategory::Analysis);
    assert_eq!(error.code(), crate::core_error::ANALYSIS_FAILED_IDENTITY);
    assert_ne!(error.category(), RiprErrorCategory::InternalInvariant);
}

#[test]
fn debug_redacts_config_excerpt() {
    let secret = "ripr.toml: invalid ripr.toml: expected table\npassword=\"secret\"";
    let error = RiprError::from_core(CoreError::config_invalid(secret));
    let debug = format!("{error:?}");
    assert!(!debug.contains("password"));
    assert!(!debug.contains("secret"));
    assert!(debug.contains("redacted"));
}

#[test]
fn unknown_category_arm_is_required_for_forward_compat() {
    fn category_name(category: RiprErrorCategory) -> &'static str {
        match category {
            RiprErrorCategory::Configuration => "configuration",
            RiprErrorCategory::RepositoryOrGit
            | RiprErrorCategory::DiffOrInput
            | RiprErrorCategory::Analysis
            | RiprErrorCategory::OutputOrSchema
            | RiprErrorCategory::PolicyOrGate
            | RiprErrorCategory::ReceiptOrArtifact
            | RiprErrorCategory::UnsupportedOrLimited
            | RiprErrorCategory::CancelledOrTimedOut
            | RiprErrorCategory::InternalInvariant => "known",
            #[expect(
                unreachable_patterns,
                reason = "policy:1986-forward-compat: non_exhaustive category arm for downstream-style tests"
            )]
            _ => "future",
        }
    }
    assert_eq!(
        category_name(RiprErrorCategory::Configuration),
        "configuration"
    );
}

#[test]
fn public_check_classifies_an_oversized_patch_as_a_supported_limitation() -> Result<(), String> {
    let temp = tempfile::tempdir().map_err(|err| err.to_string())?;
    let patch = temp.path().join("change.diff");
    std::fs::write(&patch, "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-old\n+new\n").map_err(|err| err.to_string())?;
    let input = crate::app::CheckInput {
        root: temp.path().to_path_buf(),
        diff_file: Some(patch),
        ..Default::default()
    };
    let config = crate::config::RiprConfig::default();
    crate::analysis::language::with_forced_diff_limit_env(
        &[(crate::diff_scope_guard::DIFF_CHANGED_LINE_LIMIT_ENV, "1")],
        || {
            let Err(error) = crate::try_check_workspace_with_config(input.clone(), &config) else {
                return Err("oversized patch was accepted".into());
            };
            let Err(message) = crate::check_workspace_with_config(input, &config) else {
                return Err("string check accepted an oversized patch".into());
            };
            if error.code() != "diff_scope_oversized"
                || error.category() != crate::RiprErrorCategory::UnsupportedOrLimited
                || !error.is_supported_limitation()
                || !error.is_user_or_operational()
                || error.to_string() != message
            {
                return Err(format!(
                    "incorrect public check failure: {error:?}, {message}"
                ));
            }
            Ok(())
        },
    )
}
