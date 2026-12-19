#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;

const EXPOSURE_CLASSES: [ExposureClass; 7] = [
    ExposureClass::Exposed,
    ExposureClass::WeaklyExposed,
    ExposureClass::ReachableUnrevealed,
    ExposureClass::NoStaticPath,
    ExposureClass::InfectionUnknown,
    ExposureClass::PropagationUnknown,
    ExposureClass::StaticUnknown,
];

// Every `GapRecord.kind` this crate produces plus the external-producer
// `MissingArtifact` contract; see crates/ripr/src/output/gap_decision_ledger.rs.
const KNOWN_GAP_KINDS: [&str; 12] = [
    "NoActionAlreadyObserved",
    "NoActionInternal",
    "NoActionNoRelatedTest",
    "NoActionHeuristicOnly",
    "StaticLimitation",
    "MissingOutputContract",
    "MissingBoundaryAssertion",
    "MissingErrorDiscriminator",
    "MissingValueAssertion",
    "MissingSideEffectObserver",
    "Unknown",
    "MissingArtifact",
];

fn require(code: &str) -> Result<&'static CatalogEntry, String> {
    resolve(code).ok_or_else(|| format!("expected catalogued code {code}"))
}

#[test]
fn every_entry_has_a_nonempty_code() {
    for entry in catalog() {
        assert!(!entry.code.is_empty(), "catalog entry has an empty code");
    }
}

#[test]
fn codes_and_aliases_are_globally_unique() {
    let mut seen = std::collections::BTreeSet::new();
    for entry in catalog() {
        assert!(seen.insert(entry.code), "duplicate code {}", entry.code);
        for alias in entry.aliases {
            assert!(
                seen.insert(alias),
                "alias {alias} collides with a code or alias"
            );
        }
    }
}

#[test]
fn every_code_resolves_to_exactly_one_entry() {
    for entry in catalog() {
        let mut matches = catalog()
            .iter()
            .filter(|candidate| candidate.code == entry.code);
        assert!(matches.next().is_some(), "{} does not resolve", entry.code);
        assert!(
            matches.next().is_none(),
            "{} resolves to more than one entry",
            entry.code
        );
    }
}

#[test]
fn every_emitted_finding_code_is_catalogued() {
    for class in EXPOSURE_CLASSES {
        let code = finding_code(&class);
        assert!(
            resolve(&code).is_some(),
            "finding code {code} is not in the catalog"
        );
        assert_eq!(
            code,
            class.as_str(),
            "finding constructor must stay verbatim"
        );
    }
}

#[test]
fn every_emitted_seam_code_is_catalogued() {
    for class in SeamGripClass::ALL {
        let code = seam_code(class);
        assert!(
            resolve(&code).is_some(),
            "seam code {code} is not in the catalog"
        );
        assert_eq!(
            code,
            format!("ripr-seam-{}", class.as_str().replace('_', "-")),
            "seam constructor must stay kebab-case"
        );
    }
}

#[test]
fn every_emitted_gap_code_is_catalogued() {
    for kind in KNOWN_GAP_KINDS {
        let code = gap_code(kind);
        assert!(
            code.is_some(),
            "gap kind {kind} did not produce a catalogued code"
        );
    }
}

#[test]
fn gap_code_fails_closed_for_unknown_kind() {
    assert!(gap_code("TotallyUnregisteredKind").is_none());
    assert!(gap_code("").is_none());
}

#[test]
fn unknown_code_does_not_resolve() {
    assert!(resolve("ripr-bogus-code").is_none());
    assert!(resolve("").is_none());
    assert!(resolve("ripr-gap-NotAGapKind").is_none());
    assert!(
        metadata_for("ripr-bogus-code").is_none(),
        "unknown codes must not receive guessed catalog metadata"
    );
}

