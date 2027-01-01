//! Normalized closeout matrix for the #4799 durable-attempt crash/retry proof
//! (R3 under #2927). Human and JSON views derive from one DTO; skipped or
//! unexercised required rows must not aggregate to a full pass.

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "policy:4799-slice1: closeout DTO and renderers ship before the xtask report route wires them"
    )
)]

use serde::{Deserialize, Serialize};

pub(crate) const REPAIR_ATTEMPT_CLOSEOUT_MATRIX_SCHEMA_VERSION: &str = "0.1";
pub(crate) const REPAIR_ATTEMPT_CLOSEOUT_MATRIX_KIND: &str = "repair_attempt_closeout_matrix";

/// Terminal result for one matrix row (#4799 matrix authority).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CloseoutMatrixResult {
    Pass,
    SemanticFailure,
    MissingEvidence,
    InfrastructureTempfail,
    Incomparable,
}

/// Whether the full matrix may claim R3 closeout complete.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CloseoutMatrixAggregate {
    /// Every required row has a terminal result on each claimed platform.
    Complete,
    /// At least one required row is missing, failed, or not yet exercised.
    Incomplete,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct RepairAttemptCloseoutMatrixRow {
    pub scenario_identity: String,
    pub repository_identity: Option<String>,
    pub store_identity: Option<String>,
    pub attempt_identity: Option<String>,
    pub before_state: Option<String>,
    pub after_state: Option<String>,
    pub fault_or_movement_injected: Option<String>,
    pub observed_status: Option<String>,
    pub observed_currentness: Option<String>,
    pub observed_movement: Option<String>,
    pub observed_evidence_state: Option<String>,
    pub expected_next_or_recovery_action: Option<String>,
    pub artifact_and_process_disposition: Option<String>,
    pub platform_host_class: String,
    pub result: CloseoutMatrixResult,
    pub limitations: Vec<String>,
    pub non_claims: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owning_issue_on_failure: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct RepairAttemptCloseoutMatrixReport {
    pub schema_version: String,
    pub kind: String,
    pub governing_issue: String,
    pub slice_identity: String,
    pub aggregate: CloseoutMatrixAggregate,
    pub rows: Vec<RepairAttemptCloseoutMatrixRow>,
    pub claim_boundary: Vec<String>,
    pub limitations: Vec<String>,
    pub non_claims: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ScenarioDefinition {
    pub identity: &'static str,
    pub title: &'static str,
    pub section: &'static str,
}

/// The twenty-five required scenarios from issue #4799 (stable identities).
pub(crate) fn scenario_catalog() -> &'static [ScenarioDefinition] {
    const CATALOG: &[ScenarioDefinition] = &[
        ScenarioDefinition {
            identity: "normal.default_store_before_edit_after_status",
            title: "Clean default-store before → external test edit → after → retained status",
            section: "normal_and_repeat_use",
        },
        ScenarioDefinition {
            identity: "normal.explicit_store_restart_foreign_cwd",
            title: "Explicit non-default store across process restart and foreign CWD",
            section: "normal_and_repeat_use",
        },
        ScenarioDefinition {
            identity: "normal.finish_a_finish_b_restart_independent",
            title: "Finish A, finish B, restart, inspect A and B independently",
            section: "normal_and_repeat_use",
        },
        ScenarioDefinition {
            identity: "normal.same_seam_distinct_attempt_ids",
            title: "Two same-seam attempts require exact IDs and never cross-link",
            section: "normal_and_repeat_use",
        },
        ScenarioDefinition {
            identity: "normal.completed_phase_idempotent",
            title: "Re-running a completed phase is idempotent or typed already-complete",
            section: "normal_and_repeat_use",
        },
        ScenarioDefinition {
            identity: "interrupt.before_manifest_authoritative",
            title: "Interruption before the initial manifest becomes authoritative",
            section: "interruption_and_publication",
        },
        ScenarioDefinition {
            identity: "interrupt.after_manifest_before_before_artifacts",
            title: "Interruption after manifest publication but before all before artifacts",
            section: "interruption_and_publication",
        },
        ScenarioDefinition {
            identity: "interrupt.during_after_before_terminal_commit",
            title: "Interruption during after observation before terminal commitment",
            section: "interruption_and_publication",
        },
        ScenarioDefinition {
            identity: "interrupt.after_terminal_before_manifest_reference_durable",
            title: "Interruption after attempt-local terminal bytes before manifest reference durable",
            section: "interruption_and_publication",
        },
        ScenarioDefinition {
            identity: "interrupt.compatibility_projection_fails_after_attempt_local_commit",
            title: "Compatibility/global projection write fails after attempt-local result committed",
            section: "interruption_and_publication",
        },
        ScenarioDefinition {
            identity: "interrupt.restart_at_every_boundary",
            title: "Restart at every boundary yields prior valid or one typed recoverable state",
            section: "interruption_and_publication",
        },
        ScenarioDefinition {
            identity: "currentness.wrong_repository_root_store_attempt_substitution",
            title: "Wrong repository/root/store/attempt substitution",
            section: "currentness_and_integrity",
        },
        ScenarioDefinition {
            identity: "currentness.head_base_config_profile_mode_input_movement",
            title: "HEAD, base, config, profile, mode, input or analyzer/binary movement",
            section: "currentness_and_integrity",
        },
        ScenarioDefinition {
            identity: "currentness.manifest_artifact_digest_tamper",
            title: "Manifest, retained artifact, digest, path or provenance tamper",
            section: "currentness_and_integrity",
        },
        ScenarioDefinition {
            identity: "currentness.traversal_symlink_casefold_replay",
            title: "Traversal, symlink/junction escape, case-fold alias and replay under another attempt",
            section: "currentness_and_integrity",
        },
        ScenarioDefinition {
            identity: "currentness.stale_historical_not_current_proof",
            title: "Stale historical result readable but not current proof",
            section: "currentness_and_integrity",
        },
        ScenarioDefinition {
            identity: "currentness.missing_corrupt_one_attempt_isolated",
            title: "Missing/corrupt one attempt does not hide or strengthen another",
            section: "currentness_and_integrity",
        },
        ScenarioDefinition {
            identity: "outcomes.closed_outcome_vocabulary_distinct",
            title: "Closed outcomes remain distinguishable where producers can construct them",
            section: "closed_outcomes_and_axis_separation",
        },
        ScenarioDefinition {
            identity: "outcomes.static_test_cage_mutation_axes_separate",
            title: "Static, test execution, edit-cage, currentness and mutation evidence separate",
            section: "closed_outcomes_and_axis_separation",
        },
        ScenarioDefinition {
            identity: "outcomes.zero_subjects_no_verified_completion",
            title: "Passing process with zero intended subjects cannot manufacture verified completion",
            section: "closed_outcomes_and_axis_separation",
        },
        ScenarioDefinition {
            identity: "outcomes.violated_edit_cage_not_accepted_completion",
            title: "Violated or unevaluated edit cage cannot become accepted completion",
            section: "closed_outcomes_and_axis_separation",
        },
        ScenarioDefinition {
            identity: "compatibility.legacy_manifest_exact_matching_evidence",
            title: "Legacy manifest plus exact matching compatibility evidence retains earned state",
            section: "compatibility_and_platform",
        },
        ScenarioDefinition {
            identity: "compatibility.legacy_missing_evidence_unconfirmed",
            title: "Legacy missing/superseded evidence stays unconfirmed",
            section: "compatibility_and_platform",
        },
        ScenarioDefinition {
            identity: "compatibility.windows_paths_and_linux_atomic_replacement",
            title: "Windows paths with spaces/non-ASCII/backslashes; Linux temporary roots and atomic replacement",
            section: "compatibility_and_platform",
        },
        ScenarioDefinition {
            identity: "compatibility.cleanup_no_owned_child_process_or_lock",
            title: "Cleanup leaves no owned child process, locked artifact or uncontrolled temp directory",
            section: "compatibility_and_platform",
        },
    ];
    CATALOG
}

pub(crate) fn placeholder_row(
    definition: &ScenarioDefinition,
    platform_host_class: &str,
    limitation: &str,
) -> RepairAttemptCloseoutMatrixRow {
    RepairAttemptCloseoutMatrixRow {
        scenario_identity: definition.identity.to_string(),
        repository_identity: None,
        store_identity: None,
        attempt_identity: None,
        before_state: None,
        after_state: None,
        fault_or_movement_injected: None,
        observed_status: None,
        observed_currentness: None,
        observed_movement: None,
        observed_evidence_state: None,
        expected_next_or_recovery_action: None,
        artifact_and_process_disposition: None,
        platform_host_class: platform_host_class.to_string(),
        result: CloseoutMatrixResult::MissingEvidence,
        limitations: vec![limitation.to_string()],
        non_claims: vec![
            "This row is not yet exercised in the closeout matrix runner.".to_string(),
        ],
        owning_issue_on_failure: None,
    }
}

/// Every catalog identity appears exactly once in the report rows.
pub(crate) fn catalog_identities_match(rows: &[RepairAttemptCloseoutMatrixRow]) -> bool {
    let catalog = scenario_catalog();
    if rows.len() != catalog.len() {
        return false;
    }
    let expected: std::collections::BTreeSet<&str> = catalog
        .iter()
        .map(|definition| definition.identity)
        .collect();
    let found: std::collections::BTreeSet<&str> = rows
        .iter()
        .map(|row| row.scenario_identity.as_str())
        .collect();
    expected == found
}

pub(crate) fn aggregate_closeout(
    rows: &[RepairAttemptCloseoutMatrixRow],
) -> CloseoutMatrixAggregate {
    if !catalog_identities_match(rows) {
        return CloseoutMatrixAggregate::Incomplete;
    }
    let complete = rows.iter().all(|row| {
        matches!(
            row.result,
            CloseoutMatrixResult::Pass | CloseoutMatrixResult::Incomparable
        )
    });
    if complete {
        CloseoutMatrixAggregate::Complete
    } else {
        CloseoutMatrixAggregate::Incomplete
    }
}

pub(crate) fn build_slice_report(
    slice_identity: &str,
    rows: Vec<RepairAttemptCloseoutMatrixRow>,
) -> RepairAttemptCloseoutMatrixReport {
    let aggregate = aggregate_closeout(&rows);
    RepairAttemptCloseoutMatrixReport {
        schema_version: REPAIR_ATTEMPT_CLOSEOUT_MATRIX_SCHEMA_VERSION.to_string(),
        kind: REPAIR_ATTEMPT_CLOSEOUT_MATRIX_KIND.to_string(),
        governing_issue: "#4799".to_string(),
        slice_identity: slice_identity.to_string(),
        aggregate,
        rows,
        claim_boundary: vec![
            "The matrix records production-path failure/recovery observations for the durable RepairAttempt transaction.".to_string(),
            "A complete aggregate does not prove repair correctness, test adequacy, or broad real-repository usefulness.".to_string(),
        ],
        limitations: vec![
            "Slice 1 exercises the normal/repeat-use scenarios on Linux only; remaining rows stay explicitly unexercised until later slices.".to_string(),
        ],
        non_claims: vec![
            "No runtime mutation outcomes.".to_string(),
            "No support-tier or release promotion.".to_string(),
        ],
    }
}

pub(crate) fn render_closeout_json(
    report: &RepairAttemptCloseoutMatrixReport,
) -> Result<String, String> {
    serde_json::to_string_pretty(report).map_err(|error| {
        format!(
            "encode closeout matrix failed: {error}; fix non-serializable report fields, then re-run the closeout matrix export"
        )
    })
}

pub(crate) fn render_closeout_markdown(report: &RepairAttemptCloseoutMatrixReport) -> String {
    let mut out = String::new();
    out.push_str("# Repair attempt closeout matrix\n\n");
    out.push_str(&format!("Governing issue: {}\n\n", report.governing_issue));
    out.push_str(&format!("Slice: {}\n\n", report.slice_identity));
    out.push_str(&format!("Aggregate: {:?}\n\n", report.aggregate));
    out.push_str("| Scenario | Platform | Result |\n");
    out.push_str("| --- | --- | --- |\n");
    for row in &report.rows {
        out.push_str(&format!(
            "| `{}` | {} | {:?} |\n",
            row.scenario_identity, row.platform_host_class, row.result
        ));
    }
    out.push_str("\n## Claim boundary\n\n");
    for line in &report.claim_boundary {
        out.push_str("- ");
        out.push_str(line);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests;
