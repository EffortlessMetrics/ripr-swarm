#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::*;
use crate::output::badge::{BadgeBasis, BadgeScope};

const NOW_MS: u64 = 1_700_000_000 * 1_000;

/// A full, current, repo-scoped canonical-basis input with `count`
/// actionable gaps. Each reject-list / state test mutates one field away
/// from this clean baseline.
fn full_canonical(count: usize) -> PublicBadgeInput {
    PublicBadgeInput {
        basis: BadgeBasis::CanonicalActionableGap.as_str(),
        scope: BadgeScope::Repo.as_str(),
        run_status: "full".to_string(),
        actionable_count: count,
        generated_at_unix_ms: Some(NOW_MS),
        now_unix_ms: NOW_MS,
        max_age_secs: DEFAULT_BADGE_MAX_AGE_SECS,
        source_report: Some("target/ripr/reports/repo-ripr-badge.json".to_string()),
        limited_reason: None,
    }
}

// --- State mapping rows (RIPR-SPEC-0066 "State mapping rules") ---

#[test]
fn state_tokens_are_stable() {
    // The sidecar `state` token is a public contract; pin every arm.
    assert_eq!(PublicBadgeState::ZeroActionable.as_str(), "zero_actionable");
    assert_eq!(PublicBadgeState::Actionable(3).as_str(), "actionable");
    assert_eq!(PublicBadgeState::Limited.as_str(), "limited");
    assert_eq!(PublicBadgeState::Stale.as_str(), "stale");
    assert_eq!(PublicBadgeState::Unknown.as_str(), "unknown");
}

#[test]
fn state_messages_are_the_closed_vocabulary() {
    assert_eq!(
        PublicBadgeState::ZeroActionable.shields_message(),
        "0 actionable"
    );
    assert_eq!(
        PublicBadgeState::Actionable(7).shields_message(),
        "7 actionable"
    );
    assert_eq!(PublicBadgeState::Limited.shields_message(), "limited");
    assert_eq!(PublicBadgeState::Stale.shields_message(), "stale");
    assert_eq!(PublicBadgeState::Unknown.shields_message(), "unknown");
}

#[test]
fn full_current_zero_gaps_is_zero_actionable() {
    let projection = project_public_badge(&full_canonical(0));
    assert_eq!(projection.state, PublicBadgeState::ZeroActionable);
    assert_eq!(projection.shields_message, "0 actionable");
    assert_eq!(projection.status, BadgeStatus::Pass);
    assert_eq!(projection.color, "brightgreen");
    assert_eq!(projection.actionable_count, Some(0));
    assert_eq!(projection.limited_reason, None);
    assert!(projection.generated_at.is_some());
    assert_eq!(projection.stale_age_secs, Some(0));
}

#[test]
fn full_current_n_gaps_is_n_actionable() {
    let projection = project_public_badge(&full_canonical(191));
    assert_eq!(projection.state, PublicBadgeState::Actionable(191));
    assert_eq!(projection.shields_message, "191 actionable");
    assert_eq!(projection.status, BadgeStatus::Warn);
    assert_eq!(projection.actionable_count, Some(191));
}

#[test]
fn gap_decision_ledger_basis_is_a_valid_count_basis() {
    let mut input = full_canonical(3);
    input.basis = BadgeBasis::GapDecisionLedger.as_str();
    let projection = project_public_badge(&input);
    assert_eq!(projection.state, PublicBadgeState::Actionable(3));
}

#[test]
fn limited_run_status_is_limited_with_named_reason() {
    let mut input = full_canonical(5);
    input.run_status = "limited_timeout".to_string();
    input.limited_reason = Some("lane1_repo_exposure_timeout".to_string());
    let projection = project_public_badge(&input);
    assert_eq!(projection.state, PublicBadgeState::Limited);
    assert_eq!(projection.shields_message, "limited");
    // Reject-list: never a count alongside a limited state.
    assert_eq!(projection.actionable_count, None);
    assert_eq!(
        projection.limited_reason.as_deref(),
        Some("lane1_repo_exposure_timeout")
    );
}

#[test]
fn over_age_artifact_is_stale() {
    let mut input = full_canonical(7);
    input.generated_at_unix_ms = Some(NOW_MS - (DEFAULT_BADGE_MAX_AGE_SECS * 1_000) - 1_000);
    let projection = project_public_badge(&input);
    assert_eq!(projection.state, PublicBadgeState::Stale);
    assert_eq!(projection.shields_message, "stale");
    // Reject-list: the previous count is not re-claimed.
    assert_eq!(projection.actionable_count, None);
}

// --- Reject list (RIPR-SPEC-0066 "Verifier reject-list") ---

#[test]
fn raw_finding_basis_is_unknown_never_a_count() {
    let mut input = full_canonical(42);
    input.basis = BadgeBasis::FindingExposure.as_str();
    let projection = project_public_badge(&input);
    assert_eq!(projection.state, PublicBadgeState::Unknown);
    assert_eq!(projection.shields_message, "unknown");
    assert_eq!(projection.actionable_count, None);
}