#[test]
fn vocabulary_check_rejects_empty_duplicate_and_non_snake_labels() {
    assert!(labels_are_distinct_snake_case(&["a_b", "c"]));
    assert!(!labels_are_distinct_snake_case(&["a", ""]));
    assert!(!labels_are_distinct_snake_case(&["a", "b", "a"]));
    assert!(!labels_are_distinct_snake_case(&["Upper"]));
    assert!(!labels_are_distinct_snake_case(&["has-dash"]));
    assert!(!labels_are_distinct_snake_case(&["_lead"]));
    assert!(!labels_are_distinct_snake_case(&["trail_"]));
    assert!(!labels_are_distinct_snake_case(&["dou__ble"]));
    assert!(closed_vocabulary_is_well_formed());
}

#[test]
fn closed_vocabulary_labels_cover_every_variant() {
    fn check<T: Copy>(all: &[T], labels: &[&str], as_str: fn(T) -> &'static str) {
        let rendered: Vec<&str> = all.iter().map(|variant| as_str(*variant)).collect();
        assert_eq!(rendered, labels);
    }
    check(
        CatalogRecoveryKind::ALL,
        CatalogRecoveryKind::LABELS,
        CatalogRecoveryKind::as_str,
    );
    check(
        CatalogUnavailableReason::ALL,
        CatalogUnavailableReason::LABELS,
        CatalogUnavailableReason::as_str,
    );
    check(
        CatalogProfileVisibility::ALL,
        CatalogProfileVisibility::LABELS,
        CatalogProfileVisibility::as_str,
    );
    check(
        CatalogSeveritySource::ALL,
        CatalogSeveritySource::LABELS,
        CatalogSeveritySource::as_str,
    );
    check(
        CatalogDefaultSeverity::ALL,
        CatalogDefaultSeverity::LABELS,
        CatalogDefaultSeverity::as_str,
    );
    check(
        CatalogPrecondition::ALL,
        CatalogPrecondition::LABELS,
        CatalogPrecondition::as_str,
    );
    check(
        CatalogNonClaim::ALL,
        CatalogNonClaim::LABELS,
        CatalogNonClaim::as_str,
    );
}

#[test]
fn recovery_check_rejects_incoherent_entries() {
    let meta = |kinds: &'static [CatalogRecoveryKind], reason: Option<CatalogUnavailableReason>| {
        CatalogMeta {
            actionability: FixInstructionState::InspectOnly,
            recovery_kinds: kinds,
            unavailable_reason: reason,
            default_visibility: CatalogProfileVisibility::Always,
            severity_source: CatalogSeveritySource::AdvisoryPolicy,
            default_severity: CatalogDefaultSeverity::Hint,
            preconditions: &[],
            non_claims: &[],
        }
    };
    let ok = entry("x", meta(&[CatalogRecoveryKind::Retry], None));
    assert!(recovery_is_coherent(&ok));
    let none_typed = entry(
        "x",
        meta(&[], Some(CatalogUnavailableReason::NoBoundedAction)),
    );
    assert!(recovery_is_coherent(&none_typed));
    let none_untyped = entry("x", meta(&[], None));
    assert!(!recovery_is_coherent(&none_untyped));
    let both = entry(
        "x",
        meta(
            &[CatalogRecoveryKind::Retry],
            Some(CatalogUnavailableReason::NoBoundedAction),
        ),
    );
    assert!(!recovery_is_coherent(&both));
    let duplicate = entry(
        "x",
        meta(
            &[CatalogRecoveryKind::Retry, CatalogRecoveryKind::Retry],
            None,
        ),
    );
    assert!(!recovery_is_coherent(&duplicate));
    for catalogued in catalog() {
        assert!(recovery_is_coherent(catalogued), "{}", catalogued.code);
    }
}

#[test]
fn aliases_remain_empty_unless_current_output_requires_them() {
    for entry in catalog() {
        assert!(
            entry.aliases.is_empty(),
            "{} unexpectedly grew an alias",
            entry.code
        );
    }
}

#[test]
fn every_entry_has_closed_recovery_and_actionability() {
    for entry in catalog() {
        assert_ne!(
            entry.actionability,
            FixInstructionState::Stale,
            "{} must not default to stale; staleness is instance-only",
            entry.code
        );
        if entry.recovery_kinds.is_empty() {
            assert!(
                entry.unavailable_reason.is_some(),
                "{} has no recovery kinds but no typed unavailable reason",
                entry.code
            );
        } else {
            assert!(
                entry.unavailable_reason.is_none(),
                "{} lists recovery kinds and must not also claim unavailable",
                entry.code
            );
        }
        assert!(
            !entry.non_claims.is_empty(),
            "{} must carry honesty non-claims",
            entry.code
        );
    }
}

#[test]
fn named_fixture_families_earn_catalog_metadata() -> Result<(), String> {
    let actionable = [
        "weakly_exposed",
        "reachable_unrevealed",
        "no_static_path",
        "ripr-gap-MissingBoundaryAssertion",
        "ripr-gap-MissingValueAssertion",
        "ripr-gap-MissingErrorDiscriminator",
        "ripr-gap-MissingOutputContract",
        "ripr-gap-MissingSideEffectObserver",
    ];
    for code in actionable {
        let entry = require(code)?;
        if entry.actionability != FixInstructionState::FixSiteReady {
            return Err(format!("{code} should be the actionable family"));
        }
        if entry.default_visibility != CatalogProfileVisibility::ActionableAndFull {
            return Err(format!(
                "{code} should be visible in the actionable profile"
            ));
        }
        if allow_recovery(entry, CatalogRecoveryKind::OpenFixSite).is_none() {
            return Err(format!("{code} must allow open_fix_site"));
        }
    }

    let inspect_only = [
        "exposed",
        "ripr-seam-strongly-gripped",
        "ripr-gap-NoActionAlreadyObserved",
    ];
    for code in inspect_only {
        let entry = require(code)?;
        if entry.actionability != FixInstructionState::InspectOnly {
            return Err(format!("{code} should be inspect-only"));
        }
        if allow_recovery(entry, CatalogRecoveryKind::InspectEvidence).is_none() {
            return Err(format!("{code} must allow inspect_evidence"));
        }
        if allow_recovery(entry, CatalogRecoveryKind::OpenFixSite).is_some() {
            return Err(format!("{code} must not advertise an open/repair recovery"));
        }
    }

    let static_limited = [
        "static_unknown",
        "infection_unknown",
        "propagation_unknown",
        "ripr-gap-StaticLimitation",
        "ripr-seam-opaque",
    ];
    for code in static_limited {
        let entry = require(code)?;
        if entry.actionability != FixInstructionState::StaticLimitation {
            return Err(format!("{code} should be static-limited"));
        }
        if !entry.recovery_kinds.is_empty()
            || entry.unavailable_reason != Some(CatalogUnavailableReason::NoBoundedAction)
        {
            return Err(format!("{code} must stay typed no_bounded_action"));
        }
    }

    let pending = require(DIAGNOSTIC_ANALYSIS_PENDING_CODE)?;
    if pending.actionability != FixInstructionState::InspectOnly {
        return Err("pending should be inspect-only".to_string());
    }
    if !pending.preconditions.is_empty() {
        return Err("no-snapshot has no completed-result precondition".to_string());
    }
    if allow_recovery(pending, CatalogRecoveryKind::RefreshAnalysis).is_none()
        || allow_recovery(pending, CatalogRecoveryKind::SelectWorkspaceRoot).is_none()
        || allow_recovery(pending, CatalogRecoveryKind::RepairConfiguration).is_none()
    {
        return Err(
            "pending must allow refresh, wrong-root, and configuration recovery".to_string(),
        );
    }

    // #17006: the failed-analysis marker is catalogued with the pending
    // marker's metadata under its own code.
    let failed = require(DIAGNOSTIC_ANALYSIS_FAILED_CODE)?;
    if failed.code == pending.code
        || failed.actionability != pending.actionability
        || failed.recovery_kinds != pending.recovery_kinds
        || failed.default_severity != pending.default_severity
    {
        return Err("failed must share pending's metadata under its own code".to_string());
    }

    let unsupported = require(DIAGNOSTIC_LANGUAGE_NOT_ANALYZED_CODE)?;
    if unsupported.actionability != FixInstructionState::InspectOnly
        || !unsupported.recovery_kinds.is_empty()
        || unsupported.unavailable_reason != Some(CatalogUnavailableReason::NoBoundedAction)
    {
        return Err("unsupported must stay typed no_bounded_action".to_string());
    }

    // #17338: the empty-scope marker has its own code, distinct from the
    // not-analyzed code, and names the base/refresh recovery it serves.
    let empty_scope = require(DIAGNOSTIC_EMPTY_SCOPE_CODE)?;
    if empty_scope.code == unsupported.code
        || empty_scope.actionability != FixInstructionState::InspectOnly
        || empty_scope.default_severity != CatalogDefaultSeverity::Information
        || allow_recovery(empty_scope, CatalogRecoveryKind::RepairConfiguration).is_none()
        || allow_recovery(empty_scope, CatalogRecoveryKind::RefreshAnalysis).is_none()
        || !recovery_is_coherent(empty_scope)
    {
        return Err("empty scope must be its own inspect-only Information code".to_string());
    }

    for code in [DIFF_SCOPE_OVERSIZED_CODE, DIAGNOSTIC_BUDGET_OMITTED_CODE] {
        let entry = require(code)?;
        if entry.actionability != FixInstructionState::InspectOnly
            || allow_recovery(entry, CatalogRecoveryKind::RetrieveOverflow)
                != Some(CatalogRecoveryKind::RetrieveOverflow)
            || !entry
                .preconditions
                .contains(&CatalogPrecondition::CompletedResult)
        {
            return Err(format!("{code} should be the overflowed family"));
        }
    }
    Ok(())
}