#[test]
fn diff_scope_is_unknown_on_public_badge() {
    let mut input = full_canonical(0);
    input.scope = BadgeScope::Diff.as_str();
    let projection = project_public_badge(&input);
    assert_eq!(projection.state, PublicBadgeState::Unknown);
    // The always-zero no-diff artifact must never read as 0 actionable.
    assert_eq!(projection.actionable_count, None);
}

#[test]
fn missing_source_report_is_unknown() {
    let mut input = full_canonical(2);
    input.source_report = None;
    assert_eq!(
        project_public_badge(&input).state,
        PublicBadgeState::Unknown
    );
}

#[test]
fn missing_generated_at_is_unknown() {
    let mut input = full_canonical(2);
    input.generated_at_unix_ms = None;
    let projection = project_public_badge(&input);
    assert_eq!(projection.state, PublicBadgeState::Unknown);
    assert_eq!(projection.generated_at, None);
    assert_eq!(projection.stale_age_secs, None);
}

#[test]
fn unrecognized_run_status_fails_closed_to_unknown() {
    let mut input = full_canonical(2);
    input.run_status = "sampled".to_string();
    assert_eq!(
        project_public_badge(&input).state,
        PublicBadgeState::Unknown
    );
}

// --- Precedence: unknown > stale > limited > count ---

#[test]
fn stale_takes_precedence_over_limited() {
    let mut input = full_canonical(9);
    input.run_status = "limited_timeout".to_string();
    input.generated_at_unix_ms = Some(NOW_MS - (DEFAULT_BADGE_MAX_AGE_SECS * 1_000) - 1_000);
    assert_eq!(project_public_badge(&input).state, PublicBadgeState::Stale);
}

#[test]
fn unknown_takes_precedence_over_stale_and_limited() {
    let mut input = full_canonical(9);
    input.basis = BadgeBasis::FindingExposure.as_str();
    input.run_status = "limited_timeout".to_string();
    input.generated_at_unix_ms = Some(NOW_MS - (DEFAULT_BADGE_MAX_AGE_SECS * 1_000) - 1_000);
    assert_eq!(
        project_public_badge(&input).state,
        PublicBadgeState::Unknown
    );
}

// --- Max-age boundary ---

#[test]
fn age_exactly_at_max_is_not_stale() {
    let mut input = full_canonical(1);
    input.generated_at_unix_ms = Some(NOW_MS - (DEFAULT_BADGE_MAX_AGE_SECS * 1_000));
    let projection = project_public_badge(&input);
    assert_eq!(projection.state, PublicBadgeState::Actionable(1));
    assert_eq!(projection.stale_age_secs, Some(DEFAULT_BADGE_MAX_AGE_SECS));
}

#[test]
fn age_one_second_over_max_is_stale() {
    let mut input = full_canonical(1);
    input.generated_at_unix_ms = Some(NOW_MS - (DEFAULT_BADGE_MAX_AGE_SECS * 1_000) - 1_000);
    assert_eq!(project_public_badge(&input).state, PublicBadgeState::Stale);
}

#[test]
fn rfc3339_formats_unix_ms_as_utc() {
    // 1_700_000_000 seconds since the epoch is 2023-11-14T22:13:20Z.
    assert_eq!(
        format_rfc3339_from_unix_ms(1_700_000_000 * 1_000),
        "2023-11-14T22:13:20Z"
    );
    assert_eq!(format_rfc3339_from_unix_ms(0), "1970-01-01T00:00:00Z");
}

// --- attach_public_projection wiring ---

#[test]
fn attach_projects_repo_canonical_summary() {
    use crate::analysis::ClassifiedSeam;
    let classified: Vec<ClassifiedSeam> = Vec::new();
    let mut summary = crate::output::badge::ripr_canonical_actionable_gap_badge_summary(
        &classified,
        crate::output::badge::BadgePolicy::default(),
    );
    attach_public_projection(&mut summary, "target/ripr/reports/repo-ripr-badge.json");
    assert_eq!(summary.message, "0 actionable");
    assert_eq!(
        summary.projection.as_ref().map(|p| p.run_status.as_str()),
        Some("full")
    );
    assert_eq!(
        summary.projection.as_ref().map(|p| p.state),
        Some(PublicBadgeState::ZeroActionable)
    );
}

#[test]
fn attach_is_no_op_for_diff_badges() {
    use crate::analysis::ClassifiedSeam;
    // A diff-scoped badge must be left unprojected so its native JSON and
    // Shields message stay byte-identical.
    let classified: Vec<ClassifiedSeam> = Vec::new();
    let mut summary = crate::output::badge::ripr_canonical_actionable_gap_badge_summary(
        &classified,
        crate::output::badge::BadgePolicy::default(),
    );
    summary.scope = BadgeScope::Diff;
    let before = summary.message.clone();
    attach_public_projection(&mut summary, "source");
    assert!(summary.projection.is_none());
    assert_eq!(summary.message, before);
}