#[test]
fn stale_is_instance_join_not_a_catalog_default() -> Result<(), String> {
    let actionable = require("weakly_exposed")?;
    if !actionable
        .preconditions
        .contains(&CatalogPrecondition::CurrentSnapshot)
    {
        return Err("actionable codes require a current snapshot".to_string());
    }
    if join_instruction_state(actionable.actionability, FixInstructionState::Stale)
        != FixInstructionState::Stale
    {
        return Err("stale instance state must win the join".to_string());
    }
    if join_instruction_state(
        FixInstructionState::StaticLimitation,
        FixInstructionState::FixSiteReady,
    ) != FixInstructionState::StaticLimitation
    {
        return Err("join must not strengthen a static-limited catalog default".to_string());
    }
    if join_instruction_state(
        FixInstructionState::InspectOnly,
        FixInstructionState::FixSiteReady,
    ) != FixInstructionState::InspectOnly
    {
        return Err("join must not promote inspect-only to fix_site_ready".to_string());
    }
    Ok(())
}

#[test]
fn missing_recovery_stays_typed_unavailable() -> Result<(), String> {
    let entry = require("ripr-gap-Unknown")?;
    if allow_recovery(entry, CatalogRecoveryKind::RefreshAnalysis).is_some()
        || allow_recovery(entry, CatalogRecoveryKind::OpenFixSite).is_some()
    {
        return Err("unknown gap must not guess a recovery".to_string());
    }
    if entry.unavailable_reason != Some(CatalogUnavailableReason::MissingProducerEvidence)
        || entry
            .unavailable_reason
            .map(CatalogUnavailableReason::as_str)
            != Some("missing_producer_evidence")
    {
        return Err("unknown gap must stay typed missing_producer_evidence".to_string());
    }
    Ok(())
}

#[test]
fn client_capability_cannot_change_catalog_state() -> Result<(), String> {
    let full = metadata_for_client("weakly_exposed", CatalogClientView::FULL)
        .ok_or_else(|| "weakly_exposed is catalogued".to_string())?;
    let minimal = metadata_for_client("weakly_exposed", CatalogClientView::MINIMAL)
        .ok_or_else(|| "weakly_exposed is catalogued".to_string())?;
    if !full.present_optional_fields || minimal.present_optional_fields {
        return Err("capability should only toggle optional presentation".to_string());
    }
    if full.actionability != minimal.actionability
        || full.recovery_kinds != minimal.recovery_kinds
        || full.unavailable_reason != minimal.unavailable_reason
        || full.default_visibility != minimal.default_visibility
        || full.severity_source != minimal.severity_source
        || full.default_severity != minimal.default_severity
        || full.preconditions != minimal.preconditions
        || full.non_claims != minimal.non_claims
        || full.code != "weakly_exposed"
    {
        return Err("capability must not change catalog state".to_string());
    }
    Ok(())
}

#[test]
fn recovery_kind_names_are_stable() -> Result<(), String> {
    let recovery = [
        (CatalogRecoveryKind::InspectEvidence, "inspect_evidence"),
        (
            CatalogRecoveryKind::InspectFullProfile,
            "inspect_full_profile",
        ),
        (CatalogRecoveryKind::OpenFixSite, "open_fix_site"),
        (CatalogRecoveryKind::RefreshAnalysis, "refresh_analysis"),
        (CatalogRecoveryKind::Retry, "retry"),
        (
            CatalogRecoveryKind::SelectWorkspaceRoot,
            "select_workspace_root",
        ),
        (
            CatalogRecoveryKind::RepairConfiguration,
            "repair_configuration",
        ),
        (CatalogRecoveryKind::RetrieveOverflow, "retrieve_overflow"),
        (CatalogRecoveryKind::RunVerification, "run_verification"),
        (CatalogRecoveryKind::RecordReceipt, "record_receipt"),
    ];
    for (kind, name) in recovery {
        if kind.as_str() != name {
            return Err(format!("recovery kind name drifted: {}", kind.as_str()));
        }
    }
    let unavailable = [
        (
            CatalogUnavailableReason::NoBoundedAction,
            "no_bounded_action",
        ),
        (
            CatalogUnavailableReason::MissingProducerEvidence,
            "missing_producer_evidence",
        ),
        (
            CatalogUnavailableReason::UnsafeWithoutRefresh,
            "unsafe_without_refresh",
        ),
    ];
    for (reason, name) in unavailable {
        if reason.as_str() != name {
            return Err(format!(
                "unavailable reason name drifted: {}",
                reason.as_str()
            ));
        }
    }
    if CatalogProfileVisibility::ActionableAndFull.as_str() != "actionable_and_full"
        || CatalogProfileVisibility::FullOnly.as_str() != "full_only"
        || CatalogProfileVisibility::Always.as_str() != "always"
        || CatalogSeveritySource::AdvisoryPolicy.as_str() != "advisory_policy"
        || CatalogSeveritySource::SeverityConfig.as_str() != "severity_config"
        || CatalogSeveritySource::DeliveryLimitation.as_str() != "delivery_limitation"
        || CatalogDefaultSeverity::Warning.as_str() != "warning"
        || CatalogDefaultSeverity::Information.as_str() != "information"
        || CatalogDefaultSeverity::Hint.as_str() != "hint"
        || CatalogPrecondition::CurrentSnapshot.as_str() != "current_snapshot"
        || CatalogPrecondition::CompletedResult.as_str() != "completed_result"
        || CatalogNonClaim::RuntimeProof.as_str() != "not_runtime_proof"
        || CatalogNonClaim::TestAdequacy.as_str() != "not_test_adequacy"
        || CatalogNonClaim::RepairAuthorization.as_str() != "not_repair_authorization"
        || CatalogNonClaim::CleanWorkspace.as_str() != "not_clean_workspace"
        || CatalogNonClaim::SupportPromotion.as_str() != "not_support_promotion"
    {
        return Err("closed catalog vocabulary names drifted".to_string());
    }
    Ok(())
}
