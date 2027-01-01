#![cfg(not(ripr_lib_test_skip = "output"))]

#[path = "diff_only_coverage_tests.rs"]
mod diff_only_coverage_tests;
use super::*;
use crate::agent::loop_commands::check_repo_exposure_command;
use crate::analysis::seams::SeamGripClass;
use crate::analysis::seams::{ExpectedSink, RepoSeam, RequiredDiscriminator, SeamKind};
use crate::analysis::test_grip_evidence::{
    RelatedTestGrip, RelationConfidence, RelationReason, TestGripEvidence,
};
use crate::analysis::{
    ClassifiedChangeReport, ClassifiedSeam, FileFacts, RaRustSyntaxAdapter, RustIndex,
    RustSyntaxAdapter, inventory_seams_from_index,
};
use crate::analysis_outcome::{
    AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
    AnalysisStage,
};
use crate::app::Mode;
use crate::domain::{
    Confidence, DiscriminatorShape, MissingDiscriminatorFact, OracleKind, OracleStrength,
    StageEvidence, StageState,
};
use crate::output::markdown::powershell_command;
use crate::output::path::display_path;
use crate::output::pilot::RustNotAnalyzed;
use crate::output::pilot::ranking::{top_actionable_seams, withheld_static_limitations};
use crate::output::python_repair_card::PythonRepairCard;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

mod framework_snapshot;
#[cfg(unix)]
mod native_artifacts;
mod panic_outcome;
mod spec_0237;
mod timeout_retry;
mod unreadable;

fn seam(file: &str, line: usize, expression: &str) -> RepoSeam {
    RepoSeam::new(
        file,
        "pricing::discounted_total",
        SeamKind::PredicateBoundary,
        line * 10,
        line,
        expression,
        RequiredDiscriminator::BoundaryValue {
            description: expression.to_string(),
        },
        ExpectedSink::ReturnValue,
    )
}

fn stage(state: StageState) -> StageEvidence {
    StageEvidence::new(state, Confidence::Medium, "stage summary")
}

fn missing() -> MissingDiscriminatorFact {
    MissingDiscriminatorFact {
        value: "input that hits the boundary: amount >= discount_threshold".to_string(),
        reason: "observed values do not include the equality-boundary case".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }
}

fn related_test() -> RelatedTestGrip {
    RelatedTestGrip {
        assertion_targets_non_function: None,
        test_name: "below_threshold_has_no_discount".to_string(),
        file: PathBuf::from("tests/pricing.rs"),
        line: 12,
        test_target: Some(
            crate::analysis::test_grip_evidence::TestTargetEvidence::fixture(
                "below_threshold_has_no_discount",
                std::path::Path::new("tests/pricing.rs"),
                12,
            ),
        ),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        evidence_summary: "exact value assertion".to_string(),
        relation_reason: RelationReason::DirectOwnerCall,
        relation_confidence: RelationConfidence::High,
    }
}

fn pilot_artifacts() -> PilotArtifacts {
    PilotArtifacts {
        repo_exposure_json: PathBuf::from("target/ripr/pilot/repo-exposure.json"),
        repo_exposure_md: PathBuf::from("target/ripr/pilot/repo-exposure.md"),
        agent_seam_packets_json: PathBuf::from("target/ripr/pilot/agent-seam-packets.json"),
        pilot_summary_json: PathBuf::from("target/ripr/pilot/pilot-summary.json"),
        pilot_summary_md: PathBuf::from("target/ripr/pilot/pilot-summary.md"),
    }
}

fn pilot_context(artifacts: &PilotArtifacts) -> PilotSummaryContext<'_> {
    PilotSummaryContext {
        config: None,
        root: Path::new("."),
        mode: &Mode::Draft,
        config_path: Some(Path::new("ripr.toml")),
        max_seams: 5,
        timeout_ms: 30_000,
        timeout_extension_ms: 0,
        artifacts,
        python_first_use: None,
        language_routes: None,
        current_change: None,
        seam_limit: None,
        repo_exposure_byte_bound: None,
        inventory_evidence_limitations: &[],
        requested_base: None,
        refused_starts: None,
    }
}

fn python_repair_card() -> PythonRepairCard {
    PythonRepairCard {
        line_break_names: Default::default(),
        card_version: "python_repair_card.v1".to_string(),
        source: "check_python_preview".to_string(),
        canonical_gap_id:
            "gap:python:src/pricing.py:calculate_discount:predicate_boundary:predicate:amount>=threshold"
                .to_string(),
        language: "python".to_string(),
        language_status: "preview".to_string(),
        authority_boundary: "preview_advisory_only".to_string(),
        repair_action: "strengthen_existing_test".to_string(),
        changed_owner: "calculate_discount".to_string(),
        changed_behavior: "predicate_boundary changed at src/pricing.py:2: `amount >= threshold`"
            .to_string(),
        current_test_evidence:
            "tests/test_pricing.py:6 test_calculate_discount_above_threshold currently has oracle_strength=weak, oracle_kind=broad_assertion: assert result"
                .to_string(),
        missing_discriminator: "amount == threshold".to_string(),
        recommended_test_shape:
            "Strengthen the existing pytest boundary assertion for `amount == threshold`."
                .to_string(),
        suggested_assertion: "Assert the owner result or effect at the boundary `amount == threshold`."
            .to_string(),
        suggested_test_file: "tests/test_pricing.py".to_string(),
        suggested_test_name: "test_calculate_discount_above_threshold".to_string(),
        suggested_test_node_id: Some(
            "tests/test_pricing.py::test_calculate_discount_above_threshold".to_string(),
        ),
        verify_command:
            "pytest tests/test_pricing.py::test_calculate_discount_above_threshold".to_string(),
        verify_cwd: None,
        project_verify: None,
        verify_command_confidence: "high".to_string(),
        receipt_command: None,
        receipt_status: "unavailable_until_python_gap_ledger".to_string(),
        receipt_guidance:
            "Save this `ripr check --format json` report, then run `ripr first-pr --check-output <check.json>` or `ripr reports gap-ledger --check-output <check.json>` to materialize a gap ledger with a concrete receipt command."
                .to_string(),
        stop_conditions: vec![
            "Stop if imports, fixtures, or test setup cannot call the changed owner.".to_string(),
            "Stop if the expected value for the missing discriminator is ambiguous.".to_string(),
            "Stop if adding the test appears to require a production-code edit.".to_string(),
        ],
        limits: vec![
            "Syntax-first Python preview evidence only.".to_string(),
            "No source edits, generated tests, mutation execution, provider calls, or gate authority."
                .to_string(),
            "Verify success alone is not a gap-closure receipt.".to_string(),
        ],
    }
}

fn python_first_use() -> PilotPythonFirstUse {
    PilotPythonFirstUse {
        status: super::types::PilotPythonFirstUseStatus::Ready,
        findings_total: 1,
        repair_cards_total: 1,
        limitation_count: 0,
        analysis_error: None,
        top_repair_card: Some(python_repair_card()),
    }
}

fn pilot_context_with_python<'a>(
    artifacts: &'a PilotArtifacts,
    python_first_use: &'a PilotPythonFirstUse,
) -> PilotSummaryContext<'a> {
    PilotSummaryContext {
        config: None,
        root: Path::new("."),
        mode: &Mode::Draft,
        config_path: None,
        max_seams: 5,
        timeout_ms: 30_000,
        timeout_extension_ms: 0,
        artifacts,
        python_first_use: Some(python_first_use),
        language_routes: None,
        current_change: None,
        seam_limit: None,
        repo_exposure_byte_bound: None,
        inventory_evidence_limitations: &[],
        requested_base: None,
        refused_starts: None,
    }
}

fn classified_with(
    class: SeamGripClass,
    file: &str,
    line: usize,
    missing_discriminators: Vec<MissingDiscriminatorFact>,
    related_tests: Vec<RelatedTestGrip>,
) -> ClassifiedSeam {
    let seam = seam(file, line, "amount >= discount_threshold");
    ClassifiedSeam {
        evidence: TestGripEvidence {
            seam_id: seam.id().clone(),
            related_tests: related_tests.into_iter().map(std::sync::Arc::new).collect(),
            reach: stage(StageState::Yes),
            unresolved_reach_limit: None,
            activate: stage(StageState::Yes),
            propagate: stage(StageState::Yes),
            observe: stage(StageState::Yes),
            discriminate: stage(StageState::Weak),
            observed_values: Vec::new(),
            missing_discriminators,
            statically_contradicted_related_tests: 0,
            new_test_target: None,
            repair_target_spelled_function_names: BTreeMap::new(),
        },
        seam,
        class,
    }
}

#[test]
fn pilot_ranking_prefers_actionable_class_order_before_tie_breakers() {
    let ungripped = classified_with(
        SeamGripClass::Ungripped,
        "src/a.rs",
        10,
        vec![missing()],
        vec![related_test()],
    );
    let weak = classified_with(
        SeamGripClass::WeaklyGripped,
        "src/z.rs",
        99,
        Vec::new(),
        Vec::new(),
    );

    let entries = [ungripped, weak];
    let ranked = top_actionable_seams(&entries, 5, None, None);
    assert_eq!(ranked[0].class, SeamGripClass::WeaklyGripped);
    assert_eq!(ranked[1].class, SeamGripClass::Ungripped);
}

#[test]
fn pilot_ranking_uses_evidence_tie_breakers_then_stable_location() {
    let no_missing = classified_with(
        SeamGripClass::WeaklyGripped,
        "src/a.rs",
        10,
        Vec::new(),
        vec![related_test()],
    );
    let with_missing = classified_with(
        SeamGripClass::WeaklyGripped,
        "src/b.rs",
        10,
        vec![missing()],
        Vec::new(),
    );
    let stable_first = classified_with(
        SeamGripClass::WeaklyGripped,
        "src/c.rs",
        10,
        Vec::new(),
        Vec::new(),
    );
    let stable_second = classified_with(
        SeamGripClass::WeaklyGripped,
        "src/d.rs",
        10,
        Vec::new(),
        Vec::new(),
    );

    let entries = [stable_second, stable_first, no_missing, with_missing];
    let ranked = top_actionable_seams(&entries, 5, None, None);
    assert_eq!(display_path(ranked[0].seam.file()), "src/b.rs");
    assert_eq!(display_path(ranked[1].seam.file()), "src/a.rs");
    assert_eq!(display_path(ranked[2].seam.file()), "src/c.rs");
    assert_eq!(display_path(ranked[3].seam.file()), "src/d.rs");
}

/// A seam of `owner` in `file`; the shared `seam` helper fixes one owner.
fn classified_in_owner(
    class: SeamGripClass,
    file: &str,
    owner: &str,
    line: usize,
) -> ClassifiedSeam {
    let mut entry = classified_with(class, file, line, Vec::new(), Vec::new());
    entry.seam = RepoSeam::new(
        file,
        owner,
        SeamKind::PredicateBoundary,
        line * 10,
        line,
        "amount >= discount_threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount >= discount_threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    entry.evidence.seam_id = entry.seam.id().clone();
    entry
}

fn ranked_places(ranked: &[&ClassifiedSeam]) -> Vec<(String, usize)> {
    ranked
        .iter()
        .map(|entry| (entry.seam.owner().to_string(), entry.seam.display_line()))
        .collect()
}

#[test]
fn pilot_ranking_takes_one_seam_per_owner_before_a_second() {
    // #5770: three adjacent seams of one function sorted ahead of another
    // function's seam by location alone; each owner now gets one pick first.
    let entries = [
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/a.rs", "a::clone", 10),
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/a.rs", "a::clone", 11),
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/a.rs", "a::clone", 12),
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/a.rs", "a::as_str", 40),
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/b.rs", "b::parse", 5),
    ];

    assert_eq!(
        ranked_places(&top_actionable_seams(&entries, 3, None, None)),
        [
            ("a::clone".to_string(), 10),
            ("a::as_str".to_string(), 40),
            ("b::parse".to_string(), 5),
        ]
    );
    // Past one round, the owner's remaining seams follow in location order.
    assert_eq!(
        ranked_places(&top_actionable_seams(&entries, 5, None, None))[3..],
        [("a::clone".to_string(), 11), ("a::clone".to_string(), 12)]
    );
}

#[test]
fn pilot_ranking_spreads_owners_without_crossing_class_order() {
    // The same owner name in another file is another function.
    let entries = [
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/a.rs", "fmt", 1),
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/a.rs", "fmt", 2),
        classified_in_owner(SeamGripClass::Ungripped, "src/b.rs", "parse", 1),
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/c.rs", "fmt", 1),
    ];

    let ranked = top_actionable_seams(&entries, 4, None, None);
    assert_eq!(
        ranked
            .iter()
            .map(|entry| (display_path(entry.seam.file()), entry.seam.display_line()))
            .collect::<Vec<_>>(),
        [
            ("src/a.rs".to_string(), 1),
            ("src/c.rs".to_string(), 1),
            ("src/a.rs".to_string(), 2),
            ("src/b.rs".to_string(), 1),
        ]
    );
}

#[test]
fn pilot_ranking_counts_owner_rounds_across_classes() {
    // A function already listed for a weak seam does not get a fresh first
    // pick among the unrevealed ones: the other function's two lead.
    let entries = [
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/z.rs", "z::fmt", 1),
        classified_in_owner(SeamGripClass::ReachableUnrevealed, "src/z.rs", "z::fmt", 9),
        classified_in_owner(
            SeamGripClass::ReachableUnrevealed,
            "src/b.rs",
            "b::parse",
            1,
        ),
        classified_in_owner(
            SeamGripClass::ReachableUnrevealed,
            "src/b.rs",
            "b::parse",
            2,
        ),
    ];

    assert_eq!(
        ranked_places(&top_actionable_seams(&entries, 4, None, None)),
        [
            ("z::fmt".to_string(), 1),
            ("b::parse".to_string(), 1),
            ("b::parse".to_string(), 2),
            ("z::fmt".to_string(), 9),
        ]
    );
}

#[test]
fn pilot_ranking_counts_owner_rounds_inside_the_in_change_bucket() {
    // #6851: the class-crossing test above has no current change. When every
    // seam is on a changed line, rounds still count across classes inside
    // that bucket: z already listed for a weak seam does not get a fresh
    // first pick among the unrevealed ones. Per-class rounds would list
    // z.rs:9 before b.rs:2.
    let z_weak = classified_in_owner(SeamGripClass::WeaklyGripped, "src/z.rs", "z::fmt", 1);
    let z_unrevealed =
        classified_in_owner(SeamGripClass::ReachableUnrevealed, "src/z.rs", "z::fmt", 9);
    let b_first = classified_in_owner(
        SeamGripClass::ReachableUnrevealed,
        "src/b.rs",
        "b::parse",
        1,
    );
    let b_second = classified_in_owner(
        SeamGripClass::ReachableUnrevealed,
        "src/b.rs",
        "b::parse",
        2,
    );
    let change = changed_lines(&[
        ("src/z.rs", 1),
        ("src/z.rs", 9),
        ("src/b.rs", 1),
        ("src/b.rs", 2),
    ]);
    assert_change_membership(&change, &[&z_weak, &z_unrevealed, &b_first, &b_second], &[]);

    let expected = [
        ("z::fmt".to_string(), 1),
        ("b::parse".to_string(), 1),
        ("b::parse".to_string(), 2),
        ("z::fmt".to_string(), 9),
    ];
    let forward = [z_weak, z_unrevealed, b_first, b_second];
    assert_eq!(
        ranked_places(&top_actionable_seams(&forward, 4, Some(&change), None)),
        expected
    );
    let mut reversed = forward.clone();
    reversed.reverse();
    assert_eq!(
        ranked_places(&top_actionable_seams(&reversed, 4, Some(&change), None)),
        expected
    );
}

#[test]
fn pilot_ranking_counts_owner_rounds_across_the_in_change_boundary() {
    // #6851: owner A has two in-change seams and one out-of-change; B has
    // two in-change; C has two out-of-change. The key is
    // `(in_change, class, round)` with rounds counted across the walk, so:
    // in-change round 0 of each owner, then in-change round 1, then
    // out-of-change round 0 of C (who has not appeared yet), then C's
    // round 1, then A's out-of-change as round 2. RankKey-only inside
    // in-change would keep A's two changed seams adjacent. Resetting
    // rounds per bucket would list A's out-of-change with C's first pick.
    // Sorting by `(class, round)` without in_change would mix C into the
    // first round.
    let a10 = classified_in_owner(SeamGripClass::WeaklyGripped, "src/a.rs", "a::clone", 10);
    let a11 = classified_in_owner(SeamGripClass::WeaklyGripped, "src/a.rs", "a::clone", 11);
    let a90 = classified_in_owner(SeamGripClass::WeaklyGripped, "src/a.rs", "a::clone", 90);
    let b20 = classified_in_owner(SeamGripClass::WeaklyGripped, "src/b.rs", "b::parse", 20);
    let b21 = classified_in_owner(SeamGripClass::WeaklyGripped, "src/b.rs", "b::parse", 21);
    let c1 = classified_in_owner(SeamGripClass::WeaklyGripped, "src/c.rs", "c::fmt", 1);
    let c2 = classified_in_owner(SeamGripClass::WeaklyGripped, "src/c.rs", "c::fmt", 2);
    let change = changed_lines(&[
        ("src/a.rs", 10),
        ("src/a.rs", 11),
        ("src/b.rs", 20),
        ("src/b.rs", 21),
    ]);
    assert_change_membership(&change, &[&a10, &a11, &b20, &b21], &[&a90, &c1, &c2]);

    let expected = [
        ("a::clone".to_string(), 10),
        ("b::parse".to_string(), 20),
        ("a::clone".to_string(), 11),
        ("b::parse".to_string(), 21),
        ("c::fmt".to_string(), 1),
        ("c::fmt".to_string(), 2),
        ("a::clone".to_string(), 90),
    ];
    let forward = [a10, a11, a90, b20, b21, c1, c2];
    assert_eq!(
        ranked_places(&top_actionable_seams(&forward, 7, Some(&change), None)),
        expected
    );
    let mut reversed = forward.clone();
    reversed.reverse();
    assert_eq!(
        ranked_places(&top_actionable_seams(&reversed, 7, Some(&change), None)),
        expected
    );

    let artifacts = pilot_artifacts();
    let mut context = pilot_context(&artifacts);
    context.max_seams = 7;
    context.current_change = Some(&change);
    let md = render_pilot_summary_md(&forward, context);
    let ranked = md.find("## Ranked Seams").map_or("", |start| &md[start..]);
    let in_change = [
        "src/a.rs:10 `predicate_boundary` (in your current change)",
        "src/b.rs:20 `predicate_boundary` (in your current change)",
        "src/a.rs:11 `predicate_boundary` (in your current change)",
        "src/b.rs:21 `predicate_boundary` (in your current change)",
    ];
    let out_of_change = [
        "src/c.rs:1 `predicate_boundary`\n",
        "src/c.rs:2 `predicate_boundary`\n",
        "src/a.rs:90 `predicate_boundary`\n",
    ];
    let mut last = 0_usize;
    for needle in in_change.iter().chain(out_of_change.iter()) {
        let at = ranked[last..].find(needle).unwrap_or(usize::MAX);
        assert!(
            at != usize::MAX,
            "missing `{needle}` after byte {last} in {md}"
        );
        last += at + needle.len();
    }
    assert!(
        !ranked.contains("src/c.rs:1 `predicate_boundary` (in your current change)"),
        "{md}"
    );
    assert!(
        !ranked.contains("src/a.rs:90 `predicate_boundary` (in your current change)"),
        "{md}"
    );
}

#[test]
fn pilot_summary_md_names_unlisted_seams_on_an_owners_first_pick_only() {
    // a::clone is listed twice (rounds 0 and 1) with two seams left over.
    let entries = [
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/a.rs", "a::clone", 10),
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/a.rs", "a::clone", 11),
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/a.rs", "a::clone", 12),
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/a.rs", "a::clone", 13),
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/b.rs", "b::parse", 5),
    ];
    let artifacts = pilot_artifacts();
    let mut context = pilot_context(&artifacts);
    context.max_seams = 3;
    let md = render_pilot_summary_md(&entries, context);

    let note = "   - Also in this function: 2 more actionable seams not listed here\n";
    assert_eq!(md.matches(note).count(), 1, "{md}");
    // In the ranked list, the note sits inside entry 1 (a::clone at line 10),
    // before entry 2 (b::parse) and entry 3 (a::clone's second pick).
    let ranked = md.find("## Ranked Seams").map_or("", |start| &md[start..]);
    let entry = |prefix: &str| ranked.find(prefix).unwrap_or(usize::MAX);
    let at = ranked.find(note).unwrap_or(usize::MAX);
    assert!(ranked.contains("src/a.rs:10"), "{md}");
    assert!(entry("1. `") < at && at < entry("2. `"), "{md}");
    assert!(entry("3. `") > entry("2. `"), "{md}");
}

#[test]
fn pilot_summary_json_marks_the_actionable_total_as_a_lower_bound_after_a_seam_limit()
-> Result<(), String> {
    // #6739: the JSON consumer must be able to tell a complete count from a
    // lower bound, exactly as the Markdown "at least N" wording does.
    let entries = [classified_in_owner(
        SeamGripClass::WeaklyGripped,
        "src/a.rs",
        "a::clone",
        10,
    )];
    let limit = crate::analysis::SeamLimitInfo {
        analyzed: 3,
        total: 7,
        source: crate::analysis::SeamLimitSource::Configured,
    };
    let artifacts = pilot_artifacts();
    let mut context = pilot_context(&artifacts);
    context.seam_limit = Some(&limit);
    let limited: serde_json::Value =
        serde_json::from_str(&render_pilot_summary_json(&entries, context))
            .map_err(|err| err.to_string())?;
    assert_eq!(limited["actionable_seams_total"], 1);
    assert_eq!(limited["actionable_seams_total_is_lower_bound"], true);
    assert_eq!(
        limited["seam_limit"],
        serde_json::json!({"analyzed": 3, "total": 7, "source": "configured"})
    );

    context.seam_limit = None;
    let exact: serde_json::Value =
        serde_json::from_str(&render_pilot_summary_json(&entries, context))
            .map_err(|err| err.to_string())?;
    assert_eq!(exact["actionable_seams_total"], 1);
    assert_eq!(exact["actionable_seams_total_is_lower_bound"], false);
    assert!(exact["seam_limit"].is_null(), "{exact}");
    Ok(())
}

#[test]
fn pilot_summary_discloses_the_repo_exposure_byte_bound_and_only_then() -> Result<(), String> {
    // #12108: repo-exposure.json's seams[] was cut to a byte budget while the
    // ranking still covers every seam, so both summaries must say so.
    let entries = [classified_in_owner(
        SeamGripClass::WeaklyGripped,
        "src/a.rs",
        "a::clone",
        10,
    )];
    let bound = crate::output::repo_exposure::bound_repo_exposure_seams(
        &entries,
        Some((1, crate::analysis::SeamLimitSource::Configured)),
        |_| false,
        &[],
        None,
    )
    .ok_or("one entry over a one-byte budget must be cut")?;
    let artifacts = pilot_artifacts();
    let mut context = pilot_context(&artifacts);
    context.repo_exposure_byte_bound = Some(&bound);
    let bounded: serde_json::Value =
        serde_json::from_str(&render_pilot_summary_json(&entries, context))
            .map_err(|err| err.to_string())?;
    assert_eq!(bounded["repo_exposure_byte_bound"]["seams_rendered"], 0);
    assert_eq!(bounded["repo_exposure_byte_bound"]["seams_total"], 1);
    assert_eq!(bounded["repo_exposure_byte_bound"]["byte_budget"], 1);
    assert_eq!(bounded["repo_exposure_byte_bound"]["source"], "configured");
    assert_eq!(
        bounded["repo_exposure_byte_bound"]["control"],
        "RIPR_PILOT_REPO_EXPOSURE_BYTES"
    );
    // The ranking is not cut by the file's byte budget.
    assert_eq!(bounded["actionable_seams_total_is_lower_bound"], false);
    assert!(bounded["seam_limit"].is_null(), "{bounded}");
    let md = render_pilot_summary_md(&entries, context);
    assert!(md.contains("repo-exposure.json byte bound reached"), "{md}");

    context.repo_exposure_byte_bound = None;
    let exact: serde_json::Value =
        serde_json::from_str(&render_pilot_summary_json(&entries, context))
            .map_err(|err| err.to_string())?;
    assert!(exact["repo_exposure_byte_bound"].is_null(), "{exact}");
    assert!(
        !render_pilot_summary_md(&entries, context).contains("byte bound reached"),
        "no cut, no disclosure"
    );
    Ok(())
}

#[test]
fn pilot_outcome_route_leaves_a_seam_limited_repo_exposure_file_for_a_full_baseline()
-> Result<(), String> {
    // #12150: `ripr outcome` refuses a seam-limited repo-exposure file, so
    // the summary must not point its outcome command at that file.
    let entries = [classified_in_owner(
        SeamGripClass::WeaklyGripped,
        "src/a.rs",
        "a::clone",
        10,
    )];
    let limit = crate::analysis::SeamLimitInfo {
        analyzed: 1,
        total: 7,
        source: crate::analysis::SeamLimitSource::Default,
    };
    let artifacts = pilot_artifacts();
    let mut context = pilot_context(&artifacts);
    context.seam_limit = Some(&limit);
    let limited: serde_json::Value =
        serde_json::from_str(&render_pilot_summary_json(&entries, context))
            .map_err(|err| err.to_string())?;
    let next = &limited["next"];
    let outcome = next["outcome_command"].as_str().unwrap_or_default();
    assert!(outcome.contains("before.repo-exposure.json"), "{next}");
    assert!(
        next["before_snapshot_command"]
            .as_str()
            .is_some_and(|command| command.contains("before.repo-exposure.json")),
        "{next}"
    );
    // #20589: the screen says which capture runs after the edit.
    let after_edit = "then, with the test added:";
    let screen = render_pilot_terminal(&entries, context);
    let (baseline, rest) = screen
        .split_once(after_edit)
        .ok_or_else(|| format!("no line between the two captures:\n{screen}"))?;
    assert!(
        baseline.contains("before.repo-exposure.json")
            && !baseline.contains("after.repo-exposure.json")
            && rest.contains("after.repo-exposure.json"),
        "{screen}"
    );
    // Discriminating negative: an uncut run compares the pilot file itself.
    context.seam_limit = None;
    assert!(!render_pilot_terminal(&entries, context).contains(after_edit));
    let exact: serde_json::Value =
        serde_json::from_str(&render_pilot_summary_json(&entries, context))
            .map_err(|err| err.to_string())?;
    let next = &exact["next"];
    assert!(next.get("before_snapshot_command").is_none(), "{next}");
    assert!(
        !next["outcome_command"]
            .as_str()
            .unwrap_or_default()
            .contains("before.repo-exposure.json"),
        "{next}"
    );
    Ok(())
}

#[test]
fn pilot_snapshot_commands_lift_the_inventory_cap_after_a_seam_limit() -> Result<(), String> {
    // #12150: the suggested `check` snapshots run under the default 10,000
    // seam inventory cap (or any configured limit), so on a repository above
    // it both files would be cut and `ripr outcome` would refuse them. A
    // seam-limited pilot run, whether the limit was the default or an
    // explicit setting, lifts the cap for both snapshot commands.
    let entries = [classified_in_owner(
        SeamGripClass::WeaklyGripped,
        "src/a.rs",
        "a::clone",
        10,
    )];
    let lift = format!("{}=0 ", crate::analysis::REPO_EXPOSURE_SEAM_LIMIT_ENV);
    for (source, analyzed, total) in [
        (crate::analysis::SeamLimitSource::Default, 2_000, 10_001),
        (crate::analysis::SeamLimitSource::Configured, 500, 700),
    ] {
        let limit = crate::analysis::SeamLimitInfo {
            analyzed,
            total,
            source,
        };
        let artifacts = pilot_artifacts();
        let mut context = pilot_context(&artifacts);
        context.seam_limit = Some(&limit);
        let json: serde_json::Value =
            serde_json::from_str(&render_pilot_summary_json(&entries, context))
                .map_err(|err| err.to_string())?;
        let next = &json["next"];
        for key in ["before_snapshot_command", "after_snapshot_command"] {
            let command = next[key].as_str().unwrap_or_default();
            assert!(command.starts_with(&lift), "{key}: {next}");
            assert!(command.contains(" check --root "), "{key}: {next}");
        }
        let md = render_pilot_summary_md(&entries, context);
        assert!(md.contains(&format!("\n{lift}ripr check ")), "{md}");
        assert!(
            md.contains("$env:RIPR_REPO_EXPOSURE_SEAM_LIMIT = '0'; try {"),
            "the PowerShell form scopes the same variable: {md}"
        );
    }

    // Discriminating negatives: an uncut run keeps the plain command, and a
    // byte bound alone cannot cut the inventory, so it does not lift the cap.
    let artifacts = pilot_artifacts();
    let context = pilot_context(&artifacts);
    let json: serde_json::Value =
        serde_json::from_str(&render_pilot_summary_json(&entries, context))
            .map_err(|err| err.to_string())?;
    let after = json["next"]["after_snapshot_command"]
        .as_str()
        .unwrap_or_default();
    assert!(!after.contains("RIPR_REPO_EXPOSURE_SEAM_LIMIT"), "{after}");
    Ok(())
}

#[test]
fn pilot_summary_md_marks_owner_counts_as_lower_bounds_after_a_seam_limit() {
    // #6602: a seam limit dropped classified seams before ranking, so a
    // function may have more seams than the kept slice shows.
    let entries = [
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/a.rs", "a::clone", 10),
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/a.rs", "a::clone", 11),
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/a.rs", "a::clone", 12),
    ];
    let limit = crate::analysis::SeamLimitInfo {
        analyzed: 3,
        total: 7,
        source: crate::analysis::SeamLimitSource::Default,
    };
    let artifacts = pilot_artifacts();
    let mut context = pilot_context(&artifacts);
    context.max_seams = 1;
    context.seam_limit = Some(&limit);
    let md = render_pilot_summary_md(&entries, context);

    assert!(
        md.contains("- Seam limit reached: analyzed 3 of 7 seams, kept as the inventory's path-order slice plus seams your change touches that fit the budget, then ranked by actionability within that slice -- a Rust recommendation, when present, is the highest-ranked seam in this slice, not of the whole repository; actionable-seam and owner counts below cover this slice only\n- Actionable seams: at least 3, showing up to 1\n- Pass `--max-seams N` to rank more seams.\n\n"),
        "{md}"
    );
    assert!(
        md.contains(
            "   - Also in this function: at least 2 more actionable seams not listed here\n"
        ),
        "{md}"
    );

    context.seam_limit = None;
    let md = render_pilot_summary_md(&entries, context);
    assert!(!md.contains("Seam limit reached"), "{md}");
    assert!(
        md.contains("- Actionable seams: 3 total, showing up to 1\n- Pass `--max-seams N` to rank more seams.\n"),
        "{md}"
    );
    assert!(
        md.contains("   - Also in this function: 2 more actionable seams not listed here\n"),
        "{md}"
    );
}

#[test]
fn pilot_summary_md_counts_an_owners_unlisted_seams_once() {
    let entries = [
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/a.rs", "a::clone", 10),
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/a.rs", "a::clone", 11),
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/a.rs", "a::clone", 12),
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/b.rs", "b::parse", 5),
        // Solved seams are not "more to do" in the function.
        classified_in_owner(SeamGripClass::StronglyGripped, "src/b.rs", "b::parse", 6),
    ];
    let artifacts = pilot_artifacts();
    let mut context = pilot_context(&artifacts);
    context.max_seams = 2;
    let md = render_pilot_summary_md(&entries, context);

    assert_eq!(
        md.matches("   - Also in this function: 2 more actionable seams not listed here\n")
            .count(),
        1,
        "{md}"
    );
    assert!(!md.contains("more actionable seam not listed"), "{md}");

    context.max_seams = 5;
    let md = render_pilot_summary_md(&entries, context);
    assert!(!md.contains("Also in this function"), "{md}");
}

#[test]
fn pilot_ranking_excludes_solved_governed_classes() {
    let strong = classified_with(
        SeamGripClass::StronglyGripped,
        "src/strong.rs",
        1,
        Vec::new(),
        Vec::new(),
    );
    let intentional = classified_with(
        SeamGripClass::Intentional,
        "src/intentional.rs",
        2,
        Vec::new(),
        Vec::new(),
    );
    let suppressed = classified_with(
        SeamGripClass::Suppressed,
        "src/suppressed.rs",
        3,
        Vec::new(),
        Vec::new(),
    );
    let opaque = classified_with(
        SeamGripClass::Opaque,
        "src/opaque.rs",
        4,
        Vec::new(),
        Vec::new(),
    );

    // #5497: opaque is a static limitation, so it is withheld rather than
    // ranked; the solved and governed classes are neither.
    let entries = [strong, intentional, suppressed, opaque];
    let ranked = top_actionable_seams(&entries, 5, None, None);
    assert!(ranked.is_empty());
    assert_eq!(withheld_static_limitations(&entries), 1);
}

#[test]
fn pilot_ranking_admits_gap_classes_only() {
    // #5497: one seam of every class, each in its own function. Only the
    // gap classes rank; the classes the classifier reached by stopping on a
    // stage it could not establish are withheld and counted, and the solved
    // and governed classes are neither ranked nor withheld.
    let entries = SeamGripClass::ALL
        .into_iter()
        .enumerate()
        .map(|(idx, class)| classified_in_owner(class, "src/lib.rs", &format!("f{idx}"), idx + 1))
        .collect::<Vec<_>>();

    let ranked = top_actionable_seams(&entries, entries.len(), None, None)
        .iter()
        .map(|entry| entry.class)
        .collect::<Vec<_>>();
    assert_eq!(
        ranked,
        [
            SeamGripClass::WeaklyGripped,
            SeamGripClass::Ungripped,
            SeamGripClass::ReachableUnrevealed,
        ]
    );
    assert_eq!(withheld_static_limitations(&entries), 5);
    for class in SeamGripClass::ALL {
        assert_eq!(
            entries
                .iter()
                .any(|entry| entry.class == class && ranked.contains(&entry.class)),
            matches!(
                class,
                SeamGripClass::WeaklyGripped
                    | SeamGripClass::Ungripped
                    | SeamGripClass::ReachableUnrevealed
            ),
            "{class:?}"
        );
        assert!(
            !(ranked.contains(&class) && class.is_static_limitation()),
            "{class:?}"
        );
    }
}

#[test]
fn pilot_summary_ranks_a_true_gap_ahead_of_withheld_limitations() {
    // #5497 mixed queue: one ungripped seam and three static limitations.
    let entries = [
        classified_in_owner(SeamGripClass::ActivationUnknown, "src/a.rs", "a::f", 1),
        classified_in_owner(SeamGripClass::Opaque, "src/a.rs", "a::f", 2),
        classified_in_owner(SeamGripClass::PropagationUnknown, "src/b.rs", "b::g", 3),
        classified_in_owner(SeamGripClass::Ungripped, "src/c.rs", "c::h", 4),
    ];
    let artifacts = pilot_artifacts();
    let context = pilot_context(&artifacts);

    let json = render_pilot_summary_json(&entries, context);
    let value: serde_json::Value = serde_json::from_str(&json).unwrap_or_default();
    assert_eq!(value["actionable_seams_total"], 1, "{json}");
    assert_eq!(value["withheld_static_limitations_total"], 3, "{json}");
    let top = value["top_actionable_seams"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert_eq!(top.len(), 1, "{json}");
    assert_eq!(top[0]["grip_class"], "ungripped", "{json}");

    let md = render_pilot_summary_md(&entries, context);
    assert!(
        md.contains(
            "- Withheld: 3 spots (ripr cannot tell from the code whether a test would notice a change there, so nothing here is listed as a gap; listed in `target/ripr/pilot/repo-exposure.md`)\n"
        ),
        "{md}"
    );
    assert!(md.contains("src/c.rs:4"), "{md}");
    assert!(!md.contains("src/a.rs:1"), "{md}");

    let terminal = render_pilot_terminal(&entries, context);
    assert!(
        terminal.contains(
            "  withheld: 3 spots (ripr cannot tell from the code whether a test would notice a change there, so nothing here is listed as a gap)\n"
        ),
        "{terminal}"
    );
    assert!(terminal.contains("src/c.rs:4"), "{terminal}");
}

fn classified_with_propagate_state(
    class: SeamGripClass,
    file: &str,
    line: usize,
    propagate: StageState,
) -> ClassifiedSeam {
    let mut entry = classified_with(class, file, line, vec![missing()], vec![related_test()]);
    entry.evidence.propagate = stage(propagate);
    entry
}

#[test]
fn pilot_ranking_uses_is_static_limited_not_class_alone_for_gap_classes() {
    // #5497 policy single authority: a gap-class seam with an unknown stage
    // is withheld like evidence-record actionability, not ranked on class alone.
    let limited_gap_class = classified_with_propagate_state(
        SeamGripClass::WeaklyGripped,
        "src/a.rs",
        10,
        StageState::Unknown,
    );
    let true_gap = classified_in_owner(SeamGripClass::Ungripped, "src/b.rs", "b::g", 11);
    let entries = [limited_gap_class, true_gap];
    let ranked = top_actionable_seams(&entries, 5, None, None);
    assert_eq!(ranked.len(), 1);
    assert_eq!(ranked[0].class, SeamGripClass::Ungripped);
    assert_eq!(withheld_static_limitations(&entries), 1);
}

#[test]
fn pilot_ranks_an_unreached_ungripped_seam_whose_activation_is_unknown() {
    // #5497: with no test reaching the seam, `activate: unknown` is the
    // missing test, not a limitation. The pilot answer key confirms these
    // seams by mutation, so withholding them cost every seam-tier pick.
    let mut unreached = classified_in_owner(SeamGripClass::Ungripped, "src/a.rs", "a::f", 10);
    unreached.evidence.reach = stage(StageState::No);
    unreached.evidence.activate = stage(StageState::Unknown);
    unreached.evidence.activate.summary =
        "No concrete activation values observed for seam `x > 1`".to_string();
    // The summary quotes the seam expression. A keyword in the expression
    // (`snapshot_count`) must not read as a snapshot limitation.
    let mut quoting = classified_in_owner(SeamGripClass::Ungripped, "src/d.rs", "d::k", 13);
    quoting.evidence.reach = stage(StageState::No);
    quoting.evidence.activate = stage(StageState::Unknown);
    quoting.evidence.activate.summary =
        "No concrete activation values observed for seam `snapshot_count >= 10`".to_string();
    let mut limited = classified_in_owner(SeamGripClass::Ungripped, "src/b.rs", "b::g", 11);
    limited.evidence.reach = stage(StageState::Yes);
    limited.evidence.activate = stage(StageState::Unknown);
    // A producer-named operand limit survives absent reach: the activation
    // is unknown because ripr cannot resolve the boundary, not because no
    // test calls the seam.
    let mut unresolved = classified_in_owner(SeamGripClass::Ungripped, "src/c.rs", "c::h", 12);
    unresolved.evidence.reach = stage(StageState::No);
    unresolved.evidence.activate = stage(StageState::Unknown);
    unresolved.evidence.activate.summary = "activation_boundary_input_unresolved: Boundary activation operands are local or computed for seam `x > limit`; add analyzer support for local/computed boundary operand resolution before emitting an actionable repair packet".to_string();
    let entries = [unreached, quoting, limited, unresolved];
    let ranked = top_actionable_seams(&entries, 5, None, None);
    assert_eq!(
        ranked_places(&ranked),
        vec![("a::f".to_string(), 10), ("d::k".to_string(), 13)]
    );
    assert_eq!(withheld_static_limitations(&entries), 2);

    // The limitation projection agrees with eligibility: the exempt
    // activation carries no limitation, the producer-named one keeps its.
    let stages = |entry: &ClassifiedSeam| {
        crate::output::evidence_record::static_limitations_for(entry)
            .into_iter()
            .map(|limitation| limitation.stage)
            .collect::<Vec<_>>()
    };
    assert!(!stages(&entries[0]).contains(&"activate".to_string()));
    assert!(!stages(&entries[1]).contains(&"activate".to_string()));
    assert!(stages(&entries[3]).contains(&"activate".to_string()));
}

#[test]
fn pilot_summary_with_only_limitations_is_not_a_clean_result() {
    // #5497: nothing ranks, but the withheld seams are named, not dropped.
    let entries = [
        classified_in_owner(SeamGripClass::ActivationUnknown, "src/a.rs", "a::f", 1),
        classified_in_owner(SeamGripClass::Opaque, "src/b.rs", "b::g", 2),
    ];
    let artifacts = pilot_artifacts();
    let context = pilot_context(&artifacts);

    let json = render_pilot_summary_json(&entries, context);
    let value: serde_json::Value = serde_json::from_str(&json).unwrap_or_default();
    assert_eq!(value["actionable_seams_total"], 0, "{json}");
    assert_eq!(value["withheld_static_limitations_total"], 2, "{json}");
    assert_eq!(
        value["top_actionable_seams"],
        serde_json::json!([]),
        "{json}"
    );
    assert!(value["next"]["repair_command"].is_null(), "{json}");
    // No gap to snapshot or measure, so the JSON offers no follow-up pair.
    assert!(value["next"]["after_snapshot_command"].is_null(), "{json}");
    assert!(value["next"]["outcome_command"].is_null(), "{json}");

    let md = render_pilot_summary_md(&entries, context);
    assert!(
        md.contains("None ranked: 2 spots were withheld because ripr cannot tell from the code whether a test would notice a change there, so this is not a clean result. Inspect them in `target/ripr/pilot/repo-exposure.md`.\n"),
        "{md}"
    );
    assert!(!md.contains("No actionable seam was ranked"), "{md}");
    assert!(!md.contains("After adding one focused test"), "{md}");
    assert!(md.contains("Nothing to act on yet:"), "{md}");

    let terminal = render_pilot_terminal(&entries, context);
    assert!(
        terminal.contains("  none ranked: 2 spots were withheld"),
        "{terminal}"
    );
    assert!(
        !terminal.contains("none ranked by the default pilot policy"),
        "{terminal}"
    );
    assert!(
        !terminal.contains("Run after adding the focused test"),
        "{terminal}"
    );
    assert!(terminal.contains("Nothing to act on yet:"), "{terminal}");

    // With nothing withheld, the empty ranking keeps its old wording.
    let md = render_pilot_summary_md(&[], context);
    assert!(
        md.contains("No actionable seam was ranked by the default pilot policy."),
        "{md}"
    );
    assert!(!md.contains("Withheld"), "{md}");
    // #8766: with nothing ranked there is no focused test to run "after
    // adding", so the terminal screen prints no snapshot/outcome commands.
    let terminal = render_pilot_terminal(&[], context);
    assert!(
        !terminal.contains("Run after adding the focused test")
            && !terminal.contains("ripr outcome")
            && terminal.contains("No gap was found"),
        "{terminal}"
    );

    // A seam limit cut seams pilot never classified: they may hold gaps, so
    // the withheld count is a lower bound and "Nothing to act on yet" would claim an
    // absence the run did not establish.
    let limit = crate::analysis::SeamLimitInfo {
        analyzed: 2,
        total: 9,
        source: crate::analysis::SeamLimitSource::Default,
    };
    let mut limited = pilot_context(&artifacts);
    limited.seam_limit = Some(&limit);
    let expected_next = "No gap ranked among the 2 spots pilot checked, but its limit left 7 of 9 spots unchecked and they may hold gaps: raise or remove RIPR_PILOT_SEAM_BUDGET and RIPR_REPO_EXPOSURE_SEAM_LIMIT, then rerun pilot.";
    let md = render_pilot_summary_md(&entries, limited);
    assert!(
        md.contains("None ranked: at least 2 spots were withheld"),
        "{md}"
    );
    assert!(md.contains("- Withheld: at least 2 spots ("), "{md}");
    assert!(md.contains(expected_next), "{md}");
    assert!(!md.contains("Nothing to act on yet:"), "{md}");
    let terminal = render_pilot_terminal(&entries, limited);
    assert!(
        terminal.contains("  limit reached: checked 2 of 9 spots in the code\n"),
        "{terminal}"
    );
    assert!(
        terminal.contains("  withheld: at least 2 spots ("),
        "{terminal}"
    );
    assert!(terminal.contains(expected_next), "{terminal}");
    assert!(!terminal.contains("Nothing to act on yet:"), "{terminal}");
}

/// #9368: the terminal shows the top 1 seam; it must also disclose the
/// #9368: the terminal shows the top 1 seam; it must also disclose the
/// actionable total and where the full ranked list lives, so one unexplained
/// pick out of an undisclosed count does not read as arbitrariness.
#[test]
fn pilot_terminal_discloses_actionable_total_and_max_seams_escape() {
    use crate::domain::LanguageId;

    let entries = [
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/a.rs", "a::f", 1),
        classified_in_owner(SeamGripClass::Ungripped, "src/b.rs", "b::g", 2),
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/c.rs", "c::h", 3),
    ];
    let artifacts = pilot_artifacts();
    let context = pilot_context(&artifacts);
    let ranked =
        "the ranked list is in target/ripr/pilot/pilot-summary.md; --max-seams N lists more there";

    let terminal = render_pilot_terminal(&entries, context);
    assert!(
        terminal.contains(&format!("  3 gaps to fix in the whole repo (`ripr check` counts only your change); showing the top 1 ({ranked})\n")),
        "{terminal}"
    );

    // A seam limit cut the classified seams, so the total is a lower bound,
    // mirroring the JSON summary's predicate (#6739).
    let limit = crate::analysis::SeamLimitInfo {
        analyzed: 2,
        total: 9,
        source: crate::analysis::SeamLimitSource::Configured,
    };
    let limited = PilotSummaryContext {
        config: None,
        seam_limit: Some(&limit),
        repo_exposure_byte_bound: None,
        inventory_evidence_limitations: &[],
        ..pilot_context(&artifacts)
    };
    let terminal = render_pilot_terminal(&entries, limited);
    assert!(
        terminal.contains(&format!(
            "  at least 3 gaps to fix in the whole repo (`ripr check` counts only your change); showing the top 1 ({ranked})\n"
        )),
        "{terminal}"
    );

    // Declined Rust files also under-credit the run, so the total stays a
    // lower bound without a seam limit.
    let declined = vec![crate::analysis::DeclinedRustFile {
        path: PathBuf::from("src/deep.rs"),
        reason: "static limit rust_nesting_budget".to_string(),
    }];
    let routes =
        PilotLanguageRoutes::from_discovered(Path::new("."), true, &[LanguageId::Rust], false, &[])
            .with_declined_rust_files(declined);
    let declined_context = PilotSummaryContext {
        config: None,
        language_routes: Some(&routes),
        ..pilot_context(&artifacts)
    };
    let terminal = render_pilot_terminal(&entries, declined_context);
    assert!(
        terminal.contains("  at least 3 gaps to fix in the whole repo (`ripr check` counts only your change); showing the top 1"),
        "{terminal}"
    );

    // A single actionable seam needs no pointer.
    let single = [classified_in_owner(
        SeamGripClass::WeaklyGripped,
        "src/a.rs",
        "a::f",
        1,
    )];
    let terminal = render_pilot_terminal(&single, context);
    assert!(
        terminal.contains("  1 gap to fix; showing it\n"),
        "{terminal}"
    );
    assert!(
        !terminal.contains("--max-seams N lists more there"),
        "{terminal}"
    );
}

#[test]
fn pilot_summary_json_contains_config_state_artifacts_and_next_commands() {
    let entry = classified_with(
        SeamGripClass::WeaklyGripped,
        "src/pricing.rs",
        88,
        vec![missing()],
        vec![related_test()],
    );
    let artifacts = PilotArtifacts {
        repo_exposure_json: PathBuf::from("target/ripr/pilot/repo-exposure.json"),
        repo_exposure_md: PathBuf::from("target/ripr/pilot/repo-exposure.md"),
        agent_seam_packets_json: PathBuf::from("target/ripr/pilot/agent-seam-packets.json"),
        pilot_summary_json: PathBuf::from("target/ripr/pilot/pilot-summary.json"),
        pilot_summary_md: PathBuf::from("target/ripr/pilot/pilot-summary.md"),
    };
    let context = PilotSummaryContext {
        config: None,
        root: Path::new("."),
        mode: &Mode::Draft,
        config_path: Some(Path::new("ripr.toml")),
        max_seams: 5,
        timeout_ms: 30_000,
        timeout_extension_ms: 0,
        artifacts: &artifacts,
        python_first_use: None,
        language_routes: None,
        current_change: None,
        seam_limit: None,
        repo_exposure_byte_bound: None,
        inventory_evidence_limitations: &[],
        requested_base: None,
        refused_starts: None,
    };

    let json = crate::testing::cwd_placeholder::project_cwd_text(&render_pilot_summary_json(
        &[entry],
        context,
    ));
    assert!(json.contains(r#""schema_version": "0.4""#));
    assert!(json.contains(r#""status": "complete""#));
    assert!(json.contains(r#""state": "loaded""#));
    assert!(json.contains(r#""top_actionable_seams""#));
    assert!(json.contains(r#""missing_discriminator""#));
    assert!(json.contains("ripr outcome --before <cwd>/target/ripr/pilot/repo-exposure.json"));
}

#[test]
fn pilot_summary_md_spells_out_first_screen_recommendation() {
    let entry = classified_with(
        SeamGripClass::WeaklyGripped,
        "src/pricing.rs",
        88,
        vec![missing()],
        vec![related_test()],
    );
    let artifacts = pilot_artifacts();
    let md = crate::testing::cwd_placeholder::project_cwd_text(&render_pilot_summary_md(
        &[entry],
        pilot_context(&artifacts),
    ));

    for needle in [
        "## What Was Inspected",
        "## Top Recommendation",
        "- Inspected seam:",
        "(weak, weakly_gripped)",
        " weak (`weakly_gripped`) src/pricing.rs:88 ",
        "- weak, weakly_gripped\n",
        "- Why it matters: missing discriminator: input that hits the boundary: amount >= discount_threshold",
        // #17340: the route's own missing evidence, not a generic placement example.
        "- Focused test: none that `ripr agent repair` can shape yet: it still needs a test assertion that pins the boundary value exactly; add one by hand",
        "Target seam:",
        "Target placement blocked:",
        "## Ranked Seams\n\nOrder: change-touched seams first, then seams ripr can start a repair for, then grip class, then one pick per owning function per round, then missing-discriminator evidence, related tests, and assertion readiness.\n\nNone of these seams can start a repair attempt (`ripr agent repair`); they are ranked for inspection by hand. Repair scope: `ripr agent repair --help`.",
        "## Next Commands",
        "No repair attempt is available for the top seam. Next, add a test for `pricing::discounted_total` in the crate that owns src/pricing.rs, then rerun repo exposure and compare the snapshots:",
        "ripr outcome --before <cwd>/target/ripr/pilot/repo-exposure.json",
    ] {
        assert!(md.contains(needle), "missing markdown needle: {needle}");
    }
    // #4216 row 3: a list with no repair start is not headed "actionable",
    // and the producer's route-readiness jargon stays in the JSON packets.
    assert!(!md.contains("## Ranked Actionable Seams"), "{md}");
    assert!(
        !md.contains("- Focused test: not applicable (route limited"),
        "{md}"
    );
}

#[test]
fn pilot_human_output_labels_seams_exploratory_not_ranked_by_mutant_yield() {
    // Published pilot precision (docs/PUBLIC_PROOF.md: 8.3% top-5, 5.9%
    // top-10 against a >=60% bar) does not support presenting these picks
    // as recommendations ranked by expected mutant yield. Human output
    // must carry the exploratory label; structured output must not change.
    let weak = classified_with(
        SeamGripClass::WeaklyGripped,
        "src/pricing.rs",
        88,
        vec![missing()],
        vec![related_test()],
    );
    let ungripped = classified_with(
        SeamGripClass::Ungripped,
        "src/other.rs",
        10,
        Vec::new(),
        Vec::new(),
    );
    let entries = [ungripped, weak];
    let artifacts = pilot_artifacts();

    let md = render_pilot_summary_md(&entries, pilot_context(&artifacts));
    // #9368 item 3: the mechanism leads, the precision limit follows.
    assert!(
        md.contains("Order: change-touched seams first, then seams ripr can start a repair for, then grip class"),
        "{md}"
    );
    assert!(
        md.contains("Static evidence, not measured fault yield"),
        "{md}"
    );
    // The label sits with the list it describes, not only in a header.
    let ranked = md.find("## Ranked").map_or("", |start| &md[start..]);
    assert!(
        ranked.contains(
            "Order: change-touched seams first, then seams ripr can start a repair for, then grip class, then one pick per owning function per round"
        ),
        "{md}"
    );

    // The screen states the same limit in plain words (#10694).
    let terminal = render_pilot_terminal(&entries, pilot_context(&artifacts));
    assert!(terminal.contains("Picked first because "), "{terminal}");
    assert!(
        terminal.contains("This is a reading of the code, not a measured result"),
        "{terminal}"
    );
    for jargon in [
        "Order: change-touched",
        "grip class",
        "fault yield",
        "actionable seams",
        "inspected seam",
    ] {
        assert!(!terminal.contains(jargon), "{jargon}: {terminal}");
    }

    // Ordering is unchanged (label-only): the existing static-evidence
    // order still puts the weakly gripped seam first, in every surface.
    let ranked = top_actionable_seams(&entries, 5, None, None);
    assert_eq!(ranked[0].class, SeamGripClass::WeaklyGripped);
    assert_eq!(ranked[1].class, SeamGripClass::Ungripped);

    // Control: JSON carries no exploratory label and keeps the same seam
    // order as the human list, so structured consumers are byte-stable
    // apart from pre-existing fields (pinned by the JSON assertions in
    // `pilot_summary_json_*` and verified byte-identical against
    // origin/main for this fixture in the PR body).
    let json = render_pilot_summary_json(&entries, pilot_context(&artifacts));
    assert!(!json.contains("Exploratory"), "{json}");
    assert!(!json.contains("mutant yield"), "{json}");
    let weak_at = json.find("src/pricing.rs").unwrap_or(usize::MAX);
    let ungripped_at = json.find("src/other.rs").unwrap_or(usize::MAX);
    assert!(weak_at < ungripped_at, "{json}");
    let md_weak_at = md.find("src/pricing.rs").unwrap_or(usize::MAX);
    let md_ungripped_at = md.rfind("src/other.rs").unwrap_or(usize::MAX);
    assert!(
        md_weak_at != usize::MAX && md_ungripped_at != usize::MAX,
        "{md}"
    );
}

/// The bash fence content is pinned byte-for-byte: adding the PowerShell
/// variant must never reshape the form existing consumers copy today (#2628).
#[test]
fn pilot_summary_md_pairs_bash_next_commands_with_powershell_variants() -> Result<(), String> {
    let entry = classified_with(
        SeamGripClass::WeaklyGripped,
        "src/pricing.rs",
        88,
        vec![missing()],
        vec![related_test()],
    );
    let artifacts = pilot_artifacts();
    let md = render_pilot_summary_md(&[entry], pilot_context(&artifacts));
    let cwd = crate::agent::loop_commands::bound_root(".");

    // Issue #3872: the after-snapshot redirect anchors at the resolved --root,
    // so both presented forms build from the same builder output the pilot
    // renderer uses (the anchor math itself is pinned in loop_commands tests).
    let after_snapshot = check_repo_exposure_command(
        &crate::agent::loop_commands::bound_root("."),
        "draft",
        "target/ripr/pilot/after.repo-exposure.json",
    );
    let bash_block = format!(
        "```bash\n{after_snapshot}\nripr outcome --before {cwd}/target/ripr/pilot/repo-exposure.json --after {cwd}/target/ripr/pilot/after.repo-exposure.json\n```"
    );
    assert!(
        md.contains(bash_block.as_str()),
        "bash next-commands block drifted:\n{md}"
    );
    // The default pilot path is unquoted in the bash form; PowerShell parses
    // method-call arguments in expression mode, so the WriteAllText target must
    // arrive as a quoted literal (PR #3617 review), and the write is guarded by
    // $LASTEXITCODE with the status propagated so a failed run cannot publish
    // the artifact (PR #3625 review, codex P1).
    let powershell_snapshot = powershell_command(&after_snapshot)
        .ok_or_else(|| "redirect commands gain a powershell variant".to_string())?;
    assert!(
        md.contains(powershell_snapshot.as_str()),
        "powershell after-snapshot translation missing:\n{md}"
    );
    // Disclosure precedes the first copyable command, mirroring the landed
    // agent_workflow ordering, and states the host shell boundary (#7729:
    // cmd.exe unsupported off Windows; the Windows console named on it).
    let boundary = if cfg!(windows) {
        "Windows console"
    } else {
        "cmd.exe is not supported"
    };
    let disclosure = md
        .find(boundary)
        .ok_or_else(|| format!("pilot markdown must state the host shell boundary: {md}"))?;
    let first_fence = md
        .find("```bash")
        .ok_or_else(|| format!("pilot markdown must fence the bash commands: {md}"))?;
    assert!(
        disclosure < first_fence,
        "shell disclosure at {disclosure} must precede the first command fence at {first_fence}"
    );
    // The redirect-free outcome command translates to itself in PowerShell, so
    // the variant fence still carries a runnable second command.
    let powershell_block = md
        .find("```powershell\n")
        .map(|start| &md[start..])
        .ok_or_else(|| format!("pilot markdown must fence the powershell commands: {md}"))?;
    assert!(
        powershell_block.contains(
            &format!("ripr outcome --before {cwd}/target/ripr/pilot/repo-exposure.json --after {cwd}/target/ripr/pilot/after.repo-exposure.json")
        ),
        "powershell outcome command missing:\n{powershell_block}"
    );
    Ok(())
}

/// #10694 review: the plain "why" keeps the observed-evidence qualification
/// and the producer's reason instead of claiming no test covers the value.
#[test]
fn pilot_terminal_why_line_keeps_the_observed_evidence_qualification() {
    let entry = classified_with(
        SeamGripClass::WeaklyGripped,
        "src/pricing.rs",
        88,
        vec![missing()],
        vec![related_test()],
    );
    let reason = entry.evidence.missing_discriminators[0].reason.clone();
    let artifacts = pilot_artifacts();
    let terminal = render_pilot_terminal(&[entry], pilot_context(&artifacts));
    assert!(
        terminal.contains("why it matters: the tests we looked at do not check "),
        "{terminal}"
    );
    assert!(terminal.contains(&reason), "{terminal}");
    assert!(!terminal.contains("no test covers"), "{terminal}");
}

/// #10694 review: with a seam limit and nothing ranked, the terminal keeps
/// the unchecked-count limitation instead of "no gap, nothing to add".
#[test]
fn pilot_terminal_keeps_unchecked_count_guidance_when_limit_cut_an_empty_ranking() {
    let entries = [
        classified_in_owner(SeamGripClass::StronglyGripped, "src/a.rs", "a::f", 1),
        classified_in_owner(SeamGripClass::StronglyGripped, "src/b.rs", "b::g", 2),
    ];
    let artifacts = pilot_artifacts();
    let limit = crate::analysis::SeamLimitInfo {
        analyzed: 2,
        total: 9,
        source: crate::analysis::SeamLimitSource::Configured,
    };
    let limited = PilotSummaryContext {
        config: None,
        seam_limit: Some(&limit),
        repo_exposure_byte_bound: None,
        inventory_evidence_limitations: &[],
        ..pilot_context(&artifacts)
    };
    let terminal = render_pilot_terminal(&entries, limited);
    assert!(
        terminal.contains("7 of 9 were not checked and may hold gaps"),
        "{terminal}"
    );
    assert!(
        terminal.contains("RIPR_REPO_EXPOSURE_SEAM_LIMIT"),
        "{terminal}"
    );
    assert!(
        !terminal.contains("so there is no test to add"),
        "{terminal}"
    );
    let unlimited = render_pilot_terminal(&entries, pilot_context(&artifacts));
    assert!(
        unlimited.contains("so there is no test to add"),
        "{unlimited}"
    );
}

/// #16534: with zero actionable seams the Markdown Next Commands names no
/// focused test to add and prints no snapshot pair, matching the terminal;
/// a seam limit keeps its unchecked-count guidance, and a ranked gap keeps
/// the focused-test preamble with its comparison commands.
#[test]
fn pilot_markdown_next_commands_prescribe_no_edit_when_nothing_ranked() {
    let gripped = [
        classified_in_owner(SeamGripClass::StronglyGripped, "src/a.rs", "a::f", 1),
        classified_in_owner(SeamGripClass::StronglyGripped, "src/b.rs", "b::g", 2),
    ];
    let artifacts = pilot_artifacts();

    let clean = render_pilot_summary_md(&gripped, pilot_context(&artifacts));
    assert!(
        clean.contains("No gap was found, so there is no test to add;"),
        "{clean}"
    );
    assert!(!clean.contains("After adding one focused test"), "{clean}");
    assert!(!clean.contains("```bash"), "{clean}");

    let limit = crate::analysis::SeamLimitInfo {
        analyzed: 2,
        total: 9,
        source: crate::analysis::SeamLimitSource::Configured,
    };
    let limited = PilotSummaryContext {
        config: None,
        seam_limit: Some(&limit),
        repo_exposure_byte_bound: None,
        inventory_evidence_limitations: &[],
        ..pilot_context(&artifacts)
    };
    let capped = render_pilot_summary_md(&gripped, limited);
    assert!(
        capped.contains("7 of 9 were not checked and may hold gaps"),
        "{capped}"
    );
    assert!(
        !capped.contains("After adding one focused test"),
        "{capped}"
    );
    assert!(!capped.contains("so there is no test to add"), "{capped}");

    let gap = [classified_in_owner(
        SeamGripClass::Ungripped,
        "src/a.rs",
        "a::f",
        1,
    )];
    let ranked = render_pilot_summary_md(&gap, pilot_context(&artifacts));
    assert!(!ranked.contains("so there is no test to add"), "{ranked}");
    assert!(ranked.contains("```bash"), "{ranked}");
}

/// #10694 review: declined Rust files keep the limited-result closing line.
#[test]
fn pilot_terminal_qualifies_empty_ranking_when_rust_files_were_declined() {
    use crate::domain::LanguageId;
    let artifacts = pilot_artifacts();
    let declined = vec![crate::analysis::DeclinedRustFile {
        path: PathBuf::from("src/deep.rs"),
        reason: "static limit rust_nesting_budget".to_string(),
    }];
    let routes =
        PilotLanguageRoutes::from_discovered(Path::new("."), true, &[LanguageId::Rust], false, &[])
            .with_declined_rust_files(declined);
    let context = PilotSummaryContext {
        config: None,
        language_routes: Some(&routes),
        ..pilot_context(&artifacts)
    };
    let terminal = render_pilot_terminal(&[], context);
    assert!(
        terminal.contains("were not checked and may hold gaps"),
        "{terminal}"
    );
    assert!(
        !terminal.contains("so there is no test to add"),
        "{terminal}"
    );
}

/// #10694 review: the routed-language lines never claim "no gaps" about Rust
/// code a limit or a parse decline left unchecked.
#[test]
fn pilot_route_lines_say_no_gaps_only_about_the_rust_code_it_checked() {
    use crate::domain::LanguageId;
    let artifacts = pilot_artifacts();
    let files = discovered_files(&[(LanguageId::Python, "src/pricing.py")]);
    let declined = vec![crate::analysis::DeclinedRustFile {
        path: PathBuf::from("src/deep.rs"),
        reason: "static limit rust_nesting_budget".to_string(),
    }];
    let routes = PilotLanguageRoutes::from_discovered(
        Path::new("."),
        false,
        &[LanguageId::Python],
        false,
        &files,
    )
    .with_declined_rust_files(declined);
    let limit = crate::analysis::SeamLimitInfo {
        analyzed: 2,
        total: 9,
        source: crate::analysis::SeamLimitSource::Configured,
    };
    let context = PilotSummaryContext {
        config: None,
        language_routes: Some(&routes),
        seam_limit: Some(&limit),
        repo_exposure_byte_bound: None,
        inventory_evidence_limitations: &[],
        ..pilot_context(&artifacts)
    };
    let terminal = render_pilot_terminal(&[], context);
    assert!(
        terminal.contains("limit reached: checked 2 of 9 spots"),
        "{terminal}"
    );
    assert!(
        terminal.contains("Rust files declined by a parse limit"),
        "{terminal}"
    );
    assert!(
        terminal.contains("found no gaps in the Rust code it checked"),
        "{terminal}"
    );
    assert!(!terminal.contains("found no gaps here"), "{terminal}");
}

#[test]
fn pilot_terminal_prints_top_test_and_follow_up_commands() {
    let entry = classified_with(
        SeamGripClass::WeaklyGripped,
        "src/pricing.rs",
        88,
        vec![missing()],
        vec![related_test()],
    );
    let seam_id = entry.seam.id().as_str().to_string();
    let artifacts = pilot_artifacts();
    let terminal = crate::testing::cwd_placeholder::project_cwd_text(&render_pilot_terminal(
        &[entry],
        pilot_context(&artifacts),
    ));

    for needle in [
        "Inspected:",
        "root: .",
        "mode: draft",
        "config: loaded ripr.toml",
        "Top recommendation:",
        "gap ",
        "why it matters: the tests we looked at do not check input that hits the boundary: amount >= discount_threshold (",
        "test to add: none that ripr can shape yet: it still needs a test assertion that pins the boundary value exactly; add one by hand",
        "Full report (Markdown):",
        "target/ripr/pilot/pilot-summary.md",
        "Machine-readable (JSON):",
        "target/ripr/pilot/pilot-summary.json (scope and counts)",
        "target/ripr/pilot/agent-seam-packets.json (ranked seam handoff)",
        "Next, by hand: add a test for `pricing::discounted_total` in the crate that owns src/pricing.rs, then compare against this run:",
        "ripr outcome --before <cwd>/target/ripr/pilot/repo-exposure.json",
    ] {
        assert!(
            terminal.contains(needle),
            "missing terminal needle: {needle}"
        );
    }
    assert!(!terminal.contains("not_applicable"), "{terminal}");
    // Issue #3872: the after-snapshot redirect anchors at the resolved --root.
    let after_snapshot = check_repo_exposure_command(
        &crate::agent::loop_commands::bound_root("."),
        "draft",
        "target/ripr/pilot/after.repo-exposure.json",
    );
    assert!(
        terminal
            .contains(crate::testing::cwd_placeholder::project_cwd_text(&after_snapshot).as_str()),
        "missing anchored after-snapshot needle:\n{terminal}"
    );
    // A route-limited seam keeps the snapshot comparison: the repair
    // transaction has no target here (#3906).
    assert!(!terminal.contains("Next, in order:"), "{terminal}");
    // #4216 row 3: no producer jargon and no wait on "producer evidence" the
    // user cannot supply; the next step is a test the user writes.
    assert!(!terminal.contains("route limited"), "{terminal}");
    assert!(!terminal.contains("producer"), "{terminal}");
    assert!(!terminal.contains("ripr pilot"), "{terminal}");

    // The id leads the line, so the next documented step
    // (`ripr agent repair --seam-id <id>`) is reachable from the screen alone.
    assert!(
        terminal.contains(&format!(
            "gap {seam_id}: src/pricing.rs:88 pricing::discounted_total (comparison; tests only loosely check this)"
        )),
        "the terminal seam line must lead with the seam id:\n{terminal}"
    );

    // This seam's repair route is limited, so the paste-ready repair command
    // must not appear: the id is what the user needs here, not a transaction
    // against a target the route does not have. The applicable-route half of
    // this contract is proved end to end by
    // `pilot_writes_default_packet_outputs_for_boundary_gap_fixture`.
    assert!(
        !terminal.contains("repair this gap:"),
        "a route-limited seam must not be offered a repair transaction:\n{terminal}"
    );
}

/// #8696: the loaded config path arrives canonicalized (#7652), which on
/// Windows carries the verbatim `\\?\` prefix. Both pilot human surfaces must
/// render the plain spelling, matching the check header and doctor lines —
/// the terminal line is what a new user reads, and the markdown line is what
/// review links keep.
#[cfg(windows)]
#[test]
fn pilot_human_surfaces_strip_verbatim_config_prefix_natively_on_windows() {
    // `check-local-context` forbids drive-letter path literals, so the
    // Windows shapes are assembled from parts.
    let drive = "F:";
    let verbatim = format!(r"\\?\{drive}\tmp\demo\ripr.toml");
    let artifacts = pilot_artifacts();
    let mut context = pilot_context(&artifacts);
    context.config_path = Some(Path::new(&verbatim));

    let terminal = render_pilot_terminal(&[], context);
    assert!(
        terminal.contains(&format!("  config: loaded {drive}/tmp/demo/ripr.toml")),
        "terminal must render the plain config spelling:\n{terminal}"
    );
    assert!(!terminal.contains("/?/"), "{terminal}");

    let md = render_pilot_summary_md(&[], context);
    assert!(
        md.contains(&format!("- Config: loaded `{drive}/tmp/demo/ripr.toml`")),
        "markdown must render the plain config spelling:\n{md}"
    );
    assert!(!md.contains("/?/"), "{md}");

    // The timed-out pilot uses its own renderers; they carry the same rule
    // so a partial run does not resurrect the raw prefix.
    let timeout_terminal = render_pilot_timeout_terminal(context);
    assert!(
        timeout_terminal.contains(&format!("  loaded: {drive}/tmp/demo/ripr.toml")),
        "timeout terminal must render the plain config spelling:\n{timeout_terminal}"
    );
    assert!(!timeout_terminal.contains("/?/"), "{timeout_terminal}");
    let timeout_md = render_pilot_timeout_summary_md(context);
    assert!(
        timeout_md.contains(&format!("- Config: loaded `{drive}/tmp/demo/ripr.toml`")),
        "timeout markdown must render the plain config spelling:\n{timeout_md}"
    );
    assert!(!timeout_md.contains("/?/"), "{timeout_md}");
}

/// The Unix-native counterpart of the #8696 control: a verbatim-looking
/// spelling is an ordinary relative filename there, so the human-path owner
/// keeps it byte-for-byte and the pilot line carries the spelling as given.
#[cfg(unix)]
#[test]
fn pilot_human_surfaces_keep_verbatim_looking_config_spelling_natively_on_unix() {
    let drive = "F:";
    let verbatim = format!(r"\\?\{drive}\tmp\demo\ripr.toml");
    let artifacts = pilot_artifacts();
    let mut context = pilot_context(&artifacts);
    context.config_path = Some(Path::new(&verbatim));

    let terminal = render_pilot_terminal(&[], context);
    assert!(
        terminal.contains(&format!("  config: loaded {verbatim}")),
        "unix keeps the verbatim-looking filename spelling:\n{terminal}"
    );
    let md = render_pilot_summary_md(&[], context);
    assert!(
        md.contains(&format!("- Config: loaded `{verbatim}`")),
        "unix keeps the verbatim-looking filename spelling:\n{md}"
    );
    let timeout_terminal = render_pilot_timeout_terminal(context);
    assert!(
        timeout_terminal.contains(&format!("  loaded: {verbatim}")),
        "unix keeps the verbatim-looking filename spelling:\n{timeout_terminal}"
    );
    let timeout_md = render_pilot_timeout_summary_md(context);
    assert!(
        timeout_md.contains(&format!("- Config: loaded `{verbatim}`")),
        "unix keeps the verbatim-looking filename spelling:\n{timeout_md}"
    );
}

#[test]
fn timeout_summary_json_is_partial_and_points_to_retry() {
    let artifacts = PilotArtifacts {
        repo_exposure_json: PathBuf::from("target/ripr/pilot/repo-exposure.json"),
        repo_exposure_md: PathBuf::from("target/ripr/pilot/repo-exposure.md"),
        agent_seam_packets_json: PathBuf::from("target/ripr/pilot/agent-seam-packets.json"),
        pilot_summary_json: PathBuf::from("target/ripr/pilot/pilot-summary.json"),
        pilot_summary_md: PathBuf::from("target/ripr/pilot/pilot-summary.md"),
    };
    let context = PilotSummaryContext {
        config: None,
        root: Path::new("."),
        mode: &Mode::Draft,
        config_path: None,
        max_seams: 5,
        timeout_ms: 1,
        timeout_extension_ms: 0,
        artifacts: &artifacts,
        python_first_use: None,
        language_routes: None,
        current_change: None,
        seam_limit: None,
        repo_exposure_byte_bound: None,
        inventory_evidence_limitations: &[],
        requested_base: None,
        refused_starts: None,
    };

    let json = render_pilot_timeout_summary_json(context);
    assert!(json.contains(r#""schema_version": "0.4""#));
    assert!(json.contains(r#""status": "partial""#));
    assert!(json.contains(r#""reason": "timeout""#));
    assert!(json.contains(r#""actionable_seams_total": null"#));
    assert!(
        json.contains(
            "\"outputs_written\": [\n    \"pilot_summary_json\",\n    \"pilot_summary_md\"\n  ]"
        ),
        "timeout JSON must not vouch that unwritten siblings were produced:\n{json}"
    );
    assert!(
        json.contains("\"repo_exposure_json\":"),
        "outputs stays the packet path map; removal, not omitting keys, is the #7425 fix:\n{json}"
    );
    assert!(json.contains(&format!(
        "ripr pilot --root {0} --out {0}/target/ripr/pilot --mode draft",
        crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root("."))
    )));
    assert!(json.contains("--timeout-ms 120000"));
}

/// #11205: the CI step summary names a pilot deadline from exactly these
/// producer fields (`status`, `reason`, numeric `timeout_ms`); renaming one
/// here must fail this test instead of silently silencing that notice.
#[test]
fn timeout_summary_json_carries_the_fields_the_ci_summary_reads() -> Result<(), String> {
    let artifacts = pilot_artifacts();
    let json = render_pilot_timeout_summary_json(pilot_context(&artifacts));
    let value: serde_json::Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    assert_eq!(value["status"], "partial");
    assert_eq!(value["reason"], "timeout");
    assert!(value["timeout_ms"].as_u64().is_some(), "{json}");
    Ok(())
}

#[test]
fn timeout_summary_json_records_loaded_config_path() {
    let artifacts = pilot_artifacts();
    let json = render_pilot_timeout_summary_json(pilot_context(&artifacts));
    assert!(
        json.contains(r#""config": {"state": "loaded", "path": "ripr.toml"}"#),
        "expected loaded-config path in timeout JSON, got:\n{json}"
    );
}

fn pilot_context_without_config<'a>(artifacts: &'a PilotArtifacts) -> PilotSummaryContext<'a> {
    PilotSummaryContext {
        config: None,
        root: Path::new("."),
        mode: &Mode::Draft,
        config_path: None,
        max_seams: 5,
        timeout_ms: 30_000,
        timeout_extension_ms: 0,
        artifacts,
        python_first_use: None,
        language_routes: None,
        current_change: None,
        seam_limit: None,
        repo_exposure_byte_bound: None,
        inventory_evidence_limitations: &[],
        requested_base: None,
        refused_starts: None,
    }
}

#[test]
fn timeout_summary_md_explains_partial_status_and_retry_command() {
    let artifacts = pilot_artifacts();
    let md = crate::testing::cwd_placeholder::project_cwd_text(&render_pilot_timeout_summary_md(
        pilot_context(&artifacts),
    ));

    for needle in [
        "# RIPR Pilot Summary",
        "## Scope",
        "- Status: `partial`",
        "- Reason: analysis timed out after 30000 ms",
        "- Config: loaded `ripr.toml`",
        "## Outputs",
        "Analysis did not finish within the pilot budget",
        "This directory does not keep leftover `repo-exposure.json`",
        "- Pilot summary JSON: `target/ripr/pilot/pilot-summary.json`",
        "## Next Command",
        "ripr pilot --root <cwd> --out <cwd>/target/ripr/pilot --mode draft",
        "--timeout-ms 120000",
    ] {
        assert!(md.contains(needle), "missing timeout-md needle: {needle}");
    }
}

/// The retry command carries no redirect and no quoting, so it runs unchanged
/// in PowerShell: the bash form stays byte-identical and no identical
/// PowerShell block repeats it (#2628, F60-12).
#[test]
fn timeout_summary_md_pairs_bash_retry_with_powershell_variant() -> Result<(), String> {
    let artifacts = pilot_artifacts();
    let md = render_pilot_timeout_summary_md(pilot_context(&artifacts));

    let retry = format!(
        "ripr pilot --root {0} --out {0}/target/ripr/pilot --mode draft --max-seams 5 --timeout-ms 120000",
        crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root("."))
    );
    assert!(
        md.contains(&format!("```bash\n{retry}\n```")),
        "bash retry block drifted:\n{md}"
    );
    assert!(
        !md.contains("```powershell"),
        "an unchanged retry must not repeat as a PowerShell block:\n{md}"
    );
    let boundary = if cfg!(windows) {
        "Windows console"
    } else {
        "cmd.exe is not supported"
    };
    let disclosure = md.find(boundary).ok_or_else(|| {
        format!("pilot timeout markdown must state the host shell boundary: {md}")
    })?;
    let first_fence = md
        .find("```bash")
        .ok_or_else(|| format!("pilot timeout markdown must fence the bash command: {md}"))?;
    assert!(
        disclosure < first_fence,
        "shell disclosure at {disclosure} must precede the first command fence at {first_fence}"
    );
    Ok(())
}

#[test]
fn timeout_summary_md_reports_missing_config_branch_when_no_config_loaded() {
    let artifacts = pilot_artifacts();
    let md = render_pilot_timeout_summary_md(pilot_context_without_config(&artifacts));
    assert!(
        md.contains("- Config: missing; using built-in defaults"),
        "expected missing-config line in timeout markdown, got:\n{md}"
    );
}

#[test]
fn timeout_terminal_lists_written_files_and_retry_command() {
    let artifacts = pilot_artifacts();
    let terminal = crate::testing::cwd_placeholder::project_cwd_text(
        &render_pilot_timeout_terminal(pilot_context(&artifacts)),
    );

    for needle in [
        "RIPR pilot partial.",
        "Reason:",
        "analysis timed out after 30000 ms",
        "Config:",
        "loaded: ripr.toml",
        "Written:",
        "target/ripr/pilot/pilot-summary.json",
        "target/ripr/pilot/pilot-summary.md",
        "This packet directory does not keep leftover repo-exposure or seam-packet files from an earlier run.",
        "Next:",
        "ripr pilot --root <cwd> --out <cwd>/target/ripr/pilot --mode draft",
    ] {
        assert!(
            terminal.contains(needle),
            "missing timeout-terminal needle: {needle}"
        );
    }
}

#[test]
fn timeout_terminal_reports_missing_config_branch_when_no_config_loaded() {
    let artifacts = pilot_artifacts();
    let terminal = render_pilot_timeout_terminal(pilot_context_without_config(&artifacts));
    assert!(
        terminal.contains("missing: using built-in defaults"),
        "expected missing-config line in timeout terminal, got:\n{terminal}"
    );
}

#[test]
fn suggested_retry_timeout_ms_floors_doubles_caps_and_never_shrinks() {
    // Literals are independent of the production constants so a wrong
    // *4, a cap without the spent floor, or a floor that drops the 120s
    // minimum still fails (#5443, #7427).
    assert_eq!(super::commands::suggested_retry_timeout_ms(1), 120_000);
    assert_eq!(super::commands::suggested_retry_timeout_ms(30_000), 120_000);
    assert_eq!(
        super::commands::suggested_retry_timeout_ms(120_000),
        240_000
    );
    assert_eq!(
        super::commands::suggested_retry_timeout_ms(150_000),
        300_000
    );
    assert_eq!(
        super::commands::suggested_retry_timeout_ms(270_000),
        300_000
    );
    assert_eq!(
        super::commands::suggested_retry_timeout_ms(400_000),
        400_000
    );
}

#[test]
fn complete_summary_discloses_an_automatic_timeout_extension() -> Result<(), String> {
    let artifacts = pilot_artifacts();
    let entries = [];
    let extended = PilotSummaryContext {
        timeout_ms: 270_000,
        timeout_extension_ms: 240_000,
        ..pilot_context(&artifacts)
    };
    let terminal = render_pilot_terminal(&entries, extended);
    let md = render_pilot_summary_md(&entries, extended);
    let json = render_pilot_summary_json(&entries, extended);
    let label = "270000 ms (30000 default + 240000 automatic extension)";
    assert!(
        terminal.contains(&format!("  timeout: {label}\n")),
        "{terminal}"
    );
    assert!(md.contains(&format!("- Timeout: {label}\n")), "{md}");
    let parsed: serde_json::Value = serde_json::from_str(&json)
        .map_err(|err| format!("complete pilot JSON must parse: {err}\n{json}"))?;
    assert_eq!(parsed["timeout_ms"], 270_000);
    assert_eq!(parsed["timeout_extension_ms"], 240_000);

    let explicit = PilotSummaryContext {
        timeout_ms: 270_000,
        timeout_extension_ms: 0,
        ..pilot_context(&artifacts)
    };
    let explicit_md = render_pilot_summary_md(&entries, explicit);
    let explicit_json = render_pilot_summary_json(&entries, explicit);
    assert!(
        explicit_md.contains("- Timeout: 270000 ms\n"),
        "an explicit 270s budget keeps the plain control wording:\n{explicit_md}"
    );
    assert!(
        !explicit_json.contains("timeout_extension_ms"),
        "an explicit budget has no automatic extension to disclose:\n{explicit_json}"
    );
    Ok(())
}

#[test]
fn timeout_summary_after_default_extension_names_the_default_and_caps_retry() {
    let artifacts = pilot_artifacts();
    let context = PilotSummaryContext {
        config: None,
        timeout_ms: 270_000,
        timeout_extension_ms: 240_000,
        ..pilot_context(&artifacts)
    };
    let reason = "analysis timed out after 270000 ms total: 30000 default + 240000 automatic extension; pass --timeout-ms to set a hard budget";

    let json = render_pilot_timeout_summary_json(context);
    assert!(
        json.contains("\"timeout_ms\": 270000"),
        "JSON keeps the spent budget; the schema version is unchanged:\n{json}"
    );
    assert!(
        json.contains("--timeout-ms 300000"),
        "retry must be the interactive cap, not 4x spent:\n{json}"
    );
    assert!(
        !json.contains("1080000"),
        "default-plus-extension must not suggest 18 minutes:\n{json}"
    );

    let md = render_pilot_timeout_summary_md(context);
    assert!(
        md.contains(&format!("- Reason: {reason}")),
        "markdown must name the default and the extension separately:\n{md}"
    );
    assert!(md.contains("--timeout-ms 300000"), "{md}");
    assert!(!md.contains("1080000"), "{md}");
    assert!(
        md.contains("Rerun with a larger explicit budget:"),
        "300s is larger than the 270s spent budget:\n{md}"
    );
    assert!(
        md.contains("never smaller than the time already spent"),
        "capped retry must disclose the interactive bound:\n{md}"
    );

    let terminal = render_pilot_timeout_terminal(context);
    assert!(
        terminal.contains(reason),
        "terminal must name the default and the extension separately:\n{terminal}"
    );
    assert!(terminal.contains("--timeout-ms 300000"), "{terminal}");
    assert!(!terminal.contains("1080000"), "{terminal}");
    assert!(
        terminal.contains("never smaller than the time already spent"),
        "capped retry must disclose the interactive bound:\n{terminal}"
    );
}

#[test]
fn timeout_summary_explicit_270s_does_not_claim_an_automatic_extension() {
    // Discriminator: spent == default+extension must not imply the
    // extension sentence when the user set a hard `--timeout-ms 270000`.
    let artifacts = pilot_artifacts();
    let context = PilotSummaryContext {
        config: None,
        timeout_ms: 270_000,
        timeout_extension_ms: 0,
        ..pilot_context(&artifacts)
    };
    let md = render_pilot_timeout_summary_md(context);
    assert!(
        md.contains("- Reason: analysis timed out after 270000 ms\n"),
        "explicit 270s is a hard budget, not the default-plus-extension path:\n{md}"
    );
    assert!(!md.contains("automatic extension"), "{md}");
    assert!(md.contains("--timeout-ms 300000"), "{md}");
}

#[test]
fn timeout_summary_explicit_large_timeout_never_suggests_a_smaller_retry() {
    let artifacts = pilot_artifacts();
    let context = PilotSummaryContext {
        config: None,
        timeout_ms: 400_000,
        timeout_extension_ms: 0,
        ..pilot_context(&artifacts)
    };
    let json = render_pilot_timeout_summary_json(context);
    assert!(
        json.contains("--timeout-ms 400000"),
        "retry must not shrink below the time already spent:\n{json}"
    );
    assert!(
        !json.contains("--timeout-ms 300000"),
        "the interactive cap must not undercut a larger spent budget:\n{json}"
    );
    assert!(
        !json.contains("1600000"),
        "an already-large spent budget must not be multiplied by four:\n{json}"
    );

    let md = render_pilot_timeout_summary_md(context);
    assert!(
        md.contains("- Reason: analysis timed out after 400000 ms\n"),
        "{md}"
    );
    assert!(!md.contains("automatic extension"), "{md}");
    assert!(
        md.contains(
            "Rerun with an explicit --timeout-ms at least as large as the time already spent:"
        ),
        "a retry equal to spent must not promise a larger budget:\n{md}"
    );
    assert!(!md.contains("Rerun with a larger explicit budget:"), "{md}");
    assert!(
        md.contains("never smaller than the time already spent"),
        "a retry floored at spent must still disclose the bound:\n{md}"
    );
}

#[test]
fn timeout_summary_short_explicit_timeout_keeps_the_two_minute_floor() {
    let artifacts = pilot_artifacts();
    let md = render_pilot_timeout_summary_md(pilot_context(&artifacts));
    assert!(
        md.contains("- Reason: analysis timed out after 30000 ms\n"),
        "{md}"
    );
    assert!(md.contains("--timeout-ms 120000"), "{md}");
    assert!(!md.contains("automatic extension"), "{md}");
    assert!(
        !md.contains("never smaller than the time already spent"),
        "the 120s floor is not the interactive-cap disclosure:\n{md}"
    );
}

#[test]
fn pilot_summary_json_reports_missing_config_when_none_loaded() {
    let entry = classified_with(
        SeamGripClass::WeaklyGripped,
        "src/pricing.rs",
        88,
        vec![missing()],
        vec![related_test()],
    );
    let artifacts = pilot_artifacts();
    let json = render_pilot_summary_json(&[entry], pilot_context_without_config(&artifacts));
    assert!(
        json.contains(r#""state": "missing", "path": null"#),
        "expected missing-config JSON branch, got:\n{json}"
    );
}

#[test]
fn pilot_summary_md_reports_missing_config_when_none_loaded() {
    let entry = classified_with(
        SeamGripClass::WeaklyGripped,
        "src/pricing.rs",
        88,
        vec![missing()],
        vec![related_test()],
    );
    let artifacts = pilot_artifacts();
    let md = render_pilot_summary_md(&[entry], pilot_context_without_config(&artifacts));
    assert!(
        md.contains("- Config: missing; using built-in defaults"),
        "expected missing-config line in pilot markdown, got:\n{md}"
    );
}

#[test]
fn pilot_terminal_reports_missing_config_when_none_loaded() {
    let entry = classified_with(
        SeamGripClass::WeaklyGripped,
        "src/pricing.rs",
        88,
        vec![missing()],
        vec![related_test()],
    );
    let artifacts = pilot_artifacts();
    let terminal = render_pilot_terminal(&[entry], pilot_context_without_config(&artifacts));
    assert!(
        terminal.contains("config: missing, using built-in defaults"),
        "expected missing-config line in pilot terminal, got:\n{terminal}"
    );
}

#[test]
fn pilot_summary_renderers_omit_recommendation_when_no_actionable_seams() {
    let entries = [
        classified_with(
            SeamGripClass::StronglyGripped,
            "src/a.rs",
            10,
            Vec::new(),
            Vec::new(),
        ),
        classified_with(
            SeamGripClass::Intentional,
            "src/b.rs",
            20,
            Vec::new(),
            Vec::new(),
        ),
        classified_with(
            SeamGripClass::Suppressed,
            "src/c.rs",
            30,
            Vec::new(),
            Vec::new(),
        ),
    ];
    let artifacts = pilot_artifacts();

    let json = render_pilot_summary_json(&entries, pilot_context(&artifacts));
    assert!(
        json.contains(r#""actionable_seams_total": 0"#),
        "expected zero actionable seams in JSON, got:\n{json}"
    );
    assert!(
        json.contains(r#""top_actionable_seams": []"#),
        "expected empty top_actionable_seams array, got:\n{json}"
    );

    let md = render_pilot_summary_md(&entries, pilot_context(&artifacts));
    assert!(
        md.contains("No actionable seam was ranked by the default pilot policy."),
        "expected no-actionable-seam markdown line, got:\n{md}"
    );

    let terminal = render_pilot_terminal(&entries, pilot_context(&artifacts));
    assert!(
        terminal.contains("none ranked by the default pilot policy"),
        "expected no-recommendation terminal line, got:\n{terminal}"
    );
}

#[test]
fn pilot_summary_json_projects_python_first_use_repair_card() {
    let artifacts = pilot_artifacts();
    let python = python_first_use();
    let json = render_pilot_summary_json(&[], pilot_context_with_python(&artifacts, &python));

    for needle in [
        r#""python_first_use": {"#,
        r#""status": "ready""#,
        r#""language": "python""#,
        r#""language_status": "preview""#,
        r#""authority_boundary": "preview_advisory_only""#,
        r#""findings_total": 1"#,
        r#""repair_cards_total": 1"#,
        r#""top_repair_card": {"#,
        "gap:python:src/pricing.py:calculate_discount:predicate_boundary:predicate:amount>=threshold",
        r#""repair_action": "strengthen_existing_test""#,
        r#""changed_owner": "calculate_discount""#,
        r#""missing_discriminator": "amount == threshold""#,
        r#""suggested_test_file": "tests/test_pricing.py""#,
        r#""suggested_test_name": "test_calculate_discount_above_threshold""#,
        r#""verify_command": "pytest tests/test_pricing.py::test_calculate_discount_above_threshold""#,
        r#""receipt_status": "unavailable_until_python_gap_ledger""#,
        r#""receipt_guidance": "Save this `ripr check --format json` report, then run `ripr first-pr --check-output <check.json>` or `ripr reports gap-ledger --check-output <check.json>` to materialize a gap ledger with a concrete receipt command.""#,
        r#""deferred_features": ["outcome_receipts", "runtime_mutation_execution", "gate_authority", "generated_tests"]"#,
    ] {
        assert!(
            json.contains(needle),
            "missing Python JSON needle: {needle}"
        );
    }
}

#[test]
fn pilot_markdown_and_terminal_use_python_repair_card_when_no_seam_ranked() {
    let artifacts = pilot_artifacts();
    let python = python_first_use();
    let context = pilot_context_with_python(&artifacts, &python);
    let md = render_pilot_summary_md(&[], context);
    let terminal = render_pilot_terminal(&[], context);

    for needle in [
        "## Top Recommendation",
        "Top Python repairable gap",
        "Repair action: `strengthen_existing_test`",
        "Changed owner: `calculate_discount`",
        "Missing discriminator: `amount == threshold`",
        "Suggested test target: `test_calculate_discount_above_threshold` in `tests/test_pricing.py`",
        "Verify: `pytest tests/test_pricing.py::test_calculate_discount_above_threshold`",
        "Receipt status: `unavailable_until_python_gap_ledger`",
        "Receipt guidance: Save this `ripr check --format json` report, then run `ripr first-pr --check-output <check.json>` or `ripr reports gap-ledger --check-output <check.json>` to materialize a gap ledger with a concrete receipt command.",
        "## Python Preview First Use",
    ] {
        assert!(
            md.contains(needle),
            "missing Python markdown needle: {needle}"
        );
    }

    for needle in [
        "Top recommendation:",
        "language: python (preview)",
        "repair action: strengthen_existing_test",
        "changed owner: calculate_discount",
        "missing discriminator: amount == threshold",
        "recommended repair: strengthen test_calculate_discount_above_threshold in tests/test_pricing.py",
        "verify: pytest tests/test_pricing.py::test_calculate_discount_above_threshold",
        "receipt status: unavailable_until_python_gap_ledger",
        "receipt guidance: Save this `ripr check --format json` report, then run `ripr first-pr --check-output <check.json>` or `ripr reports gap-ledger --check-output <check.json>` to materialize a gap ledger with a concrete receipt command.",
        "Python preview:",
        "result: a Python repair is ready",
    ] {
        assert!(
            terminal.contains(needle),
            "missing Python terminal needle: {needle}"
        );
    }
    assert!(
        !terminal.contains("none ranked by the default pilot policy"),
        "Python repair card should replace the no-recommendation top line"
    );
}

#[test]
fn why_line_uses_static_discriminator_summary_when_no_missing_discriminator() {
    let seam = seam("src/pricing.rs", 88, "amount >= discount_threshold");
    let entry = ClassifiedSeam {
        evidence: TestGripEvidence {
            seam_id: seam.id().clone(),
            related_tests: vec![std::sync::Arc::new(related_test())],
            reach: stage(StageState::Yes),
            unresolved_reach_limit: None,
            activate: stage(StageState::Yes),
            propagate: stage(StageState::Yes),
            observe: stage(StageState::Yes),
            discriminate: StageEvidence::new(
                StageState::Weak,
                Confidence::Medium,
                "weak boundary oracle",
            ),
            observed_values: Vec::new(),
            missing_discriminators: Vec::new(),
            statically_contradicted_related_tests: 0,
            new_test_target: None,
            repair_target_spelled_function_names: BTreeMap::new(),
        },
        seam,
        class: SeamGripClass::WeaklyGripped,
    };
    assert_eq!(
        super::render::why_line(&entry),
        "static discriminator summary: weak boundary oracle"
    );
}

#[test]
fn why_line_falls_back_to_class_label_when_no_summary_or_missing_discriminator() {
    let seam = seam("src/pricing.rs", 88, "amount >= discount_threshold");
    let entry = ClassifiedSeam {
        evidence: TestGripEvidence {
            seam_id: seam.id().clone(),
            related_tests: Vec::new(),
            reach: stage(StageState::Yes),
            unresolved_reach_limit: None,
            activate: stage(StageState::Yes),
            propagate: stage(StageState::Yes),
            observe: stage(StageState::Yes),
            discriminate: StageEvidence::new(StageState::Weak, Confidence::Medium, "   "),
            observed_values: Vec::new(),
            missing_discriminators: Vec::new(),
            statically_contradicted_related_tests: 0,
            new_test_target: None,
            repair_target_spelled_function_names: BTreeMap::new(),
        },
        seam,
        class: SeamGripClass::Opaque,
    };
    assert_eq!(
        super::render::why_line(&entry),
        format!("{} static seam evidence", SeamGripClass::Opaque.as_str())
    );
}

/// #17340: pilot printed the producer's `Strongest oracle for seam kind
/// `field_construction` is `strong` (kind-match true)` record as its "why",
/// beside "tests only loosely check this". Every pilot surface now says what
/// the related tests miss, and an unreached seam never reads "a related test
/// checks this".
#[test]
fn pilot_why_reads_the_strongest_oracle_summary_in_plain_words() {
    let raw = "Strongest oracle for seam kind `predicate_boundary` is `strong` (kind-match true)";
    let mut entry = classified_with(
        SeamGripClass::WeaklyGripped,
        "src/pricing.rs",
        88,
        Vec::new(),
        vec![related_test()],
    );
    entry.evidence.discriminate = StageEvidence::new(StageState::Weak, Confidence::Medium, raw);
    let plain = "related tests have strong assertions, but ripr found none that checks this comparison itself";
    assert_eq!(super::render::why_line(&entry), plain);
    let artifacts = pilot_artifacts();
    let terminal = render_pilot_terminal(std::slice::from_ref(&entry), pilot_context(&artifacts));
    assert!(
        terminal.contains(&format!(
            "why it matters: ripr's reading of the code: {plain}\n"
        )),
        "{terminal}"
    );
    let md = render_pilot_summary_md(std::slice::from_ref(&entry), pilot_context(&artifacts));
    assert!(md.contains(&format!("- Why it matters: {plain}\n")), "{md}");
    // The "why" lines never carry the raw record. (The detailed work order,
    // shared with editor code actions, keeps it as its evidence line.)
    let why_lines = terminal.lines().chain(md.lines()).filter(|line| {
        line.contains("why it matters")
            || line.contains("Why it matters:")
            || line.contains("- Why:")
    });
    for line in why_lines {
        assert!(!line.contains("kind-match"), "{line}");
        assert!(!line.contains("Strongest oracle"), "{line}");
    }

    // The same record on a seam no test reaches names the missing call.
    entry.class = SeamGripClass::Ungripped;
    let why = super::render::why_line(&entry);
    assert!(why.starts_with("no test is seen calling `"), "{why}");
    assert!(!why.contains("checks this"), "{why}");
}

/// A route-ready seam related to one test per file in `test_files` (#3906).
/// The missing-discriminator shape and a fully observed `discriminate` stage
/// are what `repair_route_readiness` needs to select a target.
fn route_ready_entry(test_files: &[&str]) -> ClassifiedSeam {
    route_ready_entry_at(test_files, "src/pricing.rs", 88)
}

fn route_ready_entry_at(test_files: &[&str], file: &str, line: usize) -> ClassifiedSeam {
    let related = test_files
        .iter()
        .map(|file| {
            let mut test = related_test();
            test.file = PathBuf::from(file);
            test
        })
        .collect();
    let mut entry = classified_with(
        SeamGripClass::WeaklyGripped,
        file,
        line,
        vec![MissingDiscriminatorFact {
            value: "discount_threshold (equality boundary)".to_string(),
            reason: "observed values do not include the equality-boundary case".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Other,
            drafted_boundary: None,
        }],
        related,
    );
    entry.evidence.discriminate = stage(StageState::Yes);
    entry
}

/// Every pilot surface offers `agent repair` only when the fail-closed
/// repair-packet flip holds, not when route readiness alone does (#3906). The
/// second entry adds a TypeScript observer beside the same Rust test: the Rust
/// test still resolves a target, so the route stays ready and the focused-test
/// outline stays applicable, but the oracle path is unresolved from Rust
/// evidence. A renderer gated on readiness or on the outline passes the first
/// half and fails the second. The third is eligible but its recommended test
/// sits in the production file, which `agent repair` refuses to edit.
#[test]
fn pilot_offers_agent_repair_only_past_the_repair_packet_flip() -> Result<(), String> {
    use crate::analysis::repair_route::repair_packet_eligibility;
    use crate::output::agent_seam_packets::targeted_test_brief_outline_for_classified_seam;

    let artifacts = pilot_artifacts();
    for (test_files, eligible, offered_expected, rankable) in [
        (&["tests/pricing.rs"][..], true, true, true),
        (
            &["tests/pricing.rs", "tests/pricing.test.ts"][..],
            false,
            false,
            false,
        ),
        // Eligible, but the recommended test is an inline module in a
        // production file, which `agent repair` refuses as an edit target.
        (&["src/pricing.rs"][..], true, false, true),
    ] {
        let test_file = test_files.join(" + ");
        let entry = route_ready_entry(test_files);
        // Fixture preconditions: both are route ready with an applicable
        // focused-test outline; only the Rust-only one is eligible.
        let eligibility = repair_packet_eligibility(&entry);
        if !eligibility.readiness.is_repair_ready() {
            return Err(format!("{test_file}: fixture must be route ready"));
        }
        if eligibility.eligible() != eligible {
            return Err(format!("{test_file}: eligibility must be {eligible}"));
        }
        if targeted_test_brief_outline_for_classified_seam(&entry).is_not_applicable() {
            return Err(format!(
                "{test_file}: the focused-test outline must stay applicable"
            ));
        }
        // The inline-test case must reach the test-surface check with its
        // production file as the recommended target, or its row is vacuous.
        let recommended = crate::output::agent_seam_packets::recommended_test_for(&entry).file;
        if eligible && crate::analysis::is_test_surface_path(&recommended) != offered_expected {
            return Err(format!(
                "{test_file}: recommended test `{recommended}` test-surface must be {offered_expected}"
            ));
        }
        let command = format!(
            "ripr agent repair --root {} --seam-id {} --phase before",
            crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(".")),
            entry.seam.id().as_str()
        );
        let entries = [entry];

        let terminal = render_pilot_terminal(&entries, pilot_context(&artifacts));
        let json = render_pilot_summary_json(&entries, pilot_context(&artifacts));
        let summary: serde_json::Value =
            serde_json::from_str(&json).map_err(|e| format!("parse pilot JSON: {e}\n{json}"))?;
        let md = render_pilot_summary_md(&entries, pilot_context(&artifacts));

        if rankable {
            // Both must be the ranked top seam, or the negative half is vacuous.
            if !terminal.contains(&format!("gap {}: ", entries[0].seam.id().as_str())) {
                return Err(format!("{test_file}: must be the top seam\n{terminal}"));
            }
        } else {
            assert_eq!(
                summary["withheld_static_limitations_total"], 1,
                "{test_file}: cross-language static limitation must be withheld\n{json}"
            );
            assert_eq!(
                summary["top_actionable_seams"],
                serde_json::json!([]),
                "{test_file}\n{json}"
            );
            assert!(
                terminal.contains("none ranked: 1 spot were withheld"),
                "{test_file}\n{terminal}"
            );
        }
        let offered = [
            terminal.contains(&format!("  repair this gap: {command}\n")),
            terminal.contains(&format!("  1. {command}\n")),
            summary
                .pointer("/next/repair_command")
                .and_then(serde_json::Value::as_str)
                == Some(command.as_str()),
            md.contains(&command),
        ];
        if offered != [offered_expected; 4] {
            return Err(format!(
                "{test_file}: terminal line, closing step, JSON, Markdown = {offered:?}, want all {offered_expected}\n{terminal}\n{json}\n{md}"
            ));
        }
        if !offered_expected {
            if !summary
                .pointer("/next/repair_command")
                .is_some_and(serde_json::Value::is_null)
            {
                return Err(format!(
                    "{test_file}: JSON repair_command must be null\n{json}"
                ));
            }
            if terminal.contains("agent repair") || terminal.contains("Next, in order:") {
                return Err(format!(
                    "{test_file}: no repair route on screen\n{terminal}"
                ));
            }
        }
    }
    Ok(())
}

/// #13624: a gap beside a skipped unreadable path may only be a test hidden
/// there, so the same route-ready seam that is offered with no limitation is
/// neither ranked nor offered a repair on any surface once a path was skipped.
#[test]
fn pilot_offers_no_gap_or_repair_while_an_unreadable_path_was_skipped() -> Result<(), String> {
    let artifacts = pilot_artifacts();
    let entries = [route_ready_entry(&["tests/pricing.rs"])];
    let command = format!(
        "ripr agent repair --root {} --seam-id {} --phase before",
        crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(".")),
        entries[0].seam.id().as_str()
    );
    // Positive control: with no limitation the repair is offered.
    let control: serde_json::Value = serde_json::from_str(&render_pilot_summary_json(
        &entries,
        pilot_context(&artifacts),
    ))
    .map_err(|e| e.to_string())?;
    assert_eq!(
        control["next"]["repair_command"].as_str(),
        Some(command.as_str())
    );

    let limitations = [AnalysisLimitation::new(
        AnalysisLimitationKind::LanguageScopeUnsupported,
        AnalysisStage::LanguageAdapter,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::Retry,
            "Restore read access, then re-run.",
        )?,
    )
    .with_path("tests/locked")?
    .with_affected_items(1)?
    .with_detail("unchanged Rust path could not be read")?];
    let mut context = pilot_context(&artifacts);
    context.inventory_evidence_limitations = &limitations;
    let json = render_pilot_summary_json(&entries, context);
    let summary: serde_json::Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    assert_eq!(
        summary["top_actionable_seams"],
        serde_json::json!([]),
        "{json}"
    );
    assert!(summary["next"]["repair_command"].is_null(), "{json}");
    assert!(summary["next"]["outcome_command"].is_null(), "{json}");
    let terminal = render_pilot_terminal(&entries, context);
    let md = render_pilot_summary_md(&entries, context);
    for (name, text) in [("terminal", &terminal), ("markdown", &md), ("json", &json)] {
        assert!(!text.contains(&command), "{name} offered a repair\n{text}");
    }
    assert!(terminal.contains("tests/locked"), "{terminal}");
    assert!(terminal.contains("no gap is ranked"), "{terminal}");
    assert!(!terminal.contains("some changed files"), "{terminal}");
    assert!(md.contains("no gap is ranked"), "{md}");
    // The closing guidance must not offer the snapshot pair either (JSON nulls it).
    for (name, text) in [("terminal", &terminal), ("markdown", &md)] {
        assert!(
            text.contains("Restore read access to the skipped workspace paths"),
            "{name}\n{text}"
        );
        assert!(
            !text.contains("ripr outcome"),
            "{name} offered an outcome\n{text}"
        );
        assert!(!text.contains("--phase after"), "{name}\n{text}");
    }
    Ok(())
}

/// #16494: a line break in an unreadable path is spelled, never printed as a
/// forged output line in either human inventory surface.
#[test]
fn pilot_inventory_limitation_spells_line_breaks_in_paths() -> Result<(), String> {
    const HOSTILE_PATH: &str = "src/x\n```\necho forged\n.rs";
    const ESCAPED_PATH: &str = "src/x\\n```\\necho forged\\n.rs";

    let artifacts = pilot_artifacts();
    let entries = [route_ready_entry(&["tests/pricing.rs"])];
    let limitations = [AnalysisLimitation::new(
        AnalysisLimitationKind::LanguageScopeUnsupported,
        AnalysisStage::LanguageAdapter,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::Retry,
            "Restore read access, then re-run.",
        )?,
    )
    .with_path(HOSTILE_PATH)?
    .with_affected_items(1)?
    .with_detail("unchanged Rust path could not be read")?];
    let mut context = pilot_context(&artifacts);
    context.inventory_evidence_limitations = &limitations;

    for (name, text) in [
        ("terminal", render_pilot_terminal(&entries, context)),
        ("markdown", render_pilot_summary_md(&entries, context)),
    ] {
        assert!(
            text.lines().all(|line| line != "echo forged"),
            "{name} printed the path tail as its own line\n{text}"
        );
        assert!(
            text.contains(ESCAPED_PATH),
            "{name} must spell the path on one line\n{text}"
        );
    }
    Ok(())
}

/// #11292: `has_repair_route` mirrors the two conjuncts of
/// `repair_start_command_for`; this keeps the two from drifting.
#[test]
fn has_repair_route_agrees_with_repair_start_command_for() -> Result<(), String> {
    use super::commands::has_repair_route;
    use crate::output::evidence_record::repair_start_command_for;

    let mut routable = route_ready_entry_at(&["tests/pricing.rs"], "src/zeta.rs", 5);
    routable.class = SeamGripClass::Ungripped;
    let entries = [
        route_ready_entry(&["src/pricing.rs"]),
        route_ready_entry(&[]),
        route_ready_entry(&["tests/pricing.rs"]),
        routable,
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/a.rs", "f", 1),
    ];
    let mut routes = 0;
    for entry in &entries {
        let expected = repair_start_command_for(entry, ".").is_some();
        if has_repair_route(entry, None) != expected {
            return Err(format!("predicates disagree for {:?}", entry.seam.id()));
        }
        routes += usize::from(expected);
    }
    if routes == 0 || routes == entries.len() {
        return Err("fixtures must include both routable and unroutable seams".to_string());
    }
    Ok(())
}

/// #11977: every `top_actionable_seams` row states whether pilot offers a
/// repair start for it and, when it does not, the failing gate. Three rows,
/// one per answer: a routable seam, a seam that passes the repair-packet flip
/// but has no edit target the cage can route, and a seam whose route is not
/// ready. The row answer must match `has_repair_route` and
/// `next.repair_command` for the top row, so a consumer never reads a ready
/// row beside a withheld command.
#[test]
fn pilot_json_rows_state_repair_eligibility_and_the_failing_gate() -> Result<(), String> {
    use super::commands::has_repair_route;
    use crate::analysis::repair_route::repair_packet_eligibility;

    let routable = route_ready_entry_at(&["tests/pricing.rs"], "src/zeta.rs", 5);
    let no_target = route_ready_entry(&["src/pricing.rs"]);
    let not_ready = classified_in_owner(SeamGripClass::WeaklyGripped, "src/a.rs", "f", 1);
    if !has_repair_route(&routable, None)
        || !repair_packet_eligibility(&no_target).eligible()
        || has_repair_route(&no_target, None)
        || repair_packet_eligibility(&not_ready).eligible()
    {
        return Err(
            "fixture: one routable seam, one eligible seam with no edit target, one not-ready seam"
                .to_string(),
        );
    }
    let expected_missing = repair_packet_eligibility(&not_ready)
        .readiness
        .missing_evidence;
    if expected_missing.is_empty() {
        return Err("fixture: the not-ready seam must name missing evidence".to_string());
    }
    let entries = [routable, no_target, not_ready];
    let artifacts = pilot_artifacts();
    let mut context = pilot_context(&artifacts);
    context.max_seams = entries.len();
    let json = render_pilot_summary_json(&entries, context);
    let document: serde_json::Value = serde_json::from_str(&json).map_err(|err| err.to_string())?;
    let rows = document["top_actionable_seams"]
        .as_array()
        .ok_or("top_actionable_seams must be an array")?;
    assert_eq!(rows.len(), entries.len(), "{json}");
    let row = |file: &str| {
        rows.iter()
            .find(|row| row["file"] == file)
            .ok_or_else(|| format!("no row for {file}\n{json}"))
    };

    let ready = row("src/zeta.rs")?;
    assert_eq!(ready["repair_eligible"], true, "{json}");
    assert!(ready["repair_ineligibility"].is_null(), "{json}");
    // The routable seam ranks first, so the command the summary offers is
    // the start of the row that reads eligible.
    assert_eq!(rows[0]["file"], "src/zeta.rs", "{json}");
    assert!(document["next"]["repair_command"].is_string(), "{json}");

    let held = row("src/pricing.rs")?;
    assert_eq!(held["repair_eligible"], false, "{json}");
    assert_eq!(
        held["repair_ineligibility"],
        serde_json::json!({"reason": "no_editable_test_target", "missing_evidence": []}),
        "{json}"
    );

    let weak = row("src/a.rs")?;
    assert_eq!(weak["repair_eligible"], false, "{json}");
    assert_eq!(
        weak["repair_ineligibility"],
        serde_json::json!({"reason": "route_not_ready", "missing_evidence": expected_missing}),
        "{json}"
    );
    Ok(())
}

/// #11977: the reason tokens are part of the JSON contract
/// (`docs/OUTPUT_SCHEMA.md`), so a renamed token fails here.
#[test]
fn repair_ineligibility_reason_tokens_are_pinned() {
    use crate::analysis::repair_route::RepairPacketIneligibility as Reason;

    let tokens = [
        Reason::ClassNotHeadlineEligible,
        Reason::CrossLanguageOracleVisibilityUnresolved,
        Reason::CrossLanguageTestTargetUnresolved,
        Reason::RouteNotReady,
        Reason::NamedStaticLimitation,
    ]
    .map(Reason::as_str);
    assert_eq!(
        tokens,
        [
            "class_not_headline_eligible",
            "cross_language_oracle_visibility_unresolved",
            "cross_language_test_target_unresolved",
            "route_not_ready",
            "named_static_limitation",
        ]
    );
    let own = [
        commands::PilotRepairIneligibilityReason::ConfiguredOff,
        commands::PilotRepairIneligibilityReason::CheckFindsNoTestPath,
        commands::PilotRepairIneligibilityReason::NoEditableTestTarget,
    ]
    .map(commands::PilotRepairIneligibilityReason::as_str);
    assert_eq!(
        own,
        [
            "configured_off",
            "check_finds_no_test_path",
            "no_editable_test_target",
        ]
    );
    assert_eq!(
        super::commands::PilotRepairIneligibilityReason::NoEditableTestTarget.as_str(),
        "no_editable_test_target"
    );
    assert_eq!(
        super::commands::PilotRepairIneligibilityReason::ConfiguredOff.as_str(),
        "configured_off"
    );
    assert_eq!(
        super::commands::PilotRepairIneligibilityReason::Packet(Reason::RouteNotReady).as_str(),
        "route_not_ready"
    );
}

/// #11977: a summary whose top row has no repair start offers no
/// `next.repair_command`, and that row reads ineligible with the same gate.
#[test]
fn pilot_json_top_row_without_a_route_reads_ineligible_beside_a_null_command() -> Result<(), String>
{
    let entries = [route_ready_entry(&["src/pricing.rs"])];
    let artifacts = pilot_artifacts();
    let json = render_pilot_summary_json(&entries, pilot_context(&artifacts));
    let document: serde_json::Value = serde_json::from_str(&json).map_err(|err| err.to_string())?;
    let top = &document["top_actionable_seams"][0];
    assert_eq!(top["repair_eligible"], false, "{json}");
    assert_eq!(
        top["repair_ineligibility"]["reason"], "no_editable_test_target",
        "{json}"
    );
    assert!(document["next"]["repair_command"].is_null(), "{json}");
    Ok(())
}

/// #11292: a gap with a repair route outranks one without, even at a weaker
/// class, because a headline the repair loop cannot start from reads as a
/// broken loop. The unroutable seam is `weakly_gripped` (the better class) and
/// route-ready, but its recommended test is an inline module in a production
/// file the cage will not edit (the shape `src/tests.rs` and doctest targets
/// share: ready readiness, no edit target). Class order alone puts it first, so
/// only the route preference can put the `ungripped` routable seam on top.
#[test]
fn pilot_headline_prefers_a_gap_that_has_a_repair_route() -> Result<(), String> {
    use super::commands::has_repair_route;
    use crate::analysis::repair_route::repair_packet_eligibility;

    let unroutable = route_ready_entry(&["src/pricing.rs"]);
    let mut routable = route_ready_entry_at(&["tests/pricing.rs"], "src/zeta.rs", 5);
    routable.class = SeamGripClass::Ungripped;
    if !repair_packet_eligibility(&unroutable).eligible() || has_repair_route(&unroutable, None) {
        return Err("fixture: pricing seam must be eligible but have no edit target".to_string());
    }
    if !has_repair_route(&routable, None) {
        return Err("fixture: zeta seam must have a repair route".to_string());
    }
    let entries = [unroutable, routable];
    // Mutation record: with `has_repair_route` removed from the rank key this
    // order is `pricing:88, zeta:5` and the assertion below fails.
    assert_eq!(
        ranked_places(&top_actionable_seams(&entries, 2, None, None)),
        ranked_places(&[&entries[1], &entries[0]])
    );

    let artifacts = pilot_artifacts();
    let terminal = render_pilot_terminal(&entries, pilot_context(&artifacts));
    assert!(terminal.contains("src/zeta.rs:5"), "{terminal}");
    assert!(!terminal.contains("repair route:"), "{terminal}");
    Ok(())
}

/// #11292: the "no route anywhere" note needs both conjuncts. A routable gap
/// exists elsewhere, but the current change puts the unroutable one on top:
/// that top gap has no repair start, yet the note must stay absent because
/// the list does have a route.
#[test]
fn pilot_route_note_is_absent_when_a_routable_gap_exists_elsewhere() -> Result<(), String> {
    use super::commands::has_repair_route;

    let unroutable = route_ready_entry(&["src/pricing.rs"]);
    let routable = route_ready_entry_at(&["tests/pricing.rs"], "src/zeta.rs", 5);
    if has_repair_route(&unroutable, None) || !has_repair_route(&routable, None) {
        return Err("fixture: one routable and one unroutable seam".to_string());
    }
    let entries = [unroutable, routable];
    let change = changed("src/pricing.rs", 88);
    let artifacts = pilot_artifacts();
    let mut context = pilot_context(&artifacts);
    context.current_change = Some(&change);
    let top = top_actionable_seams(&entries, 1, context.current_change, None);
    assert_eq!(ranked_places(&top), ranked_places(&[&entries[0]]));
    let terminal = render_pilot_terminal(&entries, context);
    assert!(terminal.contains("src/pricing.rs:88"), "{terminal}");
    assert!(!terminal.contains("repair route:"), "{terminal}");
    Ok(())
}

/// #11292: the route preference never reorders across current-change buckets:
/// an in-change unroutable seam stays ahead of an out-of-change routable one.
#[test]
fn pilot_route_preference_does_not_cross_current_change_buckets() -> Result<(), String> {
    use super::commands::has_repair_route;

    let unroutable = route_ready_entry(&["src/pricing.rs"]);
    let routable = route_ready_entry_at(&["tests/pricing.rs"], "src/zeta.rs", 5);
    if has_repair_route(&unroutable, None) || !has_repair_route(&routable, None) {
        return Err("fixture: one routable and one unroutable seam".to_string());
    }
    let entries = [routable, unroutable];
    let change = changed("src/pricing.rs", 88);
    let ranked = top_actionable_seams(&entries, 2, Some(&change), None);
    assert_eq!(
        ranked_places(&ranked),
        ranked_places(&[&entries[1], &entries[0]])
    );
    // Without the change the routable seam leads.
    let ranked = top_actionable_seams(&entries, 2, None, None);
    assert_eq!(
        ranked_places(&ranked),
        ranked_places(&[&entries[0], &entries[1]])
    );
    Ok(())
}

/// #11292: when no actionable gap has a repair route, the terminal says so
/// plainly with the by-hand remedy, instead of leaving the lone "no test file"
/// line on the top seam to speak for the whole list. (The Markdown ranked list
/// already carries "None of these seams can start a repair attempt".)
#[test]
fn pilot_says_plainly_when_no_gap_has_a_repair_route() {
    let first = classified_with(
        SeamGripClass::WeaklyGripped,
        "src/a.rs",
        10,
        vec![missing()],
        vec![related_test()],
    );
    let second = classified_with(
        SeamGripClass::Ungripped,
        "src/b.rs",
        20,
        vec![missing()],
        Vec::new(),
    );
    let entries = [first, second];
    let artifacts = pilot_artifacts();
    let terminal = render_pilot_terminal(&entries, pilot_context(&artifacts));
    assert!(
        terminal.contains(
            "  repair route: none of the gaps pilot found has a route to a repair attempt, so ripr will not start one"
        ),
        "{terminal}"
    );
    assert!(terminal.contains("add the tests by hand"), "{terminal}");
    assert_eq!(terminal.matches("repair route:").count(), 1, "{terminal}");
    // The note names no cause it did not derive.
    assert!(!terminal.contains("src/tests.rs"), "{terminal}");
    assert!(!terminal.contains("doctest"), "{terminal}");
}

/// #11292 no-tests control: a crate with no tests at all gets the same
/// truthful note, with no `mod tests;` or doctest example it never established.
#[test]
fn pilot_route_note_names_no_cause_when_the_crate_has_no_tests() {
    let entry = classified_with(
        SeamGripClass::Ungripped,
        "src/a.rs",
        10,
        vec![missing()],
        Vec::new(),
    );
    let artifacts = pilot_artifacts();
    let terminal = render_pilot_terminal(&[entry], pilot_context(&artifacts));
    assert!(
        terminal.contains("  repair route: none of the gaps pilot found"),
        "{terminal}"
    );
    assert!(terminal.contains("add the tests by hand"), "{terminal}");
    for cause in ["src/tests.rs", "mod tests;", "doctest"] {
        assert!(!terminal.contains(cause), "{cause} in:\n{terminal}");
    }
}

/// The repair-start line family follows the canonical pilot decision (#6986):
/// an eligible top seam yields a pilot-delegated stop whose route is the
/// printed command, and the negative control (a seam past the flip) yields a
/// typed limitation and no repair line anywhere on the screen.
#[test]
fn pilot_repair_line_follows_the_canonical_pilot_decision() -> Result<(), String> {
    use crate::domain::{NextActionClass, NextActionProducer, NextActionStop};

    let artifacts = pilot_artifacts();
    let root = Path::new(".");

    let eligible = route_ready_entry(&["tests/pricing.rs"]);
    let action = commands::canonical_next_action_for_pilot(root, &eligible, None)?;
    assert_eq!(action.producer(), NextActionProducer::PilotDelegation);
    assert_eq!(action.action_class(), NextActionClass::InspectDetails);
    let Some(NextActionStop::PilotDelegated {
        transaction_ref,
        route,
    }) = action.stop()
    else {
        return Err(format!(
            "expected pilot delegation, got {:?}",
            action.stop()
        ));
    };
    assert_eq!(transaction_ref, eligible.seam.id().as_str());
    assert_eq!(
        commands::repair_start_command(root, &eligible, None).as_deref(),
        Some(route.as_str())
    );
    let entries = [eligible];
    let terminal = render_pilot_terminal(&entries, pilot_context(&artifacts));
    assert!(terminal.contains(&format!("  repair this gap: {route}\n")));
    assert!(terminal.contains(&format!("  1. {route}\n")));

    // Negative control: past the flip no delegation is bound, so the decision
    // is a typed limitation and the screen carries no repair route.
    let ineligible = route_ready_entry(&["tests/pricing.rs", "tests/pricing.test.ts"]);
    let action = commands::canonical_next_action_for_pilot(root, &ineligible, None)?;
    assert_eq!(action.action_class(), NextActionClass::UnsupportedOrLimited);
    assert!(matches!(
        action.stop(),
        Some(NextActionStop::Unsupported { .. })
    ));
    assert_eq!(
        commands::repair_start_command(root, &ineligible, None),
        None
    );
    let entries = [ineligible];
    let terminal = render_pilot_terminal(&entries, pilot_context(&artifacts));
    assert!(!terminal.contains("agent repair --root"), "{terminal}");
    assert!(!terminal.contains("Next, in order:"), "{terminal}");
    Ok(())
}

/// #16381 review: the CLI's dirty-premise probe runs only when the top seam's
/// repair start will be printed. A seam with no start keeps its old (zero)
/// spawn count with the probe enabled; a seam with a start pays for the
/// probe once, though both surfaces render from it.
#[test]
fn pilot_premise_probe_runs_only_when_a_repair_start_is_printed() -> Result<(), String> {
    let artifacts = pilot_artifacts();
    let context = pilot_context(&artifacts);
    let spawns = |entry: &ClassifiedSeam, observe: bool| {
        let entries = std::slice::from_ref(entry);
        let before = crate::git::test_process_spawns();
        let _ = render_pilot_human_summaries_with_premise(entries, context, observe);
        crate::git::test_process_spawns() - before
    };
    let ineligible = route_ready_entry(&["tests/pricing.rs", "tests/pricing.test.ts"]);
    assert_eq!(
        commands::repair_start_command(context.root, &ineligible, None),
        None
    );
    assert_eq!(spawns(&ineligible, false), 0);
    assert_eq!(spawns(&ineligible, true), 0, "no start, so no probe");

    let eligible = route_ready_entry(&["tests/pricing.rs"]);
    if commands::repair_start_command(context.root, &eligible, None).is_none() {
        return Err("fixture seam must offer a repair start".to_string());
    }
    let without = spawns(&eligible, false);
    let with = spawns(&eligible, true);
    assert!(
        with > without,
        "a printed start is probed: {without} -> {with}"
    );
    // One observation: a second probe would at least double the delta.
    let probe = with - without;
    let single = {
        let before = crate::git::test_process_spawns();
        let _ = crate::app::seam_start_premise(context.root, None, &eligible);
        crate::git::test_process_spawns() - before
    };
    assert_eq!(probe, single, "both surfaces share one probe");
    Ok(())
}

/// The repair start refuses only an inline-module target file that differs
/// from HEAD (worktree or index), so the precondition appears exactly when the
/// target file's own state is uncommitted and the repair targets an inline
/// module (#9553); step 3 names the `continue --attempt ...` command that
/// step 1 prints.
#[test]
fn pilot_next_steps_name_the_dirty_target_precondition_only_when_it_applies() -> Result<(), String>
{
    use crate::analysis::new_test_target::{
        InlineTestRegionAuthority, NewTestKind, NewTestProposalProvenance, NewTestTargetAdmission,
        NewTestTargetProposal,
    };

    fn vcs(root: &Path, args: &[&str]) -> Result<(), String> {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .map_err(|err| format!("run git {args:?}: {err}"))?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }
    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("clock before UNIX_EPOCH: {err}"))?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "ripr-pilot-precondition-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(dir.join("src")).map_err(|err| format!("create src: {err}"))?;
    std::fs::create_dir_all(dir.join("tests")).map_err(|err| format!("create tests: {err}"))?;
    let fixture = Fixture(dir);
    let root = fixture.0.as_path();
    let write = |relative: &str, text: &str| {
        std::fs::write(root.join(relative), text).map_err(|err| format!("write {relative}: {err}"))
    };
    write("src/pricing.rs", "pub fn price() {}\n")?;
    write("tests/pricing.rs", "fn boundary() {}\n")?;
    write("Cargo.toml", "[workspace]\n")?;
    vcs(root, &["-c", "init.templateDir=", "init", "-q"])?;
    vcs(root, &["config", "user.email", "ripr@example.invalid"])?;
    vcs(root, &["config", "user.name", "RIPR Test"])?;
    vcs(root, &["config", "commit.gpgSign", "false"])?;
    vcs(root, &["config", "core.hooksPath", ".no-hooks"])?;
    vcs(root, &["add", "."])?;

    let artifacts = pilot_artifacts();
    let tests_dir_entry = route_ready_entry(&["tests/pricing.rs"]);
    let mut inline_entry = route_ready_entry(&["src/pricing.rs"]);
    let region = InlineTestRegionAuthority {
        file: PathBuf::from("src/pricing.rs"),
        module_name: "tests".to_string(),
        parent_modules: Vec::new(),
        body_start: 0,
        close_brace_start: 0,
        source_digest: String::new(),
    };
    inline_entry.evidence.new_test_target = Some(NewTestTargetAdmission {
        proposal: Some(NewTestTargetProposal {
            kind: NewTestKind::InlineUnit,
            file: PathBuf::from("src/pricing.rs"),
            owner: "pricing::discounted_total".to_string(),
            provenance: NewTestProposalProvenance::ProducerOwned,
            workspace_identity: String::new(),
        }),
        region: Some(region.clone()),
        blocker: None,
        owner_inline_region: Some(region),
    });
    let precondition = "if `src/pricing.rs` has uncommitted edits, commit or stash them";
    let change = changed("src/pricing.rs", 3);
    let no_change = PilotCurrentChange::NoChange {
        base: None,
        working_tree: false,
        untracked_diff_only: Box::new([]),
    };

    let render = |render_root: &Path,
                  entry: &ClassifiedSeam,
                  change: &PilotCurrentChange,
                  expected_spawns: usize|
     -> Result<(String, String), String> {
        let route = commands::repair_start_command(render_root, entry, None)
            .ok_or_else(|| "fixture seam must offer a repair start".to_string())?;
        let mut context = pilot_context(&artifacts);
        context.root = render_root;
        context.current_change = Some(change);
        let entries = std::slice::from_ref(entry);
        let before = crate::git::test_process_spawns();
        let (markdown, terminal) = render_pilot_human_summaries(entries, context);
        assert_eq!(crate::git::test_process_spawns() - before, expected_spawns);
        assert!(terminal.contains(&format!("  1. {route}\n")), "{terminal}");
        // Independent renders retain their previous output while the command's
        // shared path pays for one observation rather than two.
        let before = crate::git::test_process_spawns();
        assert_eq!(terminal, render_pilot_terminal(entries, context));
        assert_eq!(markdown, render_pilot_summary_md(entries, context));
        assert_eq!(
            crate::git::test_process_spawns() - before,
            2 * expected_spawns
        );
        Ok((terminal, markdown))
    };

    // An unborn HEAD defers to the repair start after the root and HEAD probes.
    let (terminal, markdown) = render(root, &inline_entry, &no_change, 2)?;
    assert!(!terminal.contains("uncommitted edits"), "{terminal}");
    assert!(!markdown.contains("uncommitted edits"), "{markdown}");
    vcs(root, &["commit", "-qm", "baseline"])?;

    // Committed target: no line, whatever the current change claims.
    assert!(
        !render(root, &inline_entry, &change, 5)?
            .0
            .contains("uncommitted edits")
    );

    // #10037: another dirty file makes working_tree=true without dirtying the
    // inline target. The current-change flag must not manufacture a refusal.
    write("tests/pricing.rs", "fn boundary() { let _ = 1; }\n")?;
    let other_dirty = changed("tests/pricing.rs", 1).with_working_tree(true);
    let (terminal, markdown) = render(root, &inline_entry, &other_dirty, 5)?;
    assert!(!terminal.contains("uncommitted edits"), "{terminal}");
    assert!(!markdown.contains("uncommitted edits"), "{markdown}");

    // Worktree edit: the line sits between heading and step 1.
    write("src/pricing.rs", "pub fn price() { let _ = 1; }\n")?;
    let route = commands::repair_start_command(root, &inline_entry, None)
        .ok_or_else(|| "inline fixture must offer a repair start".to_string())?;
    let (inline_dirty, markdown) = render(root, &inline_entry, &change, 5)?;
    let positions = (
        inline_dirty.find("Next, in order:"),
        inline_dirty.find(precondition),
        inline_dirty.find(&format!("  1. {route}")),
    );
    assert!(
        matches!(positions, (Some(head), Some(pre), Some(one)) if head < pre && pre < one),
        "{inline_dirty}"
    );
    assert!(
        inline_dirty.contains("  3. run the `continue --attempt ...` command that step 1 prints\n"),
        "{inline_dirty}"
    );

    // The saved Markdown summary carries the same precondition, ahead of the
    // repair introduction and without a placeholder command a user could run.
    assert!(
        markdown.contains("Before starting the repair: if `src/pricing.rs` has uncommitted edits"),
        "{markdown}"
    );
    assert!(
        markdown.contains("then run the `continue --attempt ...` command it prints:"),
        "{markdown}"
    );

    // A tests/ target is not an inline target: no line under a dirty file.
    let (tests_dirty, tests_markdown) = render(root, &tests_dir_entry, &change, 0)?;
    assert!(!tests_dirty.contains("uncommitted edits"), "{tests_dirty}");
    assert!(
        !tests_markdown.contains("uncommitted edits"),
        "{tests_markdown}"
    );
    assert!(
        tests_dirty.contains("  3. run the `continue --attempt ...`"),
        "{tests_dirty}"
    );

    // Staged-only (#9553): the index differs from HEAD and the worktree
    // matches the index, so pilot's worktree diff sees no change. The target
    // file's own state still names the precondition `agent repair` enforces.
    vcs(root, &["add", "src/pricing.rs"])?;
    let (staged, staged_markdown) = render(root, &inline_entry, &no_change, 5)?;
    assert!(staged.contains(precondition), "{staged}");
    assert!(
        staged_markdown
            .contains("Before starting the repair: if `src/pricing.rs` has uncommitted edits")
    );
    assert!(
        !render(root, &tests_dir_entry, &no_change, 0)?
            .0
            .contains("uncommitted edits"),
        "a staged inline file must not leak into a tests/ target"
    );

    // The observation follows the ranked first seam, not inventory order or
    // any dirty inline target appearing later in the Markdown list.
    let mut preferred = tests_dir_entry.clone();
    preferred.seam = seam("src/other.rs", 3, "amount >= discount_threshold");
    let entries = [inline_entry.clone(), preferred];
    let preferred_change = changed("src/other.rs", 3);
    let mut context = pilot_context(&artifacts);
    context.root = root;
    context.current_change = Some(&preferred_change);
    assert!(
        top_actionable_seams(&entries, 1, context.current_change, None)
            .first()
            .is_some_and(|entry| std::ptr::eq(*entry, &entries[1]))
    );
    let before = crate::git::test_process_spawns();
    let (markdown, terminal) = render_pilot_human_summaries(&entries, context);
    assert!(!terminal.contains("uncommitted edits"), "{terminal}");
    assert!(!markdown.contains("uncommitted edits"), "{markdown}");
    assert_eq!(markdown, render_pilot_summary_md(&entries, context));
    assert_eq!(terminal, render_pilot_terminal(&entries, context));
    assert_eq!(crate::git::test_process_spawns() - before, 0);

    // A subdirectory root is refused by the repair start, so the first root
    // probe is the only process and neither surface claims a dirty target.
    let (terminal, markdown) = render(&root.join("src"), &inline_entry, &change, 1)?;
    assert!(!terminal.contains("uncommitted edits"), "{terminal}");
    assert!(!markdown.contains("uncommitted edits"), "{markdown}");

    // Back at HEAD: a clean tree prints no line, with or without a change.
    vcs(root, &["reset", "-q", "--hard", "HEAD"])?;
    assert!(
        !render(root, &inline_entry, &no_change, 5)?
            .0
            .contains("uncommitted edits")
    );
    assert!(
        !render(root, &inline_entry, &change, 5)?
            .0
            .contains("uncommitted edits")
    );
    Ok(())
}

/// #8992: the offered repair start route renders the root through
/// `root_path_display` before `bound_root`, so a Unix checkout whose path
/// contains a literal backslash still names the user's checkout; `display_path`
/// would have rewritten the backslash into a separator and the pasted command
/// would target a different directory. On Windows `\` is a separator and the
/// rendered root keeps stable `/` separators, exactly as before.
#[test]
fn pilot_repair_start_preserves_a_literal_backslash_unix_root() -> Result<(), String> {
    let entry = route_ready_entry(&["tests/pricing.rs"]);
    let root = Path::new("/tmp/team\\repo");
    let route = commands::repair_start_command(root, &entry, None)
        .ok_or_else(|| "eligible seam must offer a repair start".to_string())?;
    if cfg!(unix) {
        assert!(
            route.contains("--root '/tmp/team\\repo'"),
            "route must keep the literal backslash: {route}"
        );
    } else {
        assert!(
            route.contains("tmp/team/repo"),
            "route must render stable separators on Windows: {route}"
        );
    }
    Ok(())
}

fn discovered_files(
    entries: &[(crate::domain::LanguageId, &str)],
) -> Vec<(crate::domain::LanguageId, PathBuf)> {
    entries
        .iter()
        .map(|(language, path)| (*language, PathBuf::from(path)))
        .collect()
}

/// #4908: real discovery tags every TS/JS-family file `TypeScript`; pilot
/// splits the JavaScript-family files into the documented `javascript` route.
#[test]
fn pilot_language_routes_split_real_discovery_javascript_files() {
    use crate::domain::LanguageId;

    let root = Path::new(".");
    let enabled = [LanguageId::Rust, LanguageId::TypeScript];
    let routes_of = |entries: &[(LanguageId, &str)]| {
        PilotLanguageRoutes::from_discovered(
            root,
            false,
            &enabled,
            false,
            &discovered_files(entries),
        )
        .routes
        .iter()
        .map(|route| (route.language, route.file_count))
        .collect::<Vec<_>>()
    };

    assert_eq!(
        routes_of(&[
            (LanguageId::TypeScript, "web/a.js"),
            (LanguageId::TypeScript, "web/b.mjs"),
            (LanguageId::TypeScript, "web/c.cjs"),
            (LanguageId::TypeScript, "web/d.jsx"),
        ]),
        vec![(LanguageId::JavaScript, 4)],
        "a JS-only repository gets only the javascript route"
    );
    assert_eq!(
        routes_of(&[
            (LanguageId::TypeScript, "web/a.js"),
            (LanguageId::TypeScript, "web/b.ts"),
            (LanguageId::TypeScript, "web/c.mts"),
            (LanguageId::TypeScript, "web/types.d.ts"),
        ]),
        vec![(LanguageId::TypeScript, 3), (LanguageId::JavaScript, 1)],
        "a mixed repository keeps both routes with each file counted once"
    );
    assert_eq!(
        routes_of(&[(LanguageId::TypeScript, "web/b.ts")]),
        vec![(LanguageId::TypeScript, 1)],
        "a TypeScript-only repository is unchanged"
    );
}

#[test]
fn pilot_language_routes_state_follows_rust_seams_and_discovered_languages() {
    use super::language_routes::PilotLanguageRoutesState;
    use crate::domain::LanguageId;
    use crate::domain::language_availability::{
        AvailabilityState, availability_report_for_detected,
    };
    use crate::output::repo_exposure::TsFullRepoGuidance;

    let root = Path::new(".");
    let rust_only =
        PilotLanguageRoutes::from_discovered(root, false, &[LanguageId::Rust], false, &[]);
    assert_eq!(rust_only.state, PilotLanguageRoutesState::NotDetected);
    assert!(rust_only.routes.is_empty());
    assert!(rust_only.required().is_none());

    let files = discovered_files(&[
        (LanguageId::Perl, "lib/App.pm"),
        (LanguageId::Python, "src/app.py"),
        (LanguageId::JavaScript, "web/b.js"),
        (LanguageId::TypeScript, "web/c.ts"),
        (LanguageId::TypeScript, "web/d.ts"),
    ]);
    let enabled = [LanguageId::Rust, LanguageId::TypeScript];
    let required = PilotLanguageRoutes::from_discovered(root, false, &enabled, false, &files);
    assert_eq!(required.state, PilotLanguageRoutesState::Required);
    assert_eq!(required.state.as_str(), "required");
    // A language this binary cannot analyze (#4252: TypeScript and Python
    // in a Rust-only build, Perl without `lang-perl`) gets the unavailable
    // route whatever ripr.toml enables: no command, the adapter notice.
    let assert_unavailable = |route: &super::language_routes::PilotLanguageRoute,
                              guidance_expected: bool| {
        assert_eq!(route.language_status(), "unavailable");
        assert_eq!(route.route(), "unavailable_in_this_binary");
        assert_eq!(route.command, None);
        if !guidance_expected {
            assert_eq!(route.guidance, None);
        }
    };
    let typescript_available = LanguageId::TypeScript.is_available();
    let summary = required
        .routes
        .iter()
        .map(|route| (route.language, route.file_count, route.enabled))
        .collect::<Vec<_>>();
    assert_eq!(
        summary,
        vec![
            (LanguageId::TypeScript, 2, typescript_available),
            // JavaScript runs through the TypeScript-family adapter.
            (LanguageId::JavaScript, 1, typescript_available),
            (LanguageId::Python, 1, false),
            (LanguageId::Perl, 1, false),
        ]
    );
    for route in &required.routes[..2] {
        if !typescript_available {
            let report = availability_report_for_detected(
                route.language,
                route.file_count,
                Some(&enabled),
                false,
            );
            assert_eq!(
                report.state,
                AvailabilityState::ConfiguredEnabledButUnavailable
            );
            assert_unavailable(route, true);
            assert_eq!(route.guidance, route.language.unavailable_adapter_notice());
            continue;
        }
        assert_eq!(route.command.as_deref(), Some(route_command().as_str()));
        assert_eq!(route.guidance_category, Some(TsFullRepoGuidance::CATEGORY));
        assert_eq!(
            route.guidance.as_deref(),
            Some(TsFullRepoGuidance::REPAIR_ROUTE)
        );
    }
    let python = &required.routes[2];
    if LanguageId::Python.is_available() {
        assert_eq!(python.command.as_deref(), Some(route_command().as_str()));
        assert!(!python.enabled);
        assert!(
            python
                .guidance
                .as_deref()
                .is_some_and(|text| text.contains("[languages]")),
            "{:?}",
            python.guidance
        );
    } else {
        assert_unavailable(python, false);
    }
    let perl = &required.routes[3];
    if LanguageId::Perl.is_available() {
        assert_eq!(perl.language_status(), "preview");
        assert_eq!(perl.command.as_deref(), Some(route_command().as_str()));
    } else {
        assert_unavailable(perl, false);
    }
    let route = route_command();
    let expected_commands: Vec<&str> = if typescript_available || LanguageId::Python.is_available()
    {
        vec![route.as_str()]
    } else {
        Vec::new()
    };
    assert_eq!(
        PilotLanguageRoutes::commands(&required.routes),
        expected_commands
    );
    // Only TypeScript is enabled among the routed languages here. Python is
    // detected but disabled, so it must not headline (#7665 / enabled gate).
    if typescript_available {
        assert!(
            required
                .supported_headline_route()
                .is_some_and(|(route, _)| route.language == LanguageId::TypeScript
                    && route.enabled),
            "enabled TypeScript is a supported headline route: {required:?}"
        );
    } else {
        assert!(required.supported_headline_route().is_none());
    }

    let supplementary = PilotLanguageRoutes::from_discovered(root, true, &enabled, false, &files);
    assert_eq!(supplementary.state, PilotLanguageRoutesState::Supplementary);
    assert_eq!(supplementary.routes, required.routes);
    assert_eq!(
        supplementary.disclosure(),
        Some(supplementary.routes.as_slice())
    );
    assert!(supplementary.required().is_none());
    assert!(supplementary.supported_headline_route().is_none());
}

#[test]
// Compares the route label across runnable TypeScript and Python routes;
// a build lacking either has no such pair (#4252).
#[cfg(all(feature = "lang-typescript", feature = "lang-python"))]
fn pilot_terminal_route_label_has_one_shape_for_every_language() {
    use crate::domain::LanguageId;
    use crate::output::repo_exposure::{PythonRepoExposureGuidance, TsFullRepoGuidance};

    // Re-walk N10: the route label is `route:` for every language. The
    // guidance category stays in JSON and Markdown, so TypeScript
    // (`typescript_diff_first`) and Python (`python_diff_first`) print the
    // same label.
    let artifacts = pilot_artifacts();
    let files = discovered_files(&[
        (LanguageId::TypeScript, "web/c.ts"),
        (LanguageId::JavaScript, "web/d.js"),
        (LanguageId::Python, "src/pricing.py"),
    ]);
    let enabled = [LanguageId::Rust, LanguageId::TypeScript, LanguageId::Python];
    let routes =
        PilotLanguageRoutes::from_discovered(Path::new("."), false, &enabled, false, &files);
    let runnable: Vec<_> = routes
        .routes
        .iter()
        .filter(|route| route.command.is_some())
        .collect();
    assert!(
        runnable.iter().any(|route| {
            route.language == LanguageId::TypeScript
                && route.guidance_category == Some(TsFullRepoGuidance::CATEGORY)
        }),
        "{routes:?}"
    );
    assert!(
        runnable.iter().any(|route| {
            route.language == LanguageId::Python
                && route.guidance_category == Some(PythonRepoExposureGuidance::CATEGORY)
        }),
        "{routes:?}"
    );

    let context = PilotSummaryContext {
        config: None,
        language_routes: Some(&routes),
        seam_limit: None,
        repo_exposure_byte_bound: None,
        inventory_evidence_limitations: &[],
        ..pilot_context(&artifacts)
    };
    let terminal = render_pilot_terminal(&[], context);
    for route in &runnable {
        let header = format!("  {}: ", route.language.as_str());
        let route_line = terminal
            .lines()
            .skip_while(|line| !line.starts_with(&header))
            .nth(1)
            .unwrap_or_default();
        assert_eq!(
            route_line,
            format!("    route: {}", route_command()),
            "{} route label differs:\n{terminal}",
            route.language.as_str()
        );
    }
}

#[test]
fn pilot_names_unanalyzed_languages_instead_of_an_empty_complete_ranking() -> Result<(), String> {
    use super::language_routes::PilotLanguageRoutesState;
    use crate::domain::LanguageId;

    // A Go repository: no Rust seams, no routed language. Pilot said
    // "complete", "none ranked", and offered a test-then-compare loop.
    let artifacts = pilot_artifacts();
    let root = Path::new(".");
    let go_only =
        PilotLanguageRoutes::from_discovered(root, false, &[LanguageId::Rust], false, &[])
            .with_unanalyzed(vec![("Go", 2)], false);
    assert_eq!(go_only.state, PilotLanguageRoutesState::UnanalyzedOnly);
    let no_change = PilotCurrentChange::from_diff_text(root, None, "");
    let context = PilotSummaryContext {
        config: None,
        language_routes: Some(&go_only),
        current_change: Some(&no_change),
        seam_limit: None,
        repo_exposure_byte_bound: None,
        inventory_evidence_limitations: &[],
        ..pilot_context(&artifacts)
    };
    let terminal = render_pilot_terminal(&[], context);
    assert!(
        !terminal.contains("none ranked by the default pilot policy"),
        "{terminal}"
    );
    assert!(
        terminal.contains("languages ripr does not analyze"),
        "{terminal}"
    );
    assert!(terminal.contains("found: Go (2 files)"), "{terminal}");
    assert!(!terminal.contains("ripr outcome --before"), "{terminal}");
    assert!(
        terminal.ends_with("No follow-up command applies: review changes in these languages with their own tests.\n"),
        "{terminal}"
    );
    let md = render_pilot_summary_md(&[], context);
    assert!(md.contains("Found: Go (2 files)."), "{md}");
    assert!(!md.contains("ripr outcome --before"), "{md}");
    for text in [&terminal, &md] {
        assert!(text.contains("no repository-wide ranking"), "{text}");
        assert!(!text.contains("whole repository"), "{text}");
    }
    assert!(!md.contains("Actionable seams: 0 total"), "{md}");
    let json = render_pilot_summary_json(&[], context);
    let parsed: serde_json::Value = serde_json::from_str(&json)
        .map_err(|err| format!("pilot summary JSON must parse: {err}\n{json}"))?;
    assert_eq!(parsed["language_routes"]["state"], "unanalyzed_only");
    assert_eq!(
        parsed["language_routes"]["unanalyzed_languages"][0]["language"],
        "Go"
    );
    assert_eq!(
        parsed["language_routes"]["unanalyzed_languages"][0]["file_count"],
        2
    );
    // No seam exists to snapshot or measure, so JSON offers no follow-up
    // command either.
    assert!(parsed["next"]["after_snapshot_command"].is_null(), "{json}");
    assert!(parsed["next"]["outcome_command"].is_null(), "{json}");
    assert!(parsed["next"]["repair_command"].is_null(), "{json}");

    // Retain #16580's unsupported-language control: the actual Rust ranking
    // stands, but Go remains outside both the human scope and the count.
    let rust_entries = [
        classified_with(
            SeamGripClass::WeaklyGripped,
            "src/pricing.rs",
            88,
            vec![missing()],
            vec![related_test()],
        ),
        classified_in_owner(SeamGripClass::Ungripped, "src/tax.rs", "tax::rate", 42),
    ];
    let with_rust = PilotLanguageRoutes::from_discovered(
        root,
        !rust_entries.is_empty(),
        &[LanguageId::Rust],
        false,
        &[],
    )
    .with_unanalyzed(vec![("Go", 2)], true);
    assert_eq!(with_rust.state, PilotLanguageRoutesState::NotDetected);
    assert!(with_rust.unanalyzed_only().is_none());
    assert!(with_rust.routes.is_empty());
    assert_eq!(with_rust.unanalyzed, vec![("Go", 2)]);
    let rust_context = PilotSummaryContext {
        config: None,
        language_routes: Some(&with_rust),
        current_change: Some(&no_change),
        ..pilot_context(&artifacts)
    };
    for entries in [&rust_entries[..1], rust_entries.as_slice()] {
        assert!(!top_actionable_seams(entries, 5, None, None).is_empty());
        let terminal = render_pilot_terminal(entries, rust_context);
        let md = render_pilot_summary_md(entries, rust_context);
        for text in [&terminal, &md] {
            assert!(text.contains("the repository's Rust files"), "{text}");
            assert!(!text.contains("whole repository"), "{text}");
            assert!(text.contains("Go"), "{text}");
            assert!(text.contains("2 files"), "{text}");
        }
        assert!(terminal.contains("to fix in the Rust files"), "{terminal}");
        assert!(!terminal.contains("to fix in the whole repo"), "{terminal}");
        assert!(md.contains("Actionable seams in the Rust files:"), "{md}");
    }
    let json = render_pilot_summary_json(&rust_entries, rust_context);
    let parsed: serde_json::Value = serde_json::from_str(&json)
        .map_err(|err| format!("pilot summary JSON must parse: {err}\n{json}"))?;
    assert_eq!(
        parsed["language_routes"]["unanalyzed_languages"][0]["language"],
        "Go"
    );

    let gripped = [classified_in_owner(
        SeamGripClass::StronglyGripped,
        "src/pricing.rs",
        "pricing::discount",
        12,
    )];
    assert!(top_actionable_seams(&gripped, 5, None, None).is_empty());
    for text in [
        render_pilot_terminal(&gripped, rust_context),
        render_pilot_summary_md(&gripped, rust_context),
    ] {
        assert!(
            text.contains("review changes in these languages with their own tests"),
            "{text}"
        );
        assert!(!text.contains("so there is no test to add"), "{text}");
        assert!(!text.contains("After adding one focused test"), "{text}");
    }

    // A Rust crate with no seams yet (a lone `pub const`) plus a CI script
    // is a Rust repository, not an unanalyzed one.
    let seamless_rust =
        PilotLanguageRoutes::from_discovered(root, false, &[LanguageId::Rust], false, &[])
            .with_unanalyzed(vec![("Shell", 1)], true);
    assert!(seamless_rust.unanalyzed_only().is_none());

    // Nothing unanalyzed: the JSON shape is unchanged for Rust users.
    let plain = PilotLanguageRoutes::from_discovered(root, true, &[LanguageId::Rust], false, &[]);
    let json = render_pilot_summary_json(
        &[],
        PilotSummaryContext {
            config: None,
            language_routes: Some(&plain),
            seam_limit: None,
            repo_exposure_byte_bound: None,
            inventory_evidence_limitations: &[],
            ..pilot_context(&artifacts)
        },
    );
    let parsed: serde_json::Value = serde_json::from_str(&json)
        .map_err(|err| format!("pilot summary JSON must parse: {err}\n{json}"))?;
    assert_eq!(
        parsed["language_routes"],
        serde_json::json!({"state": "not_detected", "routes": []})
    );
    assert!(
        parsed["next"]["after_snapshot_command"].is_string(),
        "{json}"
    );
    assert!(parsed["next"]["outcome_command"].is_string(), "{json}");
    Ok(())
}

/// #13624: Rust disabled and the only Rust lives in an unreadable directory.
/// The readable count is 0 and must render as unknown, never a made-up count
/// and never as "no Rust files".
#[test]
fn pilot_rust_exclusion_of_an_unreadable_only_tree_has_no_invented_count() {
    use crate::domain::LanguageId;

    let artifacts = pilot_artifacts();
    let excluded = PilotLanguageRoutes::from_discovered(
        Path::new("."),
        false,
        &[LanguageId::Python],
        false,
        &[],
    )
    // The discovery list is empty, while the separate existence observation
    // still establishes Rust source under the unreadable path.
    .with_unanalyzed(Vec::new(), false)
    .with_rust_exclusion(Some(0));
    let context = PilotSummaryContext {
        config: None,
        language_routes: Some(&excluded),
        ..pilot_context(&artifacts)
    };
    let terminal = render_pilot_terminal(&[], context);
    let md = render_pilot_summary_md(&[], context);
    assert!(
        md.contains("Rust scan: not run (Rust is not enabled)"),
        "{md}"
    );
    assert!(!md.contains("no Rust code found"), "{md}");
    for (name, text) in [("terminal", &terminal), ("markdown", &md)] {
        assert!(
            text.contains("an unreadable path (file count unknown)"),
            "{name}\n{text}"
        );
        assert!(!text.contains("0 files"), "{name}\n{text}");
        assert!(!text.contains("1 file"), "{name}\n{text}");
    }
}

#[test]
fn pilot_names_rust_exclusion_instead_of_silently_ranking_nothing() -> Result<(), String> {
    use crate::domain::LanguageId;

    // #5205: Rust files exist but Rust is disabled. The ranking is empty by
    // config, not by merit, and all three surfaces say so.
    let artifacts = pilot_artifacts();
    let root = Path::new(".");
    let excluded =
        PilotLanguageRoutes::from_discovered(root, false, &[LanguageId::Python], false, &[])
            .with_unanalyzed(Vec::new(), true)
            .with_rust_exclusion(Some(3));
    assert_eq!(excluded.rust_exclusion(), Some(3));
    let context = PilotSummaryContext {
        config: None,
        language_routes: Some(&excluded),
        seam_limit: None,
        repo_exposure_byte_bound: None,
        inventory_evidence_limitations: &[],
        ..pilot_context(&artifacts)
    };
    let terminal = render_pilot_terminal(&[], context);
    assert!(
        terminal.contains("Not scanned by pilot:\n  rust:"),
        "{terminal}"
    );
    assert!(
        terminal.contains("rust: 3 files (turned off in ripr.toml [languages])"),
        "{terminal}"
    );
    assert!(terminal.contains("Next, to scan Rust code:"), "{terminal}");
    assert!(!terminal.contains("ripr outcome --before"), "{terminal}");
    let md = render_pilot_summary_md(&[], context);
    assert!(
        md.contains("## Excluded From Pilot's Rust Seam Scan"),
        "{md}"
    );
    assert!(md.contains("To rank Rust seams:"), "{md}");
    assert!(md.contains("Rust scan: not run"), "{md}");
    assert!(!md.contains("Actionable seams: 0 total"), "{md}");
    assert!(
        !md.contains("Actionable seams in the Rust files: 0"),
        "{md}"
    );
    let json = render_pilot_summary_json(&[], context);
    let parsed: serde_json::Value = serde_json::from_str(&json)
        .map_err(|err| format!("pilot summary JSON must parse: {err}\n{json}"))?;
    assert_eq!(
        parsed["language_routes"]["rust_excluded_from_scope"]["file_count"],
        3
    );
    assert_eq!(
        parsed["language_routes"]["rust_excluded_from_scope"]["enabled"],
        false
    );
    assert!(parsed["next"]["after_snapshot_command"].is_null(), "{json}");
    assert!(parsed["next"]["outcome_command"].is_null(), "{json}");

    // No exclusion: the JSON shape is unchanged for Rust users.
    let plain = PilotLanguageRoutes::from_discovered(root, true, &[LanguageId::Rust], false, &[])
        .with_rust_exclusion(None);
    let json = render_pilot_summary_json(
        &[],
        PilotSummaryContext {
            config: None,
            language_routes: Some(&plain),
            seam_limit: None,
            repo_exposure_byte_bound: None,
            inventory_evidence_limitations: &[],
            ..pilot_context(&artifacts)
        },
    );
    let parsed: serde_json::Value = serde_json::from_str(&json)
        .map_err(|err| format!("pilot summary JSON must parse: {err}\n{json}"))?;
    assert_eq!(
        parsed["language_routes"],
        serde_json::json!({"state": "not_detected", "routes": []})
    );
    Ok(())
}

#[test]
fn pilot_names_declined_rust_files_in_every_surface() -> Result<(), String> {
    use crate::domain::LanguageId;

    // #9308: a parse limit declined src/deep.rs. Pilot ranked what it could,
    // but the summary must carry the limit in JSON, Markdown and terminal.
    let artifacts = pilot_artifacts();
    let declined = vec![crate::analysis::DeclinedRustFile {
        path: PathBuf::from("src/deep.rs"),
        reason: "static limit rust_nesting_budget: estimated nesting depth 10001 exceeds the 256-level parse budget; parse refused to avoid a stack overflow".to_string(),
    }];
    let routes =
        PilotLanguageRoutes::from_discovered(Path::new("."), true, &[LanguageId::Rust], false, &[])
            .with_declined_rust_files(declined);
    let context = PilotSummaryContext {
        config: None,
        language_routes: Some(&routes),
        seam_limit: None,
        repo_exposure_byte_bound: None,
        inventory_evidence_limitations: &[],
        ..pilot_context(&artifacts)
    };
    let json = render_pilot_summary_json(&[], context);
    let parsed: serde_json::Value = serde_json::from_str(&json)
        .map_err(|err| format!("pilot summary JSON must parse: {err}\n{json}"))?;
    assert_eq!(parsed["declined_rust_files"]["file_count"], 1, "{json}");
    assert_eq!(
        parsed["declined_rust_files"]["files"][0]["path"],
        "src/deep.rs"
    );
    assert!(
        parsed["declined_rust_files"]["files"][0]["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("rust_nesting_budget")),
        "{json}"
    );
    let md = render_pilot_summary_md(&[], context);
    assert!(
        md.contains("## Rust Files Declined By A Parse Limit"),
        "{md}"
    );
    assert!(md.contains("src/deep.rs"), "{md}");
    let terminal = render_pilot_terminal(&[], context);
    assert!(
        terminal.contains("Rust files declined by a parse limit:"),
        "{terminal}"
    );
    assert!(terminal.contains("src/deep.rs"), "{terminal}");

    // Nothing declined: the JSON shape is unchanged.
    let plain =
        PilotLanguageRoutes::from_discovered(Path::new("."), true, &[LanguageId::Rust], false, &[]);
    let json = render_pilot_summary_json(
        &[],
        PilotSummaryContext {
            config: None,
            language_routes: Some(&plain),
            seam_limit: None,
            repo_exposure_byte_bound: None,
            inventory_evidence_limitations: &[],
            ..pilot_context(&artifacts)
        },
    );
    let parsed: serde_json::Value = serde_json::from_str(&json)
        .map_err(|err| format!("pilot summary JSON must parse: {err}\n{json}"))?;
    assert!(parsed.get("declined_rust_files").is_none(), "{json}");
    Ok(())
}

#[test]
fn enabled_perl_keeps_fact_packet_prerequisites_in_all_renderers() -> Result<(), String> {
    use crate::domain::LanguageId;

    if !LanguageId::Perl.is_available() {
        return Ok(());
    }
    let artifacts = pilot_artifacts();
    let files = discovered_files(&[(LanguageId::Perl, "lib/App.pm")]);
    let routes = PilotLanguageRoutes::from_discovered(
        Path::new("."),
        false,
        &[LanguageId::Rust, LanguageId::Perl],
        false,
        &files,
    );
    let prerequisite = LanguageId::Perl
        .enable_prerequisite()
        .ok_or("Perl must have an enable prerequisite")?;
    assert_eq!(routes.routes[0].guidance, Some(prerequisite.clone()));
    let context = PilotSummaryContext {
        config: None,
        language_routes: Some(&routes),
        seam_limit: None,
        repo_exposure_byte_bound: None,
        ..pilot_context(&artifacts)
    };
    let terminal = render_pilot_terminal(&[], context);
    assert!(terminal.contains(&prerequisite), "{terminal}");
    let md = render_pilot_summary_md(&[], context);
    assert!(md.contains(&prerequisite), "{md}");
    let json = render_pilot_summary_json(&[], context);
    let parsed: serde_json::Value = serde_json::from_str(&json)
        .map_err(|err| format!("pilot summary JSON must parse: {err}\n{json}"))?;
    assert_eq!(
        parsed["language_routes"]["routes"][0]["guidance"],
        prerequisite
    );
    Ok(())
}

#[test]
fn explicitly_disabled_typescript_invents_no_rebuild_step() -> Result<(), String> {
    use crate::domain::LanguageId;

    if LanguageId::TypeScript.is_available() {
        return Ok(());
    }
    let artifacts = pilot_artifacts();
    let files = discovered_files(&[(LanguageId::TypeScript, "web/c.ts")]);
    let routes = PilotLanguageRoutes::from_discovered(
        Path::new("."),
        false,
        &[LanguageId::Rust],
        false,
        &files,
    );
    assert_eq!(routes.routes[0].guidance, None);
    let context = PilotSummaryContext {
        config: None,
        language_routes: Some(&routes),
        seam_limit: None,
        repo_exposure_byte_bound: None,
        ..pilot_context(&artifacts)
    };
    let notice = LanguageId::TypeScript
        .unavailable_adapter_notice()
        .ok_or("an unavailable adapter must have a notice")?;
    let terminal = render_pilot_terminal(&[], context);
    assert!(!terminal.contains(&notice), "{terminal}");
    let md = render_pilot_summary_md(&[], context);
    assert!(!md.contains(&notice), "{md}");
    let json = render_pilot_summary_json(&[], context);
    let parsed: serde_json::Value = serde_json::from_str(&json)
        .map_err(|err| format!("pilot summary JSON must parse: {err}\n{json}"))?;
    assert!(parsed["language_routes"]["routes"][0]["guidance"].is_null());
    Ok(())
}

#[test]
fn pilot_strongly_gripped_rust_keeps_supplementary_language_follow_up() -> Result<(), String> {
    use super::language_routes::PilotLanguageRoutesState;
    use crate::domain::LanguageId;

    let artifacts = pilot_artifacts();
    let entries = [classified_in_owner(
        SeamGripClass::StronglyGripped,
        "src/pricing.rs",
        "pricing::discount",
        12,
    )];
    assert!(!entries.is_empty());
    assert!(top_actionable_seams(&entries, 5, None, None).is_empty());
    assert_eq!(withheld_static_limitations(&entries), 0);
    let files = discovered_files(&[(LanguageId::TypeScript, "web/pricing.ts")]);
    let routes = PilotLanguageRoutes::from_discovered(
        Path::new("."),
        !entries.is_empty(),
        &[LanguageId::Rust, LanguageId::TypeScript],
        false,
        &files,
    )
    .with_unanalyzed(Vec::new(), true);
    assert_eq!(routes.state, PilotLanguageRoutesState::Supplementary);
    assert!(routes.required().is_none());
    assert_eq!(routes.routes.len(), 1);
    assert_eq!(routes.routes[0].file_count, 1);
    let context = PilotSummaryContext {
        config: None,
        language_routes: Some(&routes),
        ..pilot_context(&artifacts)
    };
    let terminal = render_pilot_terminal(&entries, context);
    let md = render_pilot_summary_md(&entries, context);
    for text in [&terminal, &md] {
        assert!(!text.contains("so there is no test to add"), "{text}");
        assert!(!text.contains("After adding one focused test"), "{text}");
        assert!(!text.contains("ripr outcome --before"), "{text}");
    }
    assert!(
        md.contains("Actionable seams in the Rust files: 0 total"),
        "the Rust scan ran and its zero remains measured: {md}"
    );
    if LanguageId::TypeScript.is_available() {
        let check = route_command();
        assert!(routes.routes[0].enabled);
        assert!(!routes.routes[0].blocked_by_work_tree);
        assert_eq!(routes.routes[0].command.as_deref(), Some(check.as_str()));
        assert!(
            terminal.ends_with(&format!(
                "Next, analyze the changed code in these languages:\n  {check}\n"
            )),
            "{terminal}"
        );
        assert!(
            md.contains("Analyze the changed code in the languages outside the Rust seam scan"),
            "{md}"
        );
        assert!(md.contains(&format!("```bash\n{check}\n```")), "{md}");
        let blocked = routes
            .clone()
            .with_check_blocker(Path::new("."), CheckBlocker::NotWorkTree);
        assert!(blocked.routes[0].blocked_by_work_tree);
        assert!(blocked.routes[0].command.is_none());
        assert!(PilotLanguageRoutes::commands(&blocked.routes).is_empty());
        assert_eq!(blocked.routes[0].route(), "needs_git_work_tree");
        let blocked_context = PilotSummaryContext {
            config: None,
            language_routes: Some(&blocked),
            ..context
        };
        for text in [
            render_pilot_terminal(&entries, blocked_context),
            render_pilot_summary_md(&entries, blocked_context),
        ] {
            assert!(text.contains("commit the files there"), "{text}");
            // The saved-patch remedy includes the bare check as a prefix;
            // reject a runnable bare check, not its valid --diff alternative.
            assert!(text.contains(&format!("`{check} --diff PATH`")), "{text}");
            assert!(!text.lines().any(|line| line.trim() == check), "{text}");
            assert!(!text.contains(&format!("route: {check}\n")), "{text}");
            assert!(!text.contains(&format!("- Route: `{check}`")), "{text}");
            assert!(!text.contains("Next, analyze the changed code"), "{text}");
        }
        let blocked_json = render_pilot_summary_json(&entries, blocked_context);
        let blocked_json: serde_json::Value = serde_json::from_str(&blocked_json)
            .map_err(|err| format!("blocked summary JSON must parse: {err}\n{blocked_json}"))?;
        assert_eq!(blocked_json["language_routes"]["state"], "supplementary");
        let blocked_route = &blocked_json["language_routes"]["routes"][0];
        assert_eq!(blocked_route["language"], "typescript");
        assert_eq!(blocked_route["file_count"], 1);
        assert_eq!(blocked_route["enabled"], true);
        assert_eq!(blocked_route["route"], "needs_git_work_tree");
        assert!(blocked_route["command"].is_null());
    } else {
        for text in [&terminal, &md] {
            assert!(
                text.contains("No follow-up command applies: this ripr binary cannot analyze the languages listed above."),
                "{text}"
            );
            assert!(!text.contains(&route_command()), "{text}");
        }
    }
    let json = render_pilot_summary_json(&entries, context);
    let parsed: serde_json::Value = serde_json::from_str(&json)
        .map_err(|err| format!("pilot summary JSON must parse: {err}\n{json}"))?;
    assert_eq!(parsed["language_routes"]["state"], "supplementary");
    assert_eq!(parsed["top_actionable_seams"], serde_json::json!([]));
    assert_eq!(parsed["actionable_seams_total"], 0);

    // A route disclosure must not erase the existing Rust recovery action.
    let limit = crate::analysis::SeamLimitInfo {
        analyzed: 1,
        total: 3,
        source: crate::analysis::SeamLimitSource::Configured,
    };
    let limited_context = PilotSummaryContext {
        config: None,
        seam_limit: Some(&limit),
        ..context
    };
    for text in [
        render_pilot_terminal(&entries, limited_context),
        render_pilot_summary_md(&entries, limited_context),
    ] {
        assert!(
            text.contains("2 of 3 were not checked and may hold gaps"),
            "{text}"
        );
        assert!(!text.contains("Next, analyze the changed code"), "{text}");
        assert!(!text.contains("After adding one focused test"), "{text}");
    }
    let withheld = [classified_in_owner(
        SeamGripClass::Opaque,
        "src/pricing.rs",
        "pricing::discount",
        12,
    )];
    assert_eq!(withheld_static_limitations(&withheld), 1);
    for text in [
        render_pilot_terminal(&withheld, context),
        render_pilot_summary_md(&withheld, context),
    ] {
        assert!(
            text.contains("which step ripr could not work out"),
            "{text}"
        );
        assert!(
            !text.contains("Analyze the changed code in the languages"),
            "{text}"
        );
        assert!(!text.contains("Next, analyze the changed code"), "{text}");
    }
    Ok(())
}

#[test]
fn pilot_mixed_scope_keeps_incomplete_counts_and_follow_up() -> Result<(), String> {
    use super::commands::has_repair_route;
    use super::language_routes::PilotLanguageRoutesState;
    use crate::domain::LanguageId;

    let artifacts = pilot_artifacts();
    let limitation = AnalysisLimitation::new(
        AnalysisLimitationKind::ProducerFailure,
        AnalysisStage::LanguageAdapter,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::InspectFailure,
            "Inspect the unavailable path-dependency graph.",
        )?,
    );
    let change = changed("src/pricing.rs", 12).with_scope_limitations(vec![PilotScopeLimitation {
        limitation,
        recovery_root: None,
    }]);
    assert_eq!(change.scope_limitations().len(), 1);
    let files = discovered_files(&[(LanguageId::TypeScript, "web/pricing.ts")]);
    for (class, expected_total, expected_state, typescript_enabled) in [
        (
            Some(SeamGripClass::StronglyGripped),
            0,
            PilotLanguageRoutesState::Supplementary,
            true,
        ),
        (
            Some(SeamGripClass::Ungripped),
            1,
            PilotLanguageRoutesState::Supplementary,
            true,
        ),
        (None, 0, PilotLanguageRoutesState::Required, true),
        (None, 0, PilotLanguageRoutesState::Required, false),
    ] {
        // A changed Rust constant can produce no seam, while the TS file
        // makes the route Required. That does not clear its package limit.
        let entries: Vec<_> = class
            .into_iter()
            .map(|class| classified_in_owner(class, "src/pricing.rs", "pricing::discount", 12))
            .collect();
        assert_eq!(entries.is_empty(), class.is_none());
        assert_eq!(
            top_actionable_seams(&entries, 5, None, None).len(),
            expected_total
        );
        assert_eq!(withheld_static_limitations(&entries), 0);
        assert!(entries.iter().all(|entry| !has_repair_route(entry, None)));
        let enabled: &[LanguageId] = if typescript_enabled {
            &[LanguageId::Rust, LanguageId::TypeScript]
        } else {
            &[LanguageId::Rust]
        };
        let routes = PilotLanguageRoutes::from_discovered(
            Path::new("."),
            !entries.is_empty(),
            enabled,
            false,
            &files,
        )
        .with_unanalyzed(Vec::new(), true);
        assert_eq!(routes.state, expected_state);
        assert_eq!(routes.required().is_some(), class.is_none());
        let context = PilotSummaryContext {
            config: None,
            current_change: Some(&change),
            language_routes: Some(&routes),
            ..pilot_context(&artifacts)
        };
        let json = render_pilot_summary_json(&entries, context);
        let parsed: serde_json::Value = serde_json::from_str(&json)
            .map_err(|err| format!("pilot summary JSON must parse: {err}\n{json}"))?;
        assert_eq!(parsed["analysis_status"], "incomplete");
        assert_eq!(parsed["actionable_seams_total"], expected_total);
        assert_eq!(parsed["actionable_seams_total_is_lower_bound"], true);
        assert_eq!(parsed["language_routes"]["state"], expected_state.as_str());
        let route = &parsed["language_routes"]["routes"][0];
        assert_eq!(route["language"], "typescript");
        assert_eq!(route["file_count"], 1);
        assert_eq!(
            route["enabled"],
            typescript_enabled && LanguageId::TypeScript.is_available()
        );
        assert_eq!(
            route["command"].as_str(),
            routes.routes[0].command.as_deref()
        );
        assert!(parsed["next"]["repair_command"].is_null());
        assert!(parsed["next"]["after_snapshot_command"].is_null());
        assert!(parsed["next"]["outcome_command"].is_null());
        assert!(parsed["next"].get("before_snapshot_command").is_none());
        let terminal = render_pilot_terminal(&entries, context);
        let md = render_pilot_summary_md(&entries, context);
        assert!(
            md.contains(&format!(
                "Actionable seams in the Rust files: at least {expected_total}"
            )),
            "{md}"
        );
        if expected_total > 0 {
            assert!(
                terminal.contains("at least 1 gap to fix in the Rust files"),
                "{terminal}"
            );
        }
        assert!(
            terminal.contains("Not scanned by pilot (it scans Rust):\n  typescript: 1 file"),
            "{terminal}"
        );
        assert!(
            md.contains("## Languages Outside The Rust Seam Scan\n\n- `typescript`: 1 file"),
            "{md}"
        );
        for text in [&terminal, &md] {
            assert!(
                text.contains("no snapshot comparison applies yet"),
                "{text}"
            );
            assert!(!text.contains("in the whole repo"), "{text}");
            assert!(!text.contains("so there is no test to add"), "{text}");
            assert!(!text.contains("Next, analyze the changed code"), "{text}");
            assert!(!text.contains("analyze the TypeScript diff"), "{text}");
            assert!(!text.contains("Analyze the TypeScript diff"), "{text}");
            assert!(!text.contains("ripr outcome --before"), "{text}");
            if let Some(command) = routes.routes[0].command.as_deref() {
                assert!(!text.contains(command), "{text}");
                assert!(
                    text.contains("check route withheld until analysis scope is complete"),
                    "{text}"
                );
                assert!(!text.contains("run the command below"), "{text}");
                if !typescript_enabled {
                    assert!(
                        text.contains("not enabled in ripr.toml [languages]"),
                        "{text}"
                    );
                }
            }
        }
        if class.is_none() && typescript_enabled && LanguageId::TypeScript.is_available() {
            let blocked = routes
                .clone()
                .with_check_blocker(Path::new("."), CheckBlocker::NotWorkTree);
            assert!(blocked.routes[0].command.is_none());
            let blocked_context = PilotSummaryContext {
                config: None,
                language_routes: Some(&blocked),
                ..context
            };
            let check = route_command();
            for text in [
                render_pilot_terminal(&entries, blocked_context),
                render_pilot_summary_md(&entries, blocked_context),
            ] {
                assert!(text.contains(&format!("`{check} --diff PATH`")), "{text}");
                assert!(!text.contains(&format!("route: {check}\n")), "{text}");
                assert!(!text.contains(&format!("- Route: `{check}`")), "{text}");
                assert!(
                    text.contains("no snapshot comparison applies yet"),
                    "{text}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn pilot_supplementary_routes_preserve_rust_and_python_repair_priority() -> Result<(), String> {
    use super::commands::has_repair_route;
    use super::language_routes::PilotLanguageRoutesState;
    use crate::domain::LanguageId;

    let artifacts = pilot_artifacts();
    let rust = [route_ready_entry(&["tests/pricing.rs"])];
    assert!(has_repair_route(&rust[0], None));
    assert_eq!(top_actionable_seams(&rust, 5, None, None).len(), 1);
    let python = python_first_use();
    assert!(python.top_repair_card.is_some());
    let files = discovered_files(&[
        (LanguageId::TypeScript, "web/pricing.ts"),
        (LanguageId::Python, "pricing/__init__.py"),
    ]);
    let routes = PilotLanguageRoutes::from_discovered(
        Path::new("."),
        !rust.is_empty(),
        &[LanguageId::Rust, LanguageId::TypeScript, LanguageId::Python],
        false,
        &files,
    )
    .with_unanalyzed(Vec::new(), true);
    assert_eq!(routes.state, PilotLanguageRoutesState::Supplementary);
    let context = PilotSummaryContext {
        config: None,
        language_routes: Some(&routes),
        ..pilot_context_with_python(&artifacts, &python)
    };
    let rust_command = format!(
        "ripr agent repair --root {} --seam-id {} --phase before",
        crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(".")),
        rust[0].seam.id().as_str()
    );
    let terminal = render_pilot_terminal(&rust, context);
    assert!(
        terminal.contains(&format!("  1. {rust_command}\n")),
        "{terminal}"
    );
    assert!(
        !terminal.contains("Next, analyze the changed code"),
        "{terminal}"
    );
    let md = render_pilot_summary_md(&rust, context);
    let next = md
        .split("## Next Commands")
        .nth(1)
        .ok_or_else(|| format!("missing Next Commands: {md}"))?;
    assert!(next.contains(&rust_command), "{next}");
    assert!(!next.contains("ripr first-pr"), "{next}");
    assert!(!next.contains("ripr check --root"), "{next}");

    let gripped = [classified_in_owner(
        SeamGripClass::StronglyGripped,
        "src/pricing.rs",
        "pricing::discount",
        12,
    )];
    assert!(top_actionable_seams(&gripped, 5, None, None).is_empty());
    let terminal = render_pilot_terminal(&gripped, context);
    assert!(
        terminal.contains("Next, in order:\n  1. ripr first-pr"),
        "{terminal}"
    );
    assert!(
        !terminal.contains("Next, analyze the changed code"),
        "{terminal}"
    );
    assert!(terminal.contains("  typescript:"), "{terminal}");
    assert!(!terminal.contains("  python:"), "{terminal}");
    let md = render_pilot_summary_md(&gripped, context);
    let next = md
        .split("## Next Commands")
        .nth(1)
        .ok_or_else(|| format!("missing Next Commands: {md}"))?;
    assert!(next.contains("ripr first-pr"), "{next}");
    assert!(!next.contains("ripr check --root"), "{next}");
    assert!(!next.contains("ripr outcome"), "{next}");
    Ok(())
}

#[test]
fn pilot_renderers_disclose_language_routes_with_or_without_rust_seams() -> Result<(), String> {
    use crate::domain::LanguageId;

    let artifacts = pilot_artifacts();
    let files = discovered_files(&[
        (LanguageId::TypeScript, "web/c.ts"),
        (LanguageId::Perl, "lib/App.pm"),
    ]);
    let root = Path::new(".");

    // Rust seams exist: terminal and Markdown disclose the unrouted files as
    // scope evidence instead of presenting the Rust-only ranking as complete,
    // and JSON lists the routes as supplementary.
    let entries = [
        classified_with(
            SeamGripClass::WeaklyGripped,
            "src/pricing.rs",
            88,
            vec![missing()],
            vec![related_test()],
        ),
        classified_in_owner(SeamGripClass::WeaklyGripped, "src/tax.rs", "tax::rate", 42),
    ];
    let supplementary =
        PilotLanguageRoutes::from_discovered(root, true, &[LanguageId::Rust], false, &files);
    let no_change = PilotCurrentChange::NoChange {
        base: None,
        working_tree: false,
        untracked_diff_only: Box::new([]),
    };
    let with_routes = PilotSummaryContext {
        config: None,
        language_routes: Some(&supplementary),
        current_change: Some(&no_change),
        seam_limit: None,
        repo_exposure_byte_bound: None,
        inventory_evidence_limitations: &[],
        ..pilot_context(&artifacts)
    };
    let terminal = render_pilot_terminal(&entries, with_routes);
    assert_ne!(
        terminal,
        render_pilot_terminal(&entries, pilot_context(&artifacts))
    );
    assert!(
        terminal.contains(
            "gaps to fix in the Rust files; pilot did not scan 1 TypeScript file, 1 Perl file"
        ),
        "{terminal}"
    );
    assert!(
        terminal.contains("Not scanned by pilot (it scans Rust):\n  typescript: 1 file"),
        "{terminal}"
    );
    assert!(!terminal.contains("to fix in the whole repo"), "{terminal}");
    assert!(
        terminal.contains("scope: the repository's Rust files"),
        "terminal scope must not claim the unrouted languages: {terminal}"
    );
    let md = render_pilot_summary_md(&entries, with_routes);
    assert_ne!(
        md,
        render_pilot_summary_md(&entries, pilot_context(&artifacts))
    );
    assert!(md.contains("- Actionable seams in the Rust files:"), "{md}");
    assert!(
        md.contains("- Scope: the repository's Rust files"),
        "Markdown scope must not claim the unrouted languages: {md}"
    );
    assert!(
        md.contains("## Languages Outside The Rust Seam Scan")
            && md.contains("- `typescript`: 1 file")
            && md.contains("- `perl`: 1 file"),
        "{md}"
    );
    let json = render_pilot_summary_json(&entries, with_routes);
    assert!(json.contains("\"state\": \"supplementary\""), "{json}");
    assert!(json.contains("\"language\": \"typescript\""), "{json}");
    let parsed: serde_json::Value = serde_json::from_str(&json)
        .map_err(|err| format!("pilot summary JSON must parse: {err}\n{json}"))?;
    assert_eq!(parsed["language_routes"]["routes"][1]["language"], "perl");

    // No Rust seams: every surface names the routes and none reads as clean.
    let required =
        PilotLanguageRoutes::from_discovered(root, false, &[LanguageId::Rust], false, &files);
    let context = PilotSummaryContext {
        config: None,
        language_routes: Some(&required),
        seam_limit: None,
        repo_exposure_byte_bound: None,
        inventory_evidence_limitations: &[],
        ..pilot_context(&artifacts)
    };
    let terminal = render_pilot_terminal(&[], context);
    assert!(
        !terminal.contains("none ranked by the default pilot policy"),
        "{terminal}"
    );
    let no_rust_required = required.clone().with_unanalyzed(Vec::new(), false);
    let no_rust_terminal = render_pilot_terminal(
        &[],
        PilotSummaryContext {
            config: None,
            language_routes: Some(&no_rust_required),
            current_change: Some(&no_change),
            ..context
        },
    );
    assert!(
        no_rust_terminal.contains("scope: no repository-wide ranking"),
        "a no-Rust route must not claim a Rust inspection: {no_rust_terminal}"
    );
    // #17401: with a change, the change-first line must not say "gaps in
    // Rust code ... rank first" for a repository that has no Rust code.
    let change = changed("pricing.py", 2);
    let no_rust_changed = PilotSummaryContext {
        config: None,
        language_routes: Some(&no_rust_required),
        current_change: Some(&change),
        ..context
    };
    let terminal_changed = render_pilot_terminal(&[], no_rust_changed);
    let md_changed = render_pilot_summary_md(&[], no_rust_changed);
    for text in [&terminal_changed, &md_changed] {
        assert!(
            text.contains("change-first (no Rust code here for pilot to rank;")
                && !text.contains("in Rust code on lines changed")
                && !text.contains("Rust seams on lines changed"),
            "{text}"
        );
    }
    let md = render_pilot_summary_md(&[], context);
    assert!(
        md.contains("## Languages Outside The Rust Seam Scan"),
        "{md}"
    );
    if let Some(notice) = LanguageId::TypeScript.unavailable_adapter_notice() {
        // #4252: a Rust-only build discloses scope but invents no setup step
        // after an explicit opt-out.
        assert!(!terminal.contains(&notice), "{terminal}");
        assert!(!md.contains(&notice), "{md}");
        if !LanguageId::Perl.is_available() {
            // Neither discovered language is analyzable: no command at all.
            assert!(!terminal.contains("route: ripr check"), "{terminal}");
            assert!(
                terminal.ends_with("No follow-up command applies: this ripr binary cannot analyze the languages listed above.\n"),
                "{terminal}"
            );
            assert!(!md.contains("```bash"), "{md}");
        }
    } else {
        // Available but not enabled: the languages section still names the
        // check route, but `ripr check` skips it until `[languages] enabled`
        // includes it, so the headline stays none (#7665).
        assert!(
            terminal.contains(&format!("typescript: 1 file (preview; turn it on in ripr.toml [languages] to check it)\n    route: {}\n", route_command())),
            "{terminal}"
        );
        let disabled_guidance = required
            .routes
            .iter()
            .find(|route| route.language == LanguageId::TypeScript)
            .and_then(|route| route.guidance.clone());
        if let Some(guidance) = disabled_guidance {
            assert!(
                terminal.contains(&format!("    {guidance}\n")),
                "{terminal}"
            );
        }
        assert!(
            terminal.contains(
                "none: pilot found no gaps in the Rust code it checked; see the other languages below"
            ),
            "{terminal}"
        );
        assert!(
            !terminal.contains("analyze the TypeScript diff:"),
            "{terminal}"
        );
        assert!(
            terminal.ends_with(&format!(
                "Next, analyze the changed code in these languages:\n  {}\n",
                route_command()
            )),
            "{terminal}"
        );
        assert!(
            !md.contains(&format!(
                "Analyze the TypeScript diff: `{}`",
                route_command()
            )),
            "{md}"
        );
        assert!(
            md.contains(&format!("```bash\n{}\n```", route_command())),
            "{md}"
        );

        let enabled_ts = PilotLanguageRoutes::from_discovered(
            root,
            false,
            &[LanguageId::Rust, LanguageId::TypeScript],
            false,
            &files,
        );
        let enabled_context = PilotSummaryContext {
            config: None,
            language_routes: Some(&enabled_ts),
            seam_limit: None,
            repo_exposure_byte_bound: None,
            inventory_evidence_limitations: &[],
            ..pilot_context(&artifacts)
        };
        let enabled_terminal = render_pilot_terminal(&[], enabled_context);
        assert!(
            enabled_terminal.contains(&format!(
                "Top recommendation:\n  analyze the TypeScript diff: {}\n",
                route_command()
            )),
            "{enabled_terminal}"
        );
        assert!(
            !enabled_terminal.contains(
                "none: pilot found no gaps in the Rust code it checked; see the other languages below"
            ),
            "{enabled_terminal}"
        );
        let enabled_md = render_pilot_summary_md(&[], enabled_context);
        assert!(
            enabled_md.contains(&format!(
                "Analyze the TypeScript diff: `{}`",
                route_command()
            )),
            "{enabled_md}"
        );
    }
    assert!(!terminal.contains("ripr outcome --before"), "{terminal}");
    assert!(!md.contains("ripr outcome --before"), "{md}");
    let json = render_pilot_summary_json(&[], context);
    assert!(json.contains("\"state\": \"required\""), "{json}");
    if let Some(notice) = LanguageId::Perl.unavailable_adapter_notice() {
        assert!(
            terminal.contains("perl: 1 file (not available in this build)\n"),
            "{terminal}"
        );
        assert!(!terminal.contains(&notice), "{terminal}");
        assert!(!md.contains(&notice), "{md}");
    }

    // Only unavailable languages: no runnable command is invented.
    if !LanguageId::Perl.is_available() {
        let perl_only = PilotLanguageRoutes::from_discovered(
            root,
            false,
            &[LanguageId::Rust],
            false,
            &discovered_files(&[(LanguageId::Perl, "lib/App.pm")]),
        );
        let context = PilotSummaryContext {
            config: None,
            language_routes: Some(&perl_only),
            seam_limit: None,
            repo_exposure_byte_bound: None,
            inventory_evidence_limitations: &[],
            ..pilot_context(&artifacts)
        };
        let terminal = render_pilot_terminal(&[], context);
        assert!(
            terminal.contains(
                "none: pilot found no gaps in the Rust code it checked; see the other languages below"
            ),
            "unavailable-only languages keep the none headline:\n{terminal}"
        );
        assert!(
            terminal.ends_with("No follow-up command applies: this ripr binary cannot analyze the languages listed above.\n"),
            "{terminal}"
        );
        let md = render_pilot_summary_md(&[], context);
        assert!(md.ends_with("No follow-up command applies: this ripr binary cannot analyze the languages listed above.\n"), "{md}");
        assert!(!md.contains("```bash"), "{md}");
    }
    Ok(())
}

/// #11297: a repo with no Rust source must not get the "no gaps in the Rust
/// code" sentence, while one that has Rust source keeps it.
#[test]
#[cfg(feature = "lang-python")]
fn pilot_omits_rust_gap_sentence_when_repo_has_no_rust() -> Result<(), String> {
    use crate::domain::LanguageId;

    let artifacts = pilot_artifacts();
    let files = discovered_files(&[(LanguageId::Python, "src/pricing.py")]);
    let build = |rust_source_present: bool| {
        PilotLanguageRoutes::from_discovered(
            Path::new("."),
            false,
            &[LanguageId::Python],
            false,
            &files,
        )
        .with_unanalyzed(Vec::new(), rust_source_present)
    };
    let render = |routes: &PilotLanguageRoutes| {
        render_pilot_terminal(
            &[],
            PilotSummaryContext {
                config: None,
                language_routes: Some(routes),
                ..pilot_context(&artifacts)
            },
        )
    };

    let python_only = render(&build(false));
    assert!(
        python_only.contains("analyze the Python diff:"),
        "{python_only}"
    );
    assert!(
        !python_only.contains("Rust code it checked"),
        "{python_only}"
    );
    assert!(!python_only.contains("no gaps"), "{python_only}");

    let python_only_md = render_pilot_summary_md(
        &[],
        PilotSummaryContext {
            config: None,
            language_routes: Some(&build(false)),
            ..pilot_context(&artifacts)
        },
    );
    assert!(
        python_only_md.contains("Pilot found no Rust code to scan"),
        "Markdown must match terminal no-Rust wording (#11297):\n{python_only_md}"
    );
    assert!(
        !python_only_md.contains("found none in this repository"),
        "{python_only_md}"
    );

    let with_rust = render(&build(true));
    assert!(with_rust.contains("Rust code it checked"), "{with_rust}");
    Ok(())
}

/// #7665: a Python-only repo with no Rust seam and no repair card used to
/// headline `Top recommendation: none` even though `ripr check` is the
/// supported route. The headline names that route; JSON `language_routes`
/// and `current_change.top_recommendation_in_change` stay as they were.
#[test]
#[cfg(feature = "lang-python")]
fn pilot_headline_names_supported_language_check_route_when_no_rust_seams() -> Result<(), String> {
    use crate::domain::LanguageId;

    let artifacts = pilot_artifacts();
    let files = discovered_files(&[(LanguageId::Python, "src/pricing.py")]);
    let routes = PilotLanguageRoutes::from_discovered(
        Path::new("."),
        false,
        &[LanguageId::Python],
        false,
        &files,
    );
    let python = PilotPythonFirstUse {
        status: super::types::PilotPythonFirstUseStatus::NoPythonFindings,
        findings_total: 0,
        repair_cards_total: 0,
        limitation_count: 0,
        analysis_error: None,
        top_repair_card: None,
    };
    let command = route_command();
    let context = PilotSummaryContext {
        config: None,
        language_routes: Some(&routes),
        python_first_use: Some(&python),
        ..pilot_context(&artifacts)
    };

    let terminal = render_pilot_terminal(&[], context);
    let headline = format!("analyze the Python diff: {command}");
    assert!(
        terminal.contains(&format!("Top recommendation:\n  {headline}\n")),
        "supported-language headline must lead with the check route, not none:\n{terminal}"
    );
    assert!(
        !terminal.contains(
            "none: pilot found no gaps in the Rust code it checked; see the other languages below"
        ),
        "headline must not read as an empty recommendation:\n{terminal}"
    );
    assert!(
        terminal.contains(
            "(pilot found no gaps in the Rust code it checked; see the other languages below)"
        ),
        "Rust-scan explanation stays secondary:\n{terminal}"
    );
    assert!(
        !terminal.contains("no_python_findings") && !terminal.contains("findings: 0"),
        "unscanned Python must not read as 'no findings' (#11297):\n{terminal}"
    );
    assert!(
        terminal.contains(&format!(
            "python: 1 file (preview; run the command below to check the diff)\n    route: {command}\n"
        )),
        "{terminal}"
    );
    assert!(
        terminal.contains("Next, analyze the changed code in these languages:"),
        "{terminal}"
    );

    let md = render_pilot_summary_md(&[], context);
    assert!(
        md.contains(&format!("Analyze the Python diff: `{command}`")),
        "{md}"
    );
    assert!(
        md.contains("Pilot ranks Rust seams and found none in this repository. This is not a clean result for the languages listed under Languages Outside The Rust Seam Scan."),
        "{md}"
    );
    assert!(
        !md.contains("## Python Preview First Use"),
        "unscanned Python must not get a preview section in Markdown (#11297):\n{md}"
    );
    assert!(
        !md.contains("no_python_findings"),
        "unscanned Python must not read as 'no findings' in Markdown (#11297):\n{md}"
    );

    let json = render_pilot_summary_json(&[], context);
    let parsed: serde_json::Value = serde_json::from_str(&json)
        .map_err(|err| format!("pilot summary JSON must parse: {err}\n{json}"))?;
    assert!(
        parsed.get("top_recommendation").is_none(),
        "schema must not grow a top_recommendation field: {json}"
    );
    assert_eq!(parsed["language_routes"]["state"], "required");
    assert_eq!(parsed["language_routes"]["routes"][0]["language"], "python");
    assert_eq!(parsed["language_routes"]["routes"][0]["command"], command);
    assert_eq!(parsed["python_first_use"]["status"], "no_python_findings");
    assert_eq!(parsed["current_change"], serde_json::Value::Null);
    assert!(parsed["next"]["repair_command"].is_null(), "{json}");

    // A repair card still outranks the language-route headline.
    let carded = python_first_use();
    let carded_context = PilotSummaryContext {
        config: None,
        language_routes: Some(&routes),
        ..pilot_context_with_python(&artifacts, &carded)
    };
    let carded_terminal = render_pilot_terminal(&[], carded_context);
    assert!(
        !carded_terminal.contains(&headline),
        "a Python repair card remains the top recommendation:\n{carded_terminal}"
    );
    assert!(
        carded_terminal.contains("Top recommendation:\n  language: python (preview)"),
        "{carded_terminal}"
    );

    // Disabled TypeScript still lists the check route below, but must not
    // headline "analyze the TypeScript diff": check skips it until enabled.
    let ts_files = discovered_files(&[(LanguageId::TypeScript, "web/c.ts")]);
    let disabled_ts = PilotLanguageRoutes::from_discovered(
        Path::new("."),
        false,
        &[LanguageId::Rust],
        false,
        &ts_files,
    );
    if LanguageId::TypeScript.is_available() {
        assert!(
            disabled_ts.supported_headline_route().is_none(),
            "{disabled_ts:?}"
        );
        let disabled_context = PilotSummaryContext {
            config: None,
            language_routes: Some(&disabled_ts),
            seam_limit: None,
            repo_exposure_byte_bound: None,
            inventory_evidence_limitations: &[],
            ..pilot_context(&artifacts)
        };
        let disabled_terminal = render_pilot_terminal(&[], disabled_context);
        assert!(
            disabled_terminal.contains(
                "none: pilot found no gaps in the Rust code it checked; see the other languages below"
            ),
            "{disabled_terminal}"
        );
        assert!(
            !disabled_terminal.contains("analyze the TypeScript diff:"),
            "{disabled_terminal}"
        );
    }

    // Mixed: TypeScript is first in route order but disabled; enabled Python
    // must headline, not the disabled TypeScript check command.
    let mixed_files = discovered_files(&[
        (LanguageId::TypeScript, "web/c.ts"),
        (LanguageId::Python, "src/pricing.py"),
    ]);
    let mixed = PilotLanguageRoutes::from_discovered(
        Path::new("."),
        false,
        &[LanguageId::Python],
        false,
        &mixed_files,
    );
    let Some((headline_route, _)) = mixed.supported_headline_route() else {
        return Err(
            "enabled Python is the supported headline when TypeScript is disabled".to_string(),
        );
    };
    assert_eq!(headline_route.language, LanguageId::Python);
    let mixed_context = PilotSummaryContext {
        config: None,
        language_routes: Some(&mixed),
        python_first_use: Some(&python),
        ..pilot_context(&artifacts)
    };
    let mixed_terminal = render_pilot_terminal(&[], mixed_context);
    assert!(
        mixed_terminal.contains(&format!("Top recommendation:\n  {headline}\n")),
        "{mixed_terminal}"
    );
    assert!(
        !mixed_terminal.contains("analyze the TypeScript diff:"),
        "{mixed_terminal}"
    );
    Ok(())
}

/// #11297 / #10773: Markdown hides the Python preview when Python is listed
/// as not scanned, but still renders it after a successful selected-diff run.
#[test]
#[cfg(feature = "lang-python")]
fn pilot_markdown_python_preview_matches_terminal_unscanned_gate() -> Result<(), String> {
    use super::language_routes::PilotLanguageRoutesState;
    use super::types::PilotPythonFirstUseStatus;
    use crate::domain::LanguageId;

    let artifacts = pilot_artifacts();
    let files = discovered_files(&[(LanguageId::Python, "src/pricing.py")]);
    let routes = PilotLanguageRoutes::from_discovered(
        Path::new("."),
        false,
        &[LanguageId::Python],
        false,
        &files,
    );
    let unscanned = PilotPythonFirstUse {
        status: PilotPythonFirstUseStatus::NoPythonFindings,
        findings_total: 0,
        repair_cards_total: 0,
        limitation_count: 0,
        analysis_error: None,
        top_repair_card: None,
    };
    let unscanned_context = PilotSummaryContext {
        config: None,
        language_routes: Some(&routes),
        python_first_use: Some(&unscanned),
        ..pilot_context(&artifacts)
    };
    let terminal_before = render_pilot_terminal(&[], unscanned_context);
    let md = render_pilot_summary_md(&[], unscanned_context);
    assert!(
        !md.contains("## Python Preview First Use") && !md.contains("no_python_findings"),
        "Markdown must not imply a clean Python bill when unscanned:\n{md}"
    );
    let terminal_after = render_pilot_terminal(&[], unscanned_context);
    assert_eq!(
        terminal_before, terminal_after,
        "terminal output must stay unchanged by Markdown-only gating"
    );

    let analyzed = PilotPythonFirstUse {
        status: PilotPythonFirstUseStatus::NoRepairCards,
        findings_total: 1,
        repair_cards_total: 0,
        limitation_count: 0,
        analysis_error: None,
        top_repair_card: None,
    };
    let rust_entries = [classified_with(
        SeamGripClass::WeaklyGripped,
        "src/pricing.rs",
        88,
        vec![missing()],
        vec![related_test()],
    )];
    assert!(!top_actionable_seams(&rust_entries, 5, None, None).is_empty());
    let supplementary = PilotLanguageRoutes::from_discovered(
        Path::new("."),
        !rust_entries.is_empty(),
        &[LanguageId::Rust, LanguageId::Python],
        false,
        &files,
    )
    .with_unanalyzed(Vec::new(), true);
    assert_eq!(supplementary.state, PilotLanguageRoutesState::Supplementary);
    assert!(supplementary.required().is_none());
    let analyzed_context = PilotSummaryContext {
        config: None,
        language_routes: Some(&supplementary),
        python_first_use: Some(&analyzed),
        ..pilot_context(&artifacts)
    };
    let analyzed_terminal = render_pilot_terminal(&rust_entries, analyzed_context);
    assert!(
        analyzed_terminal.contains("gap to fix in the Rust files")
            && !analyzed_terminal.contains("to fix in the whole repo"),
        "a diff-first Python preview must not widen the Rust count to the whole repo:\n{analyzed_terminal}"
    );
    assert!(
        !analyzed_terminal.contains("Not scanned by pilot"),
        "positive analyzed Python must not be listed as unscanned:\n{analyzed_terminal}"
    );
    let analyzed_md = render_pilot_summary_md(&rust_entries, analyzed_context);
    assert!(
        analyzed_md.contains("- Actionable seams in the Rust files:"),
        "the Markdown count must remain scoped to the Rust seams:\n{analyzed_md}"
    );
    assert!(
        analyzed_md.contains("## Python Preview First Use")
            && analyzed_md.contains("- Result: Python findings exist, but none is ready to repair"),
        "successful selected-diff zero still renders in Markdown:\n{analyzed_md}"
    );
    Ok(())
}

/// rc rehearsal (py-pricing): with no Rust seam, a Python repair card was
/// the top recommendation but the closing block said `ripr check`, which only
/// leads back to pilot. The closing block now names the card's route:
/// `ripr first-pr` before the edit (it names the receipt command, and stops
/// selecting the gap once the edit closes it), the test edit, the card's
/// verify command, and the receipt command. A card that carries its own
/// receipt command skips first-pr.
#[test]
fn pilot_terminal_next_follows_the_python_repair_card_route() -> Result<(), String> {
    use crate::domain::LanguageId;

    let artifacts = pilot_artifacts();
    let python = python_first_use();
    let files = discovered_files(&[(LanguageId::Python, "pricing/__init__.py")]);
    let routes = PilotLanguageRoutes::from_discovered(
        Path::new("."),
        false,
        &[LanguageId::Python],
        false,
        &files,
    );
    let first_pr = format!(
        "ripr first-pr --root {}",
        crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root("."))
    );
    for language_routes in [None, Some(&routes)] {
        let context = PilotSummaryContext {
            config: None,
            language_routes,
            ..pilot_context_with_python(&artifacts, &python)
        };
        let terminal = render_pilot_terminal(&[], context);
        let expected = format!(
            "Next, in order:\n  1. {first_pr} (names this gap's receipt command; run any regeneration command it prints first)\n  2. strengthen test_calculate_discount_above_threshold in tests/test_pricing.py (test files only): Assert the owner result or effect at the boundary `amount == threshold`.\n  3. pytest tests/test_pricing.py::test_calculate_discount_above_threshold\n  4. run the receipt command step 1 printed\n"
        );
        assert!(terminal.ends_with(&expected), "{terminal}");
        assert!(
            !terminal.contains("Next, analyze the changed code"),
            "{terminal}"
        );
        assert!(!terminal.contains("ripr outcome --before"), "{terminal}");
        let md = render_pilot_summary_md(&[], context);
        let next = md
            .split("## Next Commands")
            .nth(1)
            .ok_or_else(|| format!("missing Next Commands: {md}"))?;
        assert!(
            next.contains(&format!(
                "```bash\n{first_pr}\npytest tests/test_pricing.py::test_calculate_discount_above_threshold\n```"
            )),
            "{next}"
        );
        assert!(!next.contains("ripr check --root"), "{next}");
    }

    // A card that carries its own receipt command uses it directly.
    let mut carded = python_first_use();
    if let Some(card) = carded.top_repair_card.as_mut() {
        card.receipt_command = Some("ripr receipt write --gap g --status not_run".to_string());
    }
    let context = pilot_context_with_python(&artifacts, &carded);
    let terminal = render_pilot_terminal(&[], context);
    assert!(
        terminal.ends_with("  2. pytest tests/test_pricing.py::test_calculate_discount_above_threshold\n  3. ripr receipt write --gap g --status not_run\n"),
        "{terminal}"
    );
    assert!(!terminal.contains("ripr first-pr --root"), "{terminal}");
    let md = render_pilot_summary_md(&[], context);
    assert!(
        md.contains("```bash\npytest tests/test_pricing.py::test_calculate_discount_above_threshold\nripr receipt write --gap g --status not_run\n```"),
        "{md}"
    );
    Ok(())
}

/// #9857: the scope line names the seam owners the recommendation below it
/// actually is. A Python-only run (empty Rust ranking, Python repair card
/// leading) must not claim only Rust seams ranked; a ranked Rust seam keeps
/// the historical wording even when a Python card exists.
#[test]
fn pilot_scope_line_names_the_language_actually_ranked() {
    let artifacts = pilot_artifacts();
    let python = python_first_use();
    let change = changed("pricing.py", 2);

    // Empty Rust ranking + a leading Python repair card: Python ranked.
    let context = PilotSummaryContext {
        config: None,
        current_change: Some(&change),
        ..pilot_context_with_python(&artifacts, &python)
    };
    let terminal = render_pilot_terminal(&[], context);
    assert!(
        terminal.contains(
            "  scope: change-first (gaps in python (preview) code on lines changed since origin/main rank first)\n"
        ),
        "Python-only scope must name python, not Rust:\n{terminal}"
    );
    let md = render_pilot_summary_md(&[], context);
    assert!(
        md.contains(
            "- Scope: change-first (python (preview) seams on lines changed since `origin/main` rank first)\n"
        ),
        "Python-only scope must name python, not Rust:\n{md}"
    );

    // A ranked Rust seam owns the recommendation: the scope keeps the
    // historical Rust label even though a Python card also exists.
    let entries = [classified_with(
        SeamGripClass::WeaklyGripped,
        "src/pricing.rs",
        88,
        vec![missing()],
        vec![related_test()],
    )];
    let context = PilotSummaryContext {
        config: None,
        current_change: Some(&change),
        ..pilot_context_with_python(&artifacts, &python)
    };
    let terminal = render_pilot_terminal(&entries, context);
    assert!(
        terminal.contains(
            "  scope: change-first (gaps in Rust code on lines changed since origin/main rank first)\n"
        ),
        "a ranked Rust seam keeps the Rust scope label:\n{terminal}"
    );
    let md = render_pilot_summary_md(&entries, context);
    assert!(
        md.contains(
            "- Scope: change-first (Rust seams on lines changed since `origin/main` rank first)\n"
        ),
        "a ranked Rust seam keeps the Rust scope label:\n{md}"
    );

    // No Python card (no Python findings): an empty Rust ranking keeps the
    // historical label, which the none-explanation lines below still use.
    let no_python = PilotPythonFirstUse {
        status: super::types::PilotPythonFirstUseStatus::NoPythonFindings,
        findings_total: 0,
        repair_cards_total: 0,
        limitation_count: 0,
        analysis_error: None,
        top_repair_card: None,
    };
    let context = PilotSummaryContext {
        config: None,
        current_change: Some(&change),
        ..pilot_context_with_python(&artifacts, &no_python)
    };
    let terminal = render_pilot_terminal(&[], context);
    assert!(
        terminal.contains(
            "  scope: change-first (gaps in Rust code on lines changed since origin/main rank first)\n"
        ),
        "no Python card keeps the Rust scope label:\n{terminal}"
    );
}

/// A `-U0` unified diff that changes `line` of `file`, as the default
/// `ripr check` diff loader produces it.
fn one_line_diff(file: &str, line: usize) -> String {
    format!(
        "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -{line} +{line} @@\n-    amount > discount_threshold\n+    amount >= discount_threshold\n"
    )
}

fn changed(file: &str, line: usize) -> PilotCurrentChange {
    changed_lines(&[(file, line)])
}

fn changed_lines(lines: &[(&str, usize)]) -> PilotCurrentChange {
    // One section per file, as git writes it: a path repeated across sections
    // is a patch series whose coordinates the parser refuses (#15268).
    let mut diff = String::new();
    let mut seen: Vec<&str> = Vec::new();
    for (file, _) in lines {
        if seen.contains(file) {
            continue;
        }
        seen.push(file);
        let mut hunks = lines
            .iter()
            .filter(|(other, _)| other == file)
            .map(|(_, line)| *line)
            .collect::<Vec<_>>();
        hunks.sort_unstable();
        hunks.dedup();
        let mut section = one_line_diff(file, hunks[0]);
        for line in &hunks[1..] {
            let full = one_line_diff(file, *line);
            let hunk_start = full.find("@@").unwrap_or(0);
            section.push_str(&full[hunk_start..]);
        }
        diff.push_str(&section);
    }
    PilotCurrentChange::from_diff_text(Path::new("."), Some("origin/main".to_string()), &diff)
}

fn assert_change_membership(
    change: &PilotCurrentChange,
    in_change: &[&ClassifiedSeam],
    out_of_change: &[&ClassifiedSeam],
) {
    for entry in in_change {
        assert!(
            change.touches(entry),
            "expected in-change {}:{}",
            display_path(entry.seam.file()),
            entry.seam.display_line()
        );
    }
    for entry in out_of_change {
        assert!(
            !change.touches(entry),
            "expected out-of-change {}:{}",
            display_path(entry.seam.file()),
            entry.seam.display_line()
        );
    }
}

#[test]
fn seam_budget_keeps_only_actionable_changed_seams() {
    let change = changed("src/a.rs", 10);
    let changed_actionable =
        classified_with(SeamGripClass::WeaklyGripped, "src/a.rs", 10, vec![], vec![]);
    let changed_solved = classified_with(
        SeamGripClass::StronglyGripped,
        "src/a.rs",
        10,
        vec![],
        vec![],
    );
    let untouched_actionable =
        classified_with(SeamGripClass::WeaklyGripped, "src/b.rs", 10, vec![], vec![]);
    assert!(change.touches(&changed_solved));
    assert!(change.keeps_past_budget(&changed_actionable));
    // A solved changed seam must not take a budget slot from an actionable
    // seam: with budget 1 it would leave pilot nothing to recommend.
    assert!(!change.keeps_past_budget(&changed_solved));
    assert!(!change.keeps_past_budget(&untouched_actionable));
}

/// #6943: the change's seams classified past the inventory seam limit join
/// the ranked population only when they are on a changed line and were not
/// already classified.
#[test]
fn change_seams_cut_by_the_inventory_limit_are_added_once() {
    let diff = format!(
        "{}diff --git a/README.md b/README.md\n--- a/README.md\n+++ b/README.md\n@@ -1 +1 @@\n-a\n+b\n",
        one_line_diff("src/a.rs", 10)
    );
    let change =
        PilotCurrentChange::from_diff_text(Path::new("."), Some("origin/main".to_string()), &diff);
    assert_eq!(change.changed_rust_files(), [PathBuf::from("src/a.rs")]);
    // Stable path text escapes `%`; the inventory needs the on-disk name.
    assert_eq!(
        changed("src/100%.rs", 1).changed_rust_files(),
        [PathBuf::from("src/100%.rs")]
    );
    assert!(
        PilotCurrentChange::from_diff_text(Path::new("."), None, "")
            .changed_rust_files()
            .is_empty()
    );

    let kept = classified_with(SeamGripClass::WeaklyGripped, "src/b.rs", 3, vec![], vec![]);
    let already = classified_with(SeamGripClass::WeaklyGripped, "src/a.rs", 10, vec![], vec![]);
    let mut classified = vec![kept, already.clone()];
    let cut_on_change = ClassifiedSeam {
        seam: RepoSeam::new(
            "src/a.rs",
            "pricing::other_total",
            SeamKind::PredicateBoundary,
            105,
            10,
            "other >= operand",
            RequiredDiscriminator::BoundaryValue {
                description: "other >= operand".to_string(),
            },
            ExpectedSink::ReturnValue,
        ),
        ..classified_with(SeamGripClass::Ungripped, "src/a.rs", 10, vec![], vec![])
    };
    let cut_off_change = classified_with(SeamGripClass::Ungripped, "src/a.rs", 40, vec![], vec![]);
    let added = change.add_cut_seams(
        &mut classified,
        vec![already, cut_on_change.clone(), cut_off_change],
    );
    assert_eq!(added, 1);
    assert_eq!(classified.len(), 3);
    assert_ne!(classified[1].seam.id(), cut_on_change.seam.id());
    assert_eq!(classified[2].seam.id(), cut_on_change.seam.id());
}

/// #6943: folding the change's own classification decides whether the
/// seam-limit caveat on the change still applies.
#[test]
fn folding_the_classified_change_keeps_the_caveat_only_when_it_can_hold() {
    let limit = || {
        Some(crate::analysis::SeamLimitInfo {
            analyzed: 1,
            total: 5,
            source: crate::analysis::SeamLimitSource::Default,
        })
    };
    let rust_change = changed("src/a.rs", 10);
    let on_change = classified_with(SeamGripClass::Ungripped, "src/a.rs", 10, vec![], vec![]);

    // Classified: the cut seam joins, counts as analyzed, and the caveat goes.
    let (mut classified, mut inventory_limit) = (Vec::new(), limit());
    let folded = rust_change.fold_classified_change(
        &mut classified,
        &mut inventory_limit,
        Some(Ok(ClassifiedChangeReport {
            classified: vec![on_change],
            absent_file_limitations: Vec::new(),
            evidence_limitations: Vec::new(),
        })),
    );
    assert_eq!(
        (folded.added, folded.caveat_limit, folded.error),
        (1, None, None)
    );
    assert_eq!(folded.absent_file_limitations, Some(Vec::new()));
    assert_eq!(classified.len(), 1);
    assert_eq!(
        inventory_limit.as_ref().map(|limit| limit.analyzed),
        Some(2)
    );

    // When every cut seam was on the change, nothing is left unanalyzed.
    let (mut classified, mut inventory_limit) = (Vec::new(), limit());
    if let Some(limit) = inventory_limit.as_mut() {
        limit.total = 2;
    }
    rust_change.fold_classified_change(
        &mut classified,
        &mut inventory_limit,
        Some(Ok(ClassifiedChangeReport {
            classified: vec![classified_with(
                SeamGripClass::Ungripped,
                "src/a.rs",
                10,
                vec![],
                vec![],
            )],
            absent_file_limitations: Vec::new(),
            evidence_limitations: Vec::new(),
        })),
    );
    assert_eq!(inventory_limit, None);

    // Failed: nothing joins and the caveat cites the inventory's limit.
    let (mut classified, mut inventory_limit) = (Vec::new(), limit());
    let folded = rust_change.fold_classified_change(
        &mut classified,
        &mut inventory_limit,
        Some(Err("late".to_string())),
    );
    assert_eq!(folded.added, 0);
    assert_eq!(folded.caveat_limit.map(|limit| limit.analyzed), Some(1));
    assert_eq!(folded.error.as_deref(), Some("late"));
    assert_eq!(folded.absent_file_limitations, None);
    assert!(classified.is_empty());

    // Not run on a Rust change (the limit did not fire): the caveat stays
    // whenever there is a limit to cite.
    let (mut classified, mut inventory_limit) = (Vec::new(), limit());
    let folded = rust_change.fold_classified_change(&mut classified, &mut inventory_limit, None);
    assert_eq!(folded.caveat_limit.map(|limit| limit.total), Some(5));
    assert_eq!(folded.absent_file_limitations, None);

    // A change with no Rust file: pilot ranks Rust seams only, so the limit
    // cannot hide a seam on it.
    let docs_change = changed("README.md", 1);
    let (mut classified, mut inventory_limit) = (Vec::new(), limit());
    let folded = docs_change.fold_classified_change(&mut classified, &mut inventory_limit, None);
    assert_eq!(folded.caveat_limit, None);
}

/// #13340: a change classification whose evidence warm failed must not read as a
/// completed analysis. The unarmed control classifies real evidence first, so the
/// fixture demonstrably reaches the walk; the armed run then keeps the seam-limit
/// caveat and names the pass-wide `producer_failure` in every pilot rendering.
#[test]
fn failed_evidence_warm_in_change_classification_is_disclosed_and_keeps_the_caveat()
-> Result<(), String> {
    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("clock before UNIX_EPOCH: {err}"))?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "ripr-pilot-failed-warm-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(dir.join("src")).map_err(|err| format!("create src: {err}"))?;
    std::fs::create_dir_all(dir.join("tests")).map_err(|err| format!("create tests: {err}"))?;
    let fixture = Fixture(dir);
    let root = fixture.0.as_path();
    let write = |relative: &str, text: &str| {
        std::fs::write(root.join(relative), text).map_err(|err| format!("write {relative}: {err}"))
    };
    write(
        "Cargo.toml",
        "[package]\nname = 'failed-warm-fixture'\nversion = '0.1.0'\n\n[workspace]\n",
    )?;
    write("src/lib.rs", "pub mod pricing;\n")?;
    write(
        "src/pricing.rs",
        "pub fn discounted_total(amount: i32, threshold: i32) -> i32 {\n    if amount >= threshold { amount - 10 } else { amount }\n}\n",
    )?;
    write(
        "tests/pricing.rs",
        "#[test]\nfn discounted_total_applies_at_threshold() {\n    assert_eq!(failed_warm_fixture::pricing::discounted_total(100, 100), 90);\n}\n",
    )?;

    let config = crate::config::RiprConfig::default();
    let changed_files = [PathBuf::from("src/pricing.rs")];
    let classify = || {
        crate::analysis::classify_seams_in_files_at_with_config(
            root,
            &config,
            &changed_files,
            &changed_files,
            &|_| true,
        )
    };
    let artifacts = pilot_artifacts();
    // Fold one classification into a change whose inventory seam limit cut
    // exactly the seams on the change, and render it every way pilot does.
    let fold_and_render = |report: ClassifiedChangeReport| -> Result<_, String> {
        let on_change = changed("src/pricing.rs", 2);
        let cut = report
            .classified
            .iter()
            .filter(|entry| on_change.touches(entry))
            .count();
        assert!(cut > 0, "fixture must classify a seam on the changed line");
        let mut classified = Vec::new();
        let mut limit = Some(crate::analysis::SeamLimitInfo {
            analyzed: 0,
            total: cut,
            source: crate::analysis::SeamLimitSource::Default,
        });
        let folded =
            on_change.fold_classified_change(&mut classified, &mut limit, Some(Ok(report)));
        let caveat = folded.caveat_limit;
        let change = on_change
            .clone()
            .with_evidence_limitations(folded.evidence_limitations)
            .with_seams_counted(&classified, caveat);
        let mut context = pilot_context(&artifacts);
        context.current_change = Some(&change);
        let json: serde_json::Value =
            serde_json::from_str(&render_pilot_summary_json(&classified, context))
                .map_err(|error| error.to_string())?;
        let texts = [
            render_pilot_terminal(&classified, context),
            render_pilot_summary_md(&classified, context),
        ];
        Ok((
            limit.is_some(),
            change.seams().and_then(|seams| seams.unanalyzed),
            change.evidence_limitations().len(),
            json,
            texts,
        ))
    };
    let disclosure = |line: &str| {
        line.to_lowercase()
            .contains("current change limitation: producer_failure: part of the analysis failed.")
    };

    // Control, unarmed: real evidence clears the caveat and says nothing.
    let (limit_kept, unanalyzed, count, json, texts) = fold_and_render(classify()?)?;
    assert!(!limit_kept, "a complete classification clears the limit");
    assert_eq!(unanalyzed, None);
    assert_eq!(count, 0);
    assert!(json["current_change"].get("evidence_limitations").is_none());
    for text in &texts {
        assert!(!text.contains("producer_failure"), "{text}");
    }

    // Armed: the same fixture now carries the pass-wide failure.
    let failed = {
        let _armed = crate::analysis::test_grip_evidence::WarmPanicGuard::arm(1);
        classify()?
    };
    assert_eq!(failed.evidence_limitations.len(), 1);
    let (limit_kept, unanalyzed, count, json, texts) = fold_and_render(failed)?;
    assert!(limit_kept, "a failed warm must not clear the seam limit");
    assert!(
        unanalyzed.is_some_and(|(analyzed, total)| analyzed == 0 && total > 0),
        "the seam-limit caveat stays and the cut seams do not count as analyzed: {unanalyzed:?}"
    );
    assert_eq!(count, 1);
    assert_eq!(
        json["current_change"]["evidence_limitations"],
        serde_json::json!(["producer_failure"])
    );
    assert_eq!(
        json["current_change"]["actionable_seams_in_change"], 0,
        "opaque stand-ins are never an actionable repair signal"
    );
    for text in &texts {
        assert!(text.lines().any(disclosure), "{text}");
    }
    Ok(())
}

/// #13340: a failed inventory evidence warm is disclosed by the pilot summary
/// JSON, Markdown and terminal. The unarmed control runs on a separate root first
/// (the cache replays healthy walks); armed runs use fresh roots with arm(1) and
/// arm(2). A healthy run carries no trace of the field.
#[test]
fn failed_inventory_evidence_warm_is_disclosed_in_every_pilot_rendering() -> Result<(), String> {
    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let fixture = |label: &str| -> Result<Fixture, String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|err| format!("clock before UNIX_EPOCH: {err}"))?
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "ripr-pilot-inventory-warm-{label}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(dir.join("src")).map_err(|err| format!("create src: {err}"))?;
        std::fs::create_dir_all(dir.join("tests")).map_err(|err| format!("create tests: {err}"))?;
        let fixture = Fixture(dir);
        let write = |relative: &str, text: &str| {
            std::fs::write(fixture.0.join(relative), text)
                .map_err(|err| format!("write {relative}: {err}"))
        };
        write(
            "Cargo.toml",
            "[package]\nname = 'inventory-warm-fixture'\nversion = '0.1.0'\n\n[workspace]\n",
        )?;
        write("src/lib.rs", "pub mod pricing;\n")?;
        write(
            "src/pricing.rs",
            "pub fn discounted_total(amount: i32, threshold: i32) -> i32 {\n    if amount >= threshold { amount - 10 } else { amount }\n}\n",
        )?;
        write(
            "tests/pricing.rs",
            "#[test]\nfn discounted_total_applies_at_threshold() {\n    assert_eq!(inventory_warm_fixture::pricing::discounted_total(100, 100), 90);\n}\n",
        )?;
        Ok(fixture)
    };
    let config = crate::config::RiprConfig::default();
    let changed_files = [PathBuf::from("src/pricing.rs")];
    let artifacts = pilot_artifacts();
    let render = |root: &Path| -> Result<_, String> {
        let report = crate::analysis::classify_seams_in_files_at_with_config(
            root,
            &config,
            &changed_files,
            &changed_files,
            &|_| true,
        )?;
        let mut context = pilot_context(&artifacts);
        context.inventory_evidence_limitations = &report.evidence_limitations;
        let json_text = render_pilot_summary_json(&report.classified, context);
        let json: serde_json::Value =
            serde_json::from_str(&json_text).map_err(|error| error.to_string())?;
        let texts = [
            render_pilot_terminal(&report.classified, context),
            render_pilot_summary_md(&report.classified, context),
        ];
        Ok((report.evidence_limitations.len(), json_text, json, texts))
    };

    // Control, unarmed, on its own root: nothing is disclosed anywhere.
    let healthy_root = fixture("healthy")?;
    let (count, healthy_text, healthy, texts) = render(&healthy_root.0)?;
    assert_eq!(count, 0);
    assert!(healthy.get("inventory_evidence_limitations").is_none());
    assert!(!healthy_text.contains("producer_failure"), "{healthy_text}");
    for text in &texts {
        assert!(
            !text.to_lowercase().contains("inventory limitation"),
            "{text}"
        );
        assert!(!text.contains("producer_failure"), "{text}");
    }

    // Armed on fresh roots, at two distinct warm points.
    for point in [1, 2] {
        let root = fixture(&format!("armed{point}"))?;
        let _armed = crate::analysis::test_grip_evidence::WarmPanicGuard::arm(point);
        let (count, _, json, texts) = render(&root.0)?;
        assert_eq!(count, 1, "arm({point}) must fail the warm");
        let entries = json["inventory_evidence_limitations"]
            .as_array()
            .ok_or_else(|| format!("expected the array: {json}"))?;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0]["category"], "producer_failure");
        assert_eq!(entries[0]["scope"], "pass_wide");
        assert!(entries[0]["producer_stage"].is_string(), "{}", entries[0]);
        assert!(entries[0]["repair_route"].is_string(), "{}", entries[0]);
        assert_eq!(
            json["top_actionable_seams"],
            serde_json::json!([]),
            "opaque stand-ins are never an actionable repair signal"
        );
        for text in &texts {
            assert!(
                text.to_lowercase().contains(
                    "inventory limitation: producer_failure: part of the analysis failed;"
                ),
                "{text}"
            );
        }
    }
    Ok(())
}

/// Supply a typed producer fact while keeping the output oracle literal.
fn missing_changed_file_limitation() -> Result<AnalysisLimitation, String> {
    AnalysisLimitation::new(
        AnalysisLimitationKind::ChangedFileAbsentFromWorktree,
        AnalysisStage::LanguageAdapter,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::Retry,
            "Restore src/z_hidden.rs, then re-run the analysis.",
        )?,
    )
    .with_path("src/z_hidden.rs")
}

#[test]
fn pilot_current_change_preserves_absent_file_coverage_through_empty_and_mixed_supplements()
-> Result<(), String> {
    for mixed in [false, true] {
        let change = changed("src/y_present.rs", 10);
        let mut classified = Vec::new();
        let mut inventory_limit = Some(crate::analysis::SeamLimitInfo {
            analyzed: 1,
            total: 5,
            source: crate::analysis::SeamLimitSource::Default,
        });
        let supplement = if mixed {
            vec![classified_with(
                SeamGripClass::Ungripped,
                "src/y_present.rs",
                10,
                vec![],
                vec![],
            )]
        } else {
            Vec::new()
        };
        let folded = change.fold_classified_change(
            &mut classified,
            &mut inventory_limit,
            Some(Ok(ClassifiedChangeReport {
                classified: supplement,
                absent_file_limitations: vec![missing_changed_file_limitation()?],
                evidence_limitations: Vec::new(),
            })),
        );
        assert_eq!(folded.added, usize::from(mixed));
        assert_eq!(folded.caveat_limit, None);
        assert_eq!(folded.error, None);
        let change = change.with_absent_file_limitations(folded.absent_file_limitations);
        assert_eq!(inventory_limit.as_ref().map(|limit| limit.total), Some(5));
        let limitations = change
            .absent_file_limitations()
            .ok_or("coverage discarded")?;
        assert_eq!(limitations.len(), 1);
        assert_eq!(
            limitations[0].kind,
            AnalysisLimitationKind::ChangedFileAbsentFromWorktree
        );
        assert_eq!(limitations[0].path.as_deref(), Some("src/z_hidden.rs"));

        // A later successful presence check replaces the earlier missing fact.
        let recovered = change.fold_classified_change(
            &mut classified,
            &mut inventory_limit,
            Some(Ok(ClassifiedChangeReport {
                classified: Vec::new(),
                absent_file_limitations: Vec::new(),
                evidence_limitations: Vec::new(),
            })),
        );
        let recovered = change.with_absent_file_limitations(recovered.absent_file_limitations);
        assert_eq!(recovered.absent_file_limitations(), Some([].as_slice()));
    }
    Ok(())
}

#[test]
fn pilot_renderers_disclose_absent_changed_files_independently_of_top_recommendation()
-> Result<(), String> {
    let artifacts = pilot_artifacts();
    for top_is_changed in [false, true] {
        let file = if top_is_changed {
            "src/y_present.rs"
        } else {
            "src/elsewhere.rs"
        };
        let entries = [classified_with(
            SeamGripClass::Ungripped,
            file,
            10,
            vec![],
            vec![],
        )];
        let change = changed("src/y_present.rs", 10)
            .with_absent_file_limitations(Some(vec![missing_changed_file_limitation()?]))
            .with_seams_counted(&entries, None);
        let mut context = pilot_context(&artifacts);
        context.current_change = Some(&change);
        let report: serde_json::Value =
            serde_json::from_str(&render_pilot_summary_json(&entries, context))
                .map_err(|error| error.to_string())?;
        assert_eq!(
            report["current_change"]["absent_changed_files"],
            serde_json::json!(["src/z_hidden.rs"])
        );
        assert_eq!(
            report["current_change"]["top_recommendation_in_change"],
            top_is_changed
        );
        for text in [
            render_pilot_terminal(&entries, context),
            render_pilot_summary_md(&entries, context),
        ] {
            assert!(
                text.lines().any(|line| {
                    line.contains("changed_file_absent_from_worktree")
                        && line.contains("src/z_hidden.rs")
                        && line.contains("a changed file is absent from the working tree")
                        && line.contains("Restore src/z_hidden.rs, then re-run the analysis.")
                }),
                "{text}"
            );
        }

        for coverage in [None, Some(Vec::new())] {
            let recorded = coverage.is_some();
            let recovered = change.clone().with_absent_file_limitations(coverage);
            // A fresh per-iteration context: the change borrow must not
            // outlive the iteration it was set in.
            let mut context = pilot_context(&artifacts);
            context.current_change = Some(&recovered);
            let report: serde_json::Value =
                serde_json::from_str(&render_pilot_summary_json(&entries, context))
                    .map_err(|error| error.to_string())?;
            if recorded {
                assert_eq!(
                    report["current_change"]["absent_changed_files"],
                    serde_json::json!([])
                );
            } else {
                assert!(
                    report["current_change"]
                        .get("absent_changed_files")
                        .is_none(),
                    "{report:#}"
                );
            }
            for text in [
                render_pilot_terminal(&entries, context),
                render_pilot_summary_md(&entries, context),
            ] {
                assert!(
                    !text.contains("changed_file_absent_from_worktree"),
                    "{text}"
                );
            }
        }
    }
    // Arbitrary valid filename bytes stay exact in JSON and inert in human output.
    let hostile = "src/a`b\n\u{1b}[2J\u{202e}.rs";
    let change = changed("src/y_present.rs", 10).with_absent_file_limitations(Some(vec![
        missing_changed_file_limitation()?.with_path(hostile)?,
    ]));
    let entries = Vec::new();
    let mut context = pilot_context(&artifacts);
    context.current_change = Some(&change);
    let report: serde_json::Value =
        serde_json::from_str(&render_pilot_summary_json(&entries, context))
            .map_err(|error| error.to_string())?;
    assert_eq!(
        report["current_change"]["absent_changed_files"],
        serde_json::json!(["src/a`b\n\u{1b}[2J\u{202e}.rs"])
    );
    let terminal = render_pilot_terminal(&entries, context);
    let markdown = render_pilot_summary_md(&entries, context);
    assert!(
        terminal.contains("src/a`b\\n\\u{1b}[2J\\u{202e}.rs"),
        "{terminal}"
    );
    assert!(
        markdown.contains("``src/a`b \\u{1b}[2J\\u{202e}.rs``"),
        "{markdown}"
    );
    for text in [&terminal, &markdown] {
        assert!(!text.contains('\u{1b}'), "{text}");
        assert!(!text.contains('\u{202e}'), "{text}");
        assert_eq!(text.matches("changed_file_absent_from_worktree").count(), 1);
    }
    Ok(())
}

#[test]
fn pilot_ranking_puts_seams_in_the_current_change_first() {
    // The untouched seam is the better class (weak beats ungripped), so the
    // repo-wide order puts it first.
    let untouched = classified_with(
        SeamGripClass::WeaklyGripped,
        "src/a.rs",
        10,
        vec![missing()],
        vec![related_test()],
    );
    let touched = classified_with(
        SeamGripClass::Ungripped,
        "src/b.rs",
        20,
        Vec::new(),
        Vec::new(),
    );
    let touched_weaker = classified_with(
        SeamGripClass::ReachableUnrevealed,
        "src/b.rs",
        21,
        Vec::new(),
        Vec::new(),
    );
    let entries = [untouched, touched_weaker, touched];
    let order = |ranked: Vec<&ClassifiedSeam>| {
        ranked
            .iter()
            .map(|entry| {
                format!(
                    "{}:{}",
                    display_path(entry.seam.file()),
                    entry.seam.display_line()
                )
            })
            .collect::<Vec<_>>()
    };

    // A diff touching src/b.rs lines 20-21 puts both touched seams first and
    // keeps the existing class order inside that group.
    let diff = format!(
        "{}@@ -21 +21 @@\n-    a\n+    b\n",
        one_line_diff("src/b.rs", 20)
    );
    let change =
        PilotCurrentChange::from_diff_text(Path::new("."), Some("origin/main".to_string()), &diff);
    assert_eq!(
        order(top_actionable_seams(&entries, 5, Some(&change), None)),
        ["src/b.rs:20", "src/b.rs:21", "src/a.rs:10"]
    );

    // A change elsewhere, no change, an unavailable diff and no change data
    // all keep the repo-wide order.
    let repo_wide = ["src/a.rs:10", "src/b.rs:20", "src/b.rs:21"];
    for change in [
        Some(changed("src/other.rs", 20)),
        Some(PilotCurrentChange::from_diff_text(
            Path::new("."),
            Some("origin/main".to_string()),
            "",
        )),
        Some(PilotCurrentChange::from_diff_load(
            Path::new("."),
            Err("not a Git work tree"),
        )),
        None,
    ] {
        assert_eq!(
            order(top_actionable_seams(&entries, 5, change.as_ref(), None)),
            repo_wide,
            "{change:?}"
        );
    }
}

/// #5604: display snippets normalize whitespace and match origins stay
/// at `match` / `=>`; neither is the changed-line coverage range.
#[test]
fn multiline_match_heads_follow_changed_lines_without_moving_seam_identity() -> Result<(), String> {
    let path = PathBuf::from("src/classify.rs");
    let source = "pub fn classify(value: (bool, bool)) -> u8 {\n    match (\n        value.0,\n        value.1,\n    ) {\n        (\n            true,\n            false,\n        ) =>\n            7,\n        _ => 9,\n    }\n}\n";
    for source in [source.to_owned(), source.replace('\n', "\r\n")] {
        for cached in [false, true] {
            let facts = RaRustSyntaxAdapter.summarize_file(&path, &source)?;
            let facts: FileFacts = if cached {
                // The file-fact cache uses this wire boundary. Normalized
                // text must not lose its independent parser-owned range.
                serde_json::from_slice(&serde_json::to_vec(&facts).map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?
            } else {
                facts
            };
            let mut index = RustIndex::default();
            index.extend_functions(facts.functions.clone());
            index.insert_file_only(path.clone(), facts);
            let seams = inventory_seams_from_index(std::slice::from_ref(&path), &index);
            let heads: Vec<_> = seams
                .iter()
                .filter(|seam| seam.kind() == SeamKind::MatchArm)
                .collect();
            // Literal pins from the pre-fix token anchors and documented
            // FNV identity contract; no expected value uses the selector.
            assert_eq!(
                heads
                    .iter()
                    .map(|seam| (seam.display_line(), seam.id().as_str()))
                    .collect::<Vec<_>>(),
                [
                    (2, "e940643c461ff034"),
                    (9, "4ce9196b0fa03e6d"),
                    (11, "4d0e996b0fc0342a"),
                ]
            );
            for (head, expected_lines) in
                heads
                    .iter()
                    .zip([&[2, 3, 4, 5][..], &[6, 7, 8, 9][..], &[11][..]])
            {
                assert_eq!(head.span().is_none(), head.display_line() == 2);
                for line in 1..=14 {
                    let diff = format!(
                        "diff --git a/src/classify.rs b/src/classify.rs\n--- a/src/classify.rs\n+++ b/src/classify.rs\n@@ -{line} +{line} @@\n-old\n+new\n"
                    );
                    let change = PilotCurrentChange::from_diff_text(Path::new("."), None, &diff);
                    assert_eq!(
                        change.touches_seam(head),
                        expected_lines.contains(&line),
                        "head at {}, changed line {line}, cached={cached}",
                        head.display_line()
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
fn multiline_match_guard_lines_exclude_the_arm_body() -> Result<(), String> {
    let path = PathBuf::from("src/guard.rs");
    let source = "pub fn choose(value: u8) -> &'static str {\n    match value {\n        1\n            if value\n                > 0 =>\n        {\n            \" => }\"\n        },\n        _ => \"other\",\n    }\n}\n";
    let facts = RaRustSyntaxAdapter.summarize_file(&path, source)?;
    let mut index = RustIndex::default();
    index.extend_functions(facts.functions.clone());
    index.insert_file_only(path.clone(), facts);
    let seams = inventory_seams_from_index(&[path], &index);
    let arm = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::MatchArm && seam.display_line() == 5)
        .ok_or("missing guarded match arm")?;
    for line in 1..=11 {
        let diff = format!(
            "diff --git a/src/guard.rs b/src/guard.rs\n--- a/src/guard.rs\n+++ b/src/guard.rs\n@@ -{line} +{line} @@\n-old\n+new\n"
        );
        let change = PilotCurrentChange::from_diff_text(Path::new("."), None, &diff);
        assert_eq!(
            change.touches_seam(arm),
            [3, 4, 5].contains(&line),
            "changed line {line}"
        );
    }
    Ok(())
}

#[test]
fn pilot_match_source_lines_preserve_identity_and_refuse_invalid_ranges() -> Result<(), String> {
    let base = seam("src/b.rs", 20, "pattern\n    =>");
    let covered = base.clone().with_source_lines(Some((18, 20)));
    assert_eq!(covered.id(), base.id());
    assert_eq!(covered.display_line(), 20);
    let covered: RepoSeam =
        serde_json::from_slice(&serde_json::to_vec(&covered).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    assert!(changed("src/b.rs", 18).touches_seam(&covered));
    assert!(!changed("src/b.rs", 21).touches_seam(&covered));
    for lines in [None, Some((0, 20)), Some((22, 20))] {
        let fallback = base.clone().with_source_lines(lines);
        assert!(!changed("src/b.rs", 18).touches_seam(&fallback));
        assert!(changed("src/b.rs", 21).touches_seam(&fallback));
        assert!(!changed("src/b.rs", 22).touches_seam(&fallback));
    }
    Ok(())
}

#[test]
fn pilot_current_change_matches_the_seam_span_and_new_side_lines() {
    let multi_line = ClassifiedSeam {
        seam: seam("src/b.rs", 20, "amount\n        >= discount_threshold"),
        ..classified_with(
            SeamGripClass::Ungripped,
            "src/b.rs",
            20,
            Vec::new(),
            Vec::new(),
        )
    };
    // The seam's expression spans lines 20-21; a change on 21 touches it,
    // one on 22 or 19 does not.
    assert!(changed("src/b.rs", 21).touches(&multi_line));
    assert!(!changed("src/b.rs", 22).touches(&multi_line));
    assert!(!changed("src/b.rs", 19).touches(&multi_line));
    // A pure deletion anchors at the new-side line where the removed code was:
    // `+29,0` names the line before the gap, so the anchor is 30 (#13098).
    let deletion = PilotCurrentChange::from_diff_text(
        Path::new("."),
        None,
        "diff --git a/src/b.rs b/src/b.rs\n--- a/src/b.rs\n+++ b/src/b.rs\n@@ -30 +29,0 @@\n-    removed();\n",
    );
    let at_30 = classified_with(
        SeamGripClass::Ungripped,
        "src/b.rs",
        30,
        Vec::new(),
        Vec::new(),
    );
    assert!(deletion.touches(&at_30));
    // The line before the gap is not where the removed code was.
    let at_29 = classified_with(
        SeamGripClass::Ungripped,
        "src/b.rs",
        29,
        Vec::new(),
        Vec::new(),
    );
    assert!(!deletion.touches(&at_29));
    // An absolute root is stripped from seam paths before matching.
    let absolute = PilotCurrentChange::from_diff_text(
        Path::new("/repo"),
        None,
        &one_line_diff("src/b.rs", 20),
    );
    let absolute_seam = classified_with(
        SeamGripClass::Ungripped,
        "/repo/src/b.rs",
        20,
        Vec::new(),
        Vec::new(),
    );
    assert!(absolute.touches(&absolute_seam));
    assert_eq!(absolute.state(), "changed");
}

/// #5309: a change whose seams pilot withholds, whose seams are already
/// gripped, or whose seams a seam limit left unanalyzed must not read as a
/// change with no seams. The counts come from the classified inventory
/// before the pilot budget cut drops the seams pilot cannot recommend.
#[test]
fn pilot_says_why_no_seam_on_the_change_ranks() -> Result<(), String> {
    let artifacts = pilot_artifacts();
    let ranked = classified_with(
        SeamGripClass::WeaklyGripped,
        "src/pricing.rs",
        88,
        vec![missing()],
        vec![related_test()],
    );
    let on_change = |class| classified_with(class, "src/other.rs", 3, Vec::new(), Vec::new());
    let limit = crate::analysis::SeamLimitInfo {
        analyzed: 2000,
        total: 10_000,
        source: crate::analysis::SeamLimitSource::Default,
    };
    let full = crate::analysis::SeamLimitInfo {
        analyzed: 3,
        total: 3,
        source: crate::analysis::SeamLimitSource::Default,
    };
    let render = |inventory: &[ClassifiedSeam],
                  limit: Option<&crate::analysis::SeamLimitInfo>|
     -> Result<(String, String, serde_json::Value), String> {
        let change = changed("src/other.rs", 3).with_seams_counted(inventory, limit);
        let context = PilotSummaryContext {
            config: None,
            current_change: Some(&change),
            ..pilot_context(&artifacts)
        };
        // The pilot budget has already cut the seams pilot cannot rank.
        let entries = [ranked.clone()];
        let json = render_pilot_summary_json(&entries, context);
        let parsed: serde_json::Value = serde_json::from_str(&json)
            .map_err(|err| format!("pilot summary JSON must parse: {err}\n{json}"))?;
        Ok((
            render_pilot_terminal(&entries, context),
            render_pilot_summary_md(&entries, context),
            parsed["current_change"].clone(),
        ))
    };
    let elsewhere = "For the change itself, run";
    let opaque = || on_change(SeamGripClass::Opaque);
    let unknown = || on_change(SeamGripClass::ActivationUnknown);
    let gripped = || on_change(SeamGripClass::StronglyGripped);
    let unseen = "pilot's limit left 8000 of 10000 spots unchecked, so your change may touch spots pilot did not see";
    for (inventory, limit, reason, withheld) in [
        (
            vec![ranked.clone(), opaque()],
            None,
            "Pilot withholds the checked spot on a line changed since origin/main: ripr cannot tell from the code whether a test would notice a change there, so it is not listed as a gap.".to_string(),
            1,
        ),
        (
            vec![ranked.clone(), opaque(), unknown()],
            None,
            "Pilot withholds the 2 checked spots on lines changed since origin/main: ripr cannot tell from the code whether a test would notice a change there, so they are not listed as gaps.".to_string(),
            2,
        ),
        (
            vec![ranked.clone(), unknown(), gripped()],
            None,
            "Pilot withholds 1 of the 2 checked spots on lines changed since origin/main: ripr cannot tell from the code whether a test would notice a change there, so it is not listed as a gap; the other is already gripped, intentional or suppressed.".to_string(),
            1,
        ),
        (
            vec![ranked.clone(), opaque(), unknown(), gripped(), gripped()],
            None,
            "Pilot withholds 2 of the 4 checked spots on lines changed since origin/main: ripr cannot tell from the code whether a test would notice a change there, so they are not listed as gaps; the others are already gripped, intentional or suppressed.".to_string(),
            2,
        ),
        (
            vec![ranked.clone(), gripped()],
            None,
            "The checked spot on a line changed since origin/main has no gap to rank: it is already gripped, intentional or suppressed.".to_string(),
            0,
        ),
        (
            vec![ranked.clone(), gripped(), gripped()],
            None,
            "The 2 checked spots on lines changed since origin/main have no gap to rank: they are already gripped, intentional or suppressed.".to_string(),
            0,
        ),
        // Past the inventory limit, a reason drawn from analyzed seams says
        // it may not be all of them.
        (
            vec![ranked.clone(), opaque()],
            Some(&limit),
            format!("Pilot withholds the checked spot on a line changed since origin/main: ripr cannot tell from the code whether a test would notice a change there, so it is not listed as a gap, but {unseen}."),
            1,
        ),
        (
            vec![ranked.clone(), gripped()],
            Some(&limit),
            format!("The checked spot on a line changed since origin/main has no gap to rank: it is already gripped, intentional or suppressed, but {unseen}."),
            0,
        ),
        (
            vec![ranked.clone()],
            Some(&limit),
            format!("Pilot checked no spot on a line changed since origin/main, but {unseen}."),
            0,
        ),
        // A limit that analyzed every seam is no limit.
        (
            vec![ranked.clone()],
            Some(&full),
            "Pilot checked no spot on a line changed since origin/main.".to_string(),
            0,
        ),
    ] {
        let (terminal, md, json) = render(&inventory, limit)?;
        assert!(
            terminal.contains(&format!(
                "current change: this gap is not on a line you changed. {reason} {elsewhere}"
            )),
            "{terminal}"
        );
        let md_reason = reason.replace("since origin/main", "since `origin/main`");
        assert!(
            md.contains(&format!(
                "- Current change: this gap is not on a line you changed. {md_reason} {elsewhere}"
            )),
            "{md}"
        );
        assert_eq!(json["withheld_seams_in_change"], withheld, "{json}");
        assert_eq!(json["actionable_seams_in_change"], 0, "{json}");
        assert_eq!(json["top_recommendation_in_change"], false, "{json}");
    }
    Ok(())
}

/// #5309: with nothing ranked, the pilot budget may already have dropped
/// the change's withheld seams, so the empty-ranking text cannot count them.
/// The current-change line still says why the change's seams are not ranked.
#[test]
fn pilot_explains_the_change_when_nothing_ranks() {
    let artifacts = pilot_artifacts();
    let opaque = classified_with(
        SeamGripClass::Opaque,
        "src/other.rs",
        3,
        Vec::new(),
        Vec::new(),
    );
    let change = changed("src/other.rs", 3).with_seams_counted(&[opaque], None);
    let context = PilotSummaryContext {
        config: None,
        current_change: Some(&change),
        ..pilot_context(&artifacts)
    };
    let reason = "Pilot withholds the checked spot on a line changed since origin/main: ripr cannot tell from the code whether a test would notice a change there, so it is not listed as a gap.";
    // The budget cut every seam: nothing is left to rank or count.
    let terminal = render_pilot_terminal(&[], context);
    assert!(
        terminal.contains(&format!("  current change: {reason}\n")),
        "{terminal}"
    );
    let md = render_pilot_summary_md(&[], context);
    let md_reason = reason.replace("since origin/main", "since `origin/main`");
    assert!(
        md.contains(&format!("- Current change: {md_reason}\n")),
        "{md}"
    );
    // A change with no analyzed seam and no limit adds nothing.
    let bare = changed("src/other.rs", 3).with_seams_counted(&[], None);
    let context = PilotSummaryContext {
        config: None,
        current_change: Some(&bare),
        ..pilot_context(&artifacts)
    };
    assert!(!render_pilot_terminal(&[], context).contains("current change"));
    assert!(!render_pilot_summary_md(&[], context).contains("Current change"));
}

/// #6944: a change in files the repo inventory leaves out by design names
/// them, also when nothing ranks; the wording says whether they are the
/// whole change.
#[test]
fn pilot_names_changed_files_its_ranking_leaves_out() {
    use crate::analysis::DiffOnlySource;
    let artifacts = pilot_artifacts();
    let diff = |files: &[&str]| {
        files
            .iter()
            .map(|file| one_line_diff(file, 3))
            .collect::<String>()
    };
    let render = |change: &PilotCurrentChange| {
        let context = PilotSummaryContext {
            config: None,
            current_change: Some(change),
            ..pilot_context(&artifacts)
        };
        (
            render_pilot_terminal(&[], context),
            render_pilot_summary_md(&[], context),
        )
    };

    let only_build = PilotCurrentChange::from_diff_text(
        Path::new("."),
        Some("origin/main".to_string()),
        &diff(&["build.rs"]),
    )
    .with_diff_only_files(vec![(
        PathBuf::from("build.rs"),
        DiffOnlySource::BuildScript,
    )])
    .with_seams_counted(&[], None);
    let (terminal, md) = render(&only_build);
    assert!(
        terminal.contains("  current change: Pilot checked no spot on a line changed since origin/main: every changed Rust line is in build.rs, a Cargo build script, which pilot's repo-wide ranking leaves out.\n"),
        "{terminal}"
    );
    assert!(
        md.contains("- Current change: Pilot checked no spot on a line changed since `origin/main`: every changed Rust line is in `build.rs`, a Cargo build script, which pilot's repo-wide ranking leaves out.\n"),
        "{md}"
    );

    let partly = PilotCurrentChange::from_diff_text(
        Path::new("."),
        Some("origin/main".to_string()),
        &diff(&["xtask/src/main.rs", "src/lib.rs"]),
    )
    .with_diff_only_files(vec![(
        PathBuf::from("xtask/src/main.rs"),
        DiffOnlySource::RepoAutomation,
    )])
    .with_seams_counted(&[], None);
    let (terminal, _) = render(&partly);
    assert!(
        terminal.contains("the change includes xtask/src/main.rs, repository automation, which"),
        "{terminal}"
    );

    let several = PilotCurrentChange::from_diff_text(
        Path::new("."),
        Some("origin/main".to_string()),
        &diff(&["build.rs", "xtask/src/main.rs", "src/lib.rs"]),
    )
    .with_diff_only_files(vec![
        (PathBuf::from("build.rs"), DiffOnlySource::BuildScript),
        (
            PathBuf::from("xtask/src/main.rs"),
            DiffOnlySource::RepoAutomation,
        ),
    ])
    .with_seams_counted(&[], None);
    let (terminal, _) = render(&several);
    assert!(
        terminal.contains("the change includes 2 files pilot's repo-wide ranking leaves out, such as build.rs (a Cargo build script)"),
        "{terminal}"
    );

    let only_several = PilotCurrentChange::from_diff_text(
        Path::new("."),
        Some("origin/main".to_string()),
        &diff(&["build.rs", "xtask/src/main.rs"]),
    )
    .with_diff_only_files(vec![
        (PathBuf::from("build.rs"), DiffOnlySource::BuildScript),
        (
            PathBuf::from("xtask/src/main.rs"),
            DiffOnlySource::RepoAutomation,
        ),
    ])
    .with_seams_counted(&[], None);
    let (terminal, _) = render(&only_several);
    assert!(
        terminal.contains("every changed Rust line is in 2 files pilot's repo-wide ranking leaves out, such as build.rs (a Cargo build script)"),
        "{terminal}"
    );

    // A reason drawn from checked spots on the change still names the
    // build script it does not cover.
    let opaque = classified_with(
        SeamGripClass::Opaque,
        "src/lib.rs",
        3,
        Vec::new(),
        Vec::new(),
    );
    let with_seam = PilotCurrentChange::from_diff_text(
        Path::new("."),
        Some("origin/main".to_string()),
        &diff(&["build.rs", "src/lib.rs"]),
    )
    .with_diff_only_files(vec![(
        PathBuf::from("build.rs"),
        DiffOnlySource::BuildScript,
    )])
    .with_seams_counted(&[opaque], None);
    let (terminal, _) = render(&with_seam);
    assert!(
        terminal.contains("so it is not listed as a gap; the change also includes build.rs, a Cargo build script, which pilot's repo-wide ranking leaves out.\n"),
        "{terminal}"
    );

    // #6987: with the seam-limit caveat as well, the diff-only clause comes
    // first and the caveat still closes the sentence.
    let opaque = classified_with(
        SeamGripClass::Opaque,
        "src/lib.rs",
        3,
        Vec::new(),
        Vec::new(),
    );
    let limit = crate::analysis::SeamLimitInfo {
        analyzed: 3,
        total: 7,
        source: crate::analysis::SeamLimitSource::Default,
    };
    let limited = PilotCurrentChange::from_diff_text(
        Path::new("."),
        Some("origin/main".to_string()),
        &diff(&["build.rs", "src/lib.rs"]),
    )
    .with_diff_only_files(vec![(
        PathBuf::from("build.rs"),
        DiffOnlySource::BuildScript,
    )])
    .with_seams_counted(&[opaque], Some(&limit));
    let (terminal, _) = render(&limited);
    assert!(
        terminal.contains("not listed as a gap; the change also includes build.rs, a Cargo build script, which pilot's repo-wide ranking leaves out, but pilot's limit left 4 of 7 spots unchecked, so your change may touch spots pilot did not see.\n"),
        "{terminal}"
    );
}

/// #20892: a changed file pilot never ranks is not covered by an empty
/// ranking, so every close names `ripr check` for it. The same run without
/// such a file keeps its ordinary close.
#[test]
fn pilot_empty_ranking_points_to_check_for_a_changed_file_it_never_ranks() {
    use crate::analysis::DiffOnlySource;
    use crate::domain::LanguageId;
    let artifacts = pilot_artifacts();
    let change = |files: &[&str], build_script: bool, entries: &[ClassifiedSeam]| {
        let diff = files
            .iter()
            .map(|file| one_line_diff(file, 3))
            .collect::<String>();
        let change =
            PilotCurrentChange::from_diff_text(Path::new("."), Some("main".to_string()), &diff);
        let change = if build_script {
            change.with_diff_only_files(vec![(
                PathBuf::from("build.rs"),
                DiffOnlySource::BuildScript,
            )])
        } else {
            change
        };
        change.with_seams_counted(entries, None)
    };
    let build_routes = |discovered: &[(LanguageId, PathBuf)],
                        unanalyzed: Vec<(&'static str, usize)>| {
        PilotLanguageRoutes::from_discovered(
            Path::new("."),
            true,
            &[LanguageId::Rust, LanguageId::TypeScript],
            true,
            discovered,
        )
        .with_unanalyzed(unanalyzed, true)
    };
    let typescript = [(LanguageId::TypeScript, PathBuf::from("a.ts"))];
    let withheld = [classified_with(
        SeamGripClass::Opaque,
        "src/lib.rs",
        3,
        Vec::new(),
        Vec::new(),
    )];
    let none: &[ClassifiedSeam] = &[];
    let whole =
        "Pilot ranked no gap, but it did not check your changed Rust code: run `ripr check --root ";
    let part = "Pilot ranked no gap, but it did not check all of your changed Rust code: run `ripr check --root ";
    // Changed files, seams, routes, the pointer, and the control's close.
    let cases = [
        (
            vec!["build.rs"],
            none,
            None,
            whole,
            "No gap was found, so there is no test to add;",
        ),
        (
            vec!["build.rs", "src/lib.rs"],
            none,
            None,
            part,
            "No gap was found, so there is no test to add;",
        ),
        (
            vec!["build.rs", "src/lib.rs"],
            &withheld[..],
            None,
            part,
            "Nothing to act on yet:",
        ),
        (
            vec!["build.rs"],
            none,
            Some(build_routes(&[], vec![("Go", 2)])),
            whole,
            "No follow-up command applies:",
        ),
        (
            vec!["build.rs"],
            none,
            Some(build_routes(&typescript, Vec::new())),
            whole,
            "",
        ),
    ];
    for (files, entries, routes, pointer, ordinary) in cases {
        for build_script in [true, false] {
            let change = change(files.as_slice(), build_script, entries);
            let context = PilotSummaryContext {
                config: None,
                current_change: Some(&change),
                language_routes: routes.as_ref(),
                ..pilot_context(&artifacts)
            };
            for text in [
                render_pilot_terminal(entries, context),
                render_pilot_summary_md(entries, context),
            ] {
                let close = text
                    .rsplit_once("agent-seam-packets.json")
                    .map_or(text.as_str(), |(_, close)| close);
                assert_eq!(text.contains(pointer), build_script, "{files:?}:\n{text}");
                if ordinary.starts_with("No follow-up") {
                    assert!(
                        close.contains("with their own tests."),
                        "{files:?}:\n{text}"
                    );
                }
                if !ordinary.is_empty() {
                    assert_eq!(
                        close.contains(ordinary),
                        !build_script,
                        "{files:?}:\n{text}"
                    );
                }
            }
            // A seam limit keeps its own close, which does not cover the file.
            let limit = crate::analysis::SeamLimitInfo {
                analyzed: 3,
                total: 7,
                source: crate::analysis::SeamLimitSource::Default,
            };
            let limited = PilotSummaryContext {
                seam_limit: Some(&limit),
                ..context
            };
            for text in [
                render_pilot_terminal(entries, limited),
                render_pilot_summary_md(entries, limited),
            ] {
                assert_eq!(text.contains(pointer), build_script, "{files:?}:\n{text}");
                assert!(
                    text.contains("raise or remove RIPR_PILOT_SEAM_BUDGET"),
                    "{files:?}:\n{text}"
                );
            }
            // So does a declined file, when nothing is withheld.
            let declined = build_routes(&[], Vec::new()).with_declined_rust_files(vec![
                crate::analysis::DeclinedRustFile {
                    path: PathBuf::from("src/deep.rs"),
                    reason: "static limit rust_nesting_budget".to_string(),
                },
            ]);
            let declined = PilotSummaryContext {
                language_routes: Some(&declined),
                ..context
            };
            for text in [
                render_pilot_terminal(none, declined),
                render_pilot_summary_md(none, declined),
            ] {
                assert_eq!(text.contains(pointer), build_script, "{files:?}:\n{text}");
                assert!(
                    text.contains("split them as described"),
                    "{files:?}:\n{text}"
                );
            }
        }
    }
}

#[test]
fn pilot_renderers_say_whether_the_top_recommendation_is_in_the_current_change()
-> Result<(), String> {
    let artifacts = pilot_artifacts();
    let entries = [classified_with(
        SeamGripClass::WeaklyGripped,
        "src/pricing.rs",
        88,
        vec![missing()],
        vec![related_test()],
    )];
    let render = |change: Option<&PilotCurrentChange>| -> Result<_, String> {
        let context = PilotSummaryContext {
            config: None,
            current_change: change,
            ..pilot_context(&artifacts)
        };
        let json = render_pilot_summary_json(&entries, context);
        let parsed: serde_json::Value = serde_json::from_str(&json)
            .map_err(|err| format!("pilot summary JSON must parse: {err}\n{json}"))?;
        Ok((
            render_pilot_terminal(&entries, context),
            render_pilot_summary_md(&entries, context),
            parsed["current_change"].clone(),
        ))
    };

    // The change touches the top seam.
    let (terminal, md, json) = render(Some(&changed("src/pricing.rs", 88)))?;
    assert!(
        terminal.contains(
            "Top recommendation:\n  Picked first because it is on a line you changed and "
        ),
        "{terminal}"
    );
    assert!(
        terminal.contains(
            "  current change: part of it (this gap is on a line changed since origin/main)\n  gap "
        ),
        "{terminal}"
    );
    assert!(
        md.contains("- Current change: part of it (this gap is on a line changed since `origin/main`)\n- Inspected seam: "),
        "{md}"
    );
    assert!(
        md.contains("src/pricing.rs:88 `predicate_boundary` (in your current change)"),
        "{md}"
    );
    assert!(
        !terminal.contains("this gap is not on a line you changed"),
        "{terminal}"
    );
    assert_eq!(
        json,
        serde_json::json!({
            "state": "changed",
            "base": "origin/main",
            "reason": null,
            "actionable_seams_in_change": 1,
            "withheld_seams_in_change": 0,
            "top_recommendation_in_change": true
        })
    );

    // The change exists but no ranked seam is on it.
    let (terminal, md, json) = render(Some(&changed("src/other.rs", 3)))?;
    // The named root is bound like every other pilot command, so it pastes
    // from any directory.
    let bound = crate::agent::loop_commands::shell_path(
        &crate::agent::loop_commands::bound_root_path(Path::new(".")),
    );
    assert!(
        terminal.contains(&format!(
            "  current change: this gap is not on a line you changed. Pilot checked no spot on a line changed since origin/main. For the change itself, run: ripr check --root {bound}\n"
        )),
        "{terminal}"
    );
    assert!(
        md.contains(&format!(
            "- Current change: this gap is not on a line you changed. Pilot checked no spot on a line changed since `origin/main`. For the change itself, run `ripr check --root {bound}`."
        )),
        "{md}"
    );
    assert!(!md.contains("(in your current change)"), "{md}");
    assert_eq!(json["state"], "changed");
    assert_eq!(json["actionable_seams_in_change"], 0);
    assert_eq!(json["withheld_seams_in_change"], 0);
    assert_eq!(json["top_recommendation_in_change"], false);

    // An uncommitted change is invisible to plain `ripr check`, which reads
    // committed history, so the command pilot names selects the working tree.
    let uncommitted = changed("src/other.rs", 3).with_working_tree(true);
    let (worktree_terminal, worktree_md, _) = render(Some(&uncommitted))?;
    assert!(
        worktree_terminal.contains(&format!(
            "For the change itself, run: ripr check --root {bound} --worktree\n"
        )),
        "{worktree_terminal}"
    );
    assert!(
        worktree_md.contains(&format!(
            "For the change itself, run `ripr check --root {bound} --worktree`."
        )),
        "{worktree_md}"
    );

    // #17423: with `pilot --base`, the follow-up check reads the same range,
    // not the default branch check would pick on its own.
    let based_context = PilotSummaryContext {
        current_change: Some(&uncommitted),
        requested_base: Some("origin/release-1"),
        refused_starts: None,
        ..pilot_context(&artifacts)
    };
    let based_terminal = render_pilot_terminal(&entries, based_context);
    assert!(
        based_terminal.contains(&format!(
            "For the change itself, run: ripr check --root {bound} --base origin/release-1 --worktree\n"
        )),
        "{based_terminal}"
    );
    let based_md = render_pilot_summary_md(&entries, based_context);
    assert!(
        based_md.contains(&format!(
            "For the change itself, run `ripr check --root {bound} --base origin/release-1 --worktree`."
        )),
        "{based_md}"
    );

    // The Inspected block names the change-first scope when there is a change.
    assert!(
        terminal.contains(
            "  timeout: 30000 ms\n  scope: change-first (gaps in Rust code on lines changed since origin/main rank first)\n  1 gap to fix; showing it\n\n"
        ),
        "{terminal}"
    );
    assert!(
        md.contains(
            "- Scope: change-first (Rust seams on lines changed since `origin/main` rank first)\n"
        ),
        "{md}"
    );

    // No change or an unavailable diff: the human output is what pilot printed
    // before current-change detection existed plus one scope line in the
    // Inspected block, and the JSON keeps an unavailable diff (with its
    // reason) distinct from no change. No change data adds no scope line.
    let (baseline_terminal, baseline_md, baseline_json) = render(None)?;
    assert_eq!(baseline_json, serde_json::Value::Null);
    assert!(
        !baseline_terminal.contains("current change") && !baseline_terminal.contains("scope:"),
        "{baseline_terminal}"
    );
    assert!(
        !baseline_md.contains("Current change") && !baseline_md.contains("- Scope:"),
        "{baseline_md}"
    );
    for (change, state, base, reason, scope) in [
        (
            PilotCurrentChange::from_diff_text(Path::new("."), Some("origin/main".to_string()), ""),
            "no_change",
            serde_json::json!("origin/main"),
            serde_json::Value::Null,
            "whole repository",
        ),
        (
            PilotCurrentChange::from_diff_load(Path::new("."), Err("not a Git work tree")),
            "unavailable",
            serde_json::Value::Null,
            serde_json::json!("not a Git work tree"),
            "whole repository (current change unavailable: not a Git work tree)",
        ),
    ] {
        let (terminal, md, json) = render(Some(&change))?;
        assert_eq!(
            terminal,
            baseline_terminal.replacen(
                "  timeout: 30000 ms\n",
                &format!("  timeout: 30000 ms\n  scope: {scope}\n"),
                1
            )
        );
        assert_eq!(
            md,
            baseline_md.replacen(
                "- Config: loaded `ripr.toml`\n",
                &format!("- Config: loaded `ripr.toml`\n- Scope: {scope}\n"),
                1
            )
        );
        assert_eq!(
            json,
            serde_json::json!({
                "state": state,
                "base": base,
                "reason": reason,
                "actionable_seams_in_change": null,
                "withheld_seams_in_change": null,
                "top_recommendation_in_change": null
            })
        );
    }
    Ok(())
}

/// The language route pilot prints for the `.` fixtures: `ripr check` on the
/// repository pilot analyzed, bound so it survives a paste elsewhere (#4000).
fn route_command() -> String {
    format!(
        "ripr check --root {}",
        crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root("."))
    )
}

#[test]
fn pilot_not_scanned_block_omits_python_pilot_analyzed() {
    use crate::domain::LanguageId;

    let artifacts = pilot_artifacts();
    let root = Path::new(".");
    let py = python_first_use();
    let files = discovered_files(&[(LanguageId::Python, "app/a.py")]);
    let routes =
        PilotLanguageRoutes::from_discovered(root, false, &[LanguageId::Python], false, &files);
    let analyzed = PilotSummaryContext {
        config: None,
        language_routes: Some(&routes),
        ..pilot_context_with_python(&artifacts, &py)
    };
    let terminal = render_pilot_terminal(&[], analyzed);
    assert!(terminal.contains("Python preview:"), "{terminal}");
    assert!(!terminal.contains("Not scanned by pilot"), "{terminal}");

    // Python analysis unavailable: pilot did not analyze it, so it stays listed.
    let unavailable = PilotPythonFirstUse::analysis_unavailable("boom".to_string());
    let not_analyzed = PilotSummaryContext {
        config: None,
        language_routes: Some(&routes),
        ..pilot_context_with_python(&artifacts, &unavailable)
    };
    let terminal = render_pilot_terminal(&[], not_analyzed);
    assert!(terminal.contains("Not scanned by pilot"), "{terminal}");
    assert!(terminal.contains("python:"), "{terminal}");

    // An unscanned language stays listed next to analyzed Python.
    let mixed = discovered_files(&[
        (LanguageId::Python, "app/a.py"),
        (LanguageId::Perl, "lib/App.pm"),
    ]);
    let routes =
        PilotLanguageRoutes::from_discovered(root, false, &[LanguageId::Python], false, &mixed);
    let context = PilotSummaryContext {
        config: None,
        language_routes: Some(&routes),
        ..pilot_context_with_python(&artifacts, &py)
    };
    let terminal = render_pilot_terminal(&[], context);
    assert!(terminal.contains("Not scanned by pilot"), "{terminal}");
    assert!(terminal.contains("perl:"), "{terminal}");
    assert!(!terminal.contains("  python:"), "{terminal}");
}

/// #15297: every blocker withholds the check command, so no rendered route
/// sends the reader into a `ripr check` that refuses at this root, and each
/// names the route that does work there. The fixture is a Python route, so
/// the test needs the Python adapter (#16322): a Rust-only build reports that
/// language as not available in this build, so the `needs_git_work_tree`
/// route asserted here does not exist there.
#[cfg(feature = "lang-python")]
#[test]
fn check_blockers_withhold_the_refused_check_and_name_a_working_route() {
    use crate::domain::LanguageId;
    let artifacts = pilot_artifacts();
    let files = discovered_files(&[(LanguageId::Python, "src/pricing.py")]);
    for (blocker, expected) in [
        (
            CheckBlocker::NotWorkTree,
            ["git -C", "commit the files there", "--diff PATH"],
        ),
        // #15297 review: the bare-repository route names the repository's own
        // path, so it runs from any directory.
        (
            CheckBlocker::BareRepository,
            ["--git-dir=", "worktree add", "--root <path>"],
        ),
        (
            CheckBlocker::GitMissing,
            ["install Git", "saved patch", "--diff PATH"],
        ),
    ] {
        let routes = PilotLanguageRoutes::from_discovered(
            Path::new("."),
            false,
            &[LanguageId::Python],
            false,
            &files,
        )
        .with_check_blocker(Path::new("."), blocker);
        assert!(
            PilotLanguageRoutes::commands(&routes.routes).is_empty(),
            "{blocker:?}"
        );
        let python = routes
            .routes
            .iter()
            .find(|route| route.language == LanguageId::Python);
        assert!(
            python.is_some_and(|route| route.route() == "needs_git_work_tree"),
            "{blocker:?}"
        );
        let context = PilotSummaryContext {
            config: None,
            language_routes: Some(&routes),
            ..pilot_context(&artifacts)
        };
        let terminal = render_pilot_terminal(&[], context);
        for needle in expected {
            assert!(
                terminal.contains(needle),
                "{blocker:?} lacks {needle}: {terminal}"
            );
        }
        assert!(
            !terminal.contains("run the command below to check the diff"),
            "{blocker:?}: {terminal}"
        );
    }
}

/// #15302: a nested Python project's project-relative verify command is shown
/// with its directory on every pilot surface, so it runs from the root.
#[cfg(not(windows))]
#[test]
fn pilot_surfaces_run_a_nested_python_verify_command_from_its_project() {
    let artifacts = pilot_artifacts();
    let mut python = python_first_use();
    if let Some(card) = python.top_repair_card.as_mut() {
        card.verify_command = "python -m pytest tests/test_price.py::test_discount".to_string();
        card.verify_cwd = Some("py".to_string());
    }
    let context = pilot_context_with_python(&artifacts, &python);
    let json = render_pilot_summary_json(&[], context);
    let md = render_pilot_summary_md(&[], context);
    let terminal = render_pilot_terminal(&[], context);
    let rooted = "(cd -- py && python -m pytest tests/test_price.py::test_discount)";
    assert!(json.contains(r#""verify_cwd": "py""#), "{json}");
    assert!(
        json.contains(r#""verify_command": "python -m pytest tests/test_price.py::test_discount""#),
        "{json}"
    );
    assert!(md.contains(&format!("Verify: `{rooted}`")), "{md}");
    assert!(
        terminal.contains(&format!("verify: {rooted}")),
        "{terminal}"
    );
    let root_level = python_first_use();
    let root_context = pilot_context_with_python(&artifacts, &root_level);
    for text in [
        render_pilot_summary_json(&[], root_context),
        render_pilot_summary_md(&[], root_context),
        render_pilot_terminal(&[], root_context),
    ] {
        assert!(
            !text.contains("verify_cwd") && !text.contains("cd -- "),
            "{text}"
        );
    }
    for (surface, text) in [("markdown", &md), ("terminal", &terminal)] {
        for line in text
            .lines()
            .filter(|line| line.contains("pytest tests/test_price.py"))
        {
            assert!(
                line.contains("cd -- py &&"),
                "{surface} line without the project directory: {line}"
            );
        }
    }
}

fn raw_terminal_controls(text: &str) -> Vec<char> {
    text.chars()
        .filter(|ch| {
            (ch.is_control() && *ch != '\n' && *ch != '\t')
                || matches!(
                    *ch,
                    '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
                )
        })
        .collect()
}

/// #14285: the gap row and the "Next, by hand" line carry the repository
/// path verbatim, so the finished terminal summary escapes control and bidi
/// characters with the `ripr check` spelling; the Markdown file is a written
/// artifact and keeps the raw path.
#[test]
fn pilot_terminal_escapes_terminal_controls_from_a_hostile_file_name() {
    let hostile = "src/e\u{1b}]0;PWNED\u{07}\u{1b}[31mx\u{1b}[2J\u{202e}.rs";
    let entry = classified_in_owner(SeamGripClass::Ungripped, hostile, "f", 1);
    let artifacts = pilot_artifacts();
    let context = pilot_context(&artifacts);
    assert_eq!(
        entry.seam.file().to_string_lossy(),
        hostile,
        "precondition: the ranked seam carries the raw hostile path"
    );
    let terminal = render_pilot_terminal(std::slice::from_ref(&entry), context);
    let raw = raw_terminal_controls(&terminal);
    assert!(
        raw.is_empty(),
        "raw control/bidi chars {raw:?} in: {terminal}"
    );
    let spelled = r"src/e\u{1b}]0;PWNED\u{07}\u{1b}[31mx\u{1b}[2J\u{202e}.rs";
    assert!(
        terminal
            .lines()
            .any(|line| line.starts_with("  gap ") && line.contains(spelled)),
        "gap row must carry the escaped path: {terminal}"
    );
    assert!(
        terminal
            .lines()
            .any(|line| line.starts_with("Next, by hand:") && line.contains(spelled)),
        "next-by-hand line must carry the escaped path: {terminal}"
    );
}

#[test]
fn pilot_terminal_for_a_plain_file_name_is_unchanged_by_the_escape() {
    let entry = classified_in_owner(SeamGripClass::Ungripped, "src/pricing.rs", "f", 1);
    let artifacts = pilot_artifacts();
    let context = pilot_context(&artifacts);
    let terminal = render_pilot_terminal(std::slice::from_ref(&entry), context);
    // No `\u{..}` spelling appears for plain text, and the path is literal on
    // both the gap row and the "Next, by hand" line.
    assert!(!terminal.contains(r"\u{"), "{terminal}");
    assert!(
        terminal
            .lines()
            .any(|line| line.starts_with("  gap ") && line.contains("src/pricing.rs:1")),
        "{terminal}"
    );
    assert!(
        terminal
            .lines()
            .any(|line| line.starts_with("Next, by hand:") && line.contains("src/pricing.rs")),
        "{terminal}"
    );
}

/// #15278 item 4: a gap no test reaches says which function a test must
/// call, instead of describing oracles that never run it or blaming a
/// missing test file.
#[test]
fn pilot_terminal_names_the_function_a_test_must_call_for_an_unreached_gap() {
    let entry = classified_in_owner(
        SeamGripClass::Ungripped,
        "src/lib.rs",
        "impl Counter::bump",
        11,
    );
    let artifacts = pilot_artifacts();
    let terminal = render_pilot_terminal(std::slice::from_ref(&entry), pilot_context(&artifacts));
    assert!(
        terminal.contains(
            "  why it matters: no test is seen calling `bump`, so no assertion can notice a change here\n"
        ),
        "{terminal}"
    );
    assert!(
        terminal.contains("  test to add: one that calls `bump` and asserts the exact value"),
        "{terminal}"
    );
    assert!(!terminal.contains("has no test file to use"), "{terminal}");
}

/// The control: a gap tests do reach keeps its own reason, and its test line
/// names the evidence its route still needs (#17340) rather than the
/// unreached-owner call or a generic test-placement example.
#[test]
fn pilot_terminal_keeps_the_reached_gap_wording() {
    let entry = classified_in_owner(
        SeamGripClass::ReachableUnrevealed,
        "src/lib.rs",
        "impl Counter::bump",
        11,
    );
    let artifacts = pilot_artifacts();
    let terminal = render_pilot_terminal(std::slice::from_ref(&entry), pilot_context(&artifacts));
    assert!(!terminal.contains("no test is seen calling"), "{terminal}");
    assert!(
        terminal.contains("  test to add: none that ripr can shape yet: it still needs "),
        "{terminal}"
    );
    assert!(!terminal.contains("has no test file to use"), "{terminal}");
}

/// #15278 review: an unreached effect-only gap (a call that may or may not
/// run) leaves no value to assert, so the test to add observes the effect.
#[test]
fn pilot_terminal_asks_an_unreached_effect_gap_to_observe_the_effect() {
    let mut entry = classified_in_owner(SeamGripClass::Ungripped, "src/lib.rs", "run", 11);
    entry.seam = RepoSeam::new(
        "src/lib.rs",
        "run",
        SeamKind::CallPresence,
        110,
        11,
        "notify()",
        RequiredDiscriminator::CallSite {
            target: "notify()".to_string(),
        },
        ExpectedSink::SideEffect,
    );
    entry.evidence.seam_id = entry.seam.id().clone();
    let artifacts = pilot_artifacts();
    let terminal = render_pilot_terminal(std::slice::from_ref(&entry), pilot_context(&artifacts));
    assert!(
        terminal.contains(
            "  test to add: one that calls `run` and observes the effect this line changes"
        ),
        "{terminal}"
    );
    assert!(!terminal.contains("asserts the exact value"), "{terminal}");
}

/// #16230: the top pick is on the change, while `ripr check` reads another
/// changed spot that pilot counts as gripped as a gap. Check's Start here can
/// then name that other gap, so the current-change line says so and binds the
/// check command; it stays silent when check's reading agrees (`Some(0)`) and
/// never reads a check that could not run as agreement (`None`).
#[test]
fn pilot_change_label_names_check_reading_of_another_changed_spot() {
    let entries = [
        classified_with(
            SeamGripClass::WeaklyGripped,
            "src/lib.rs",
            10,
            vec![missing()],
            vec![related_test()],
        ),
        classified_with(
            SeamGripClass::StronglyGripped,
            "src/lib.rs",
            3,
            vec![],
            vec![],
        ),
    ];
    let artifacts = pilot_artifacts();
    let cases = [
        (
            Some(1),
            Some(
                ". `ripr check` reads 1 other changed spot as a gap or cannot tell, though pilot's whole-spot reading sees a test notice it (check reads only your changed lines), so check's Start here can name a different gap: run ",
            ),
        ),
        (
            None,
            Some(
                ". ripr could not confirm what `ripr check` reads on the other changed spots pilot's whole-spot reading sees a test notice (check reads only your changed lines), so check's Start here can name a different gap: run ",
            ),
        ),
        (Some(0), None),
    ];
    for (reading, expected) in cases {
        let change = changed_lines(&[("src/lib.rs", 3), ("src/lib.rs", 10)])
            .with_seams_counted(&entries, None)
            .with_check_reads_open(reading);
        let mut context = pilot_context(&artifacts);
        context.current_change = Some(&change);
        let terminal = render_pilot_terminal(&entries, context);
        let md = render_pilot_summary_md(&entries, context);
        let label = "current change: part of it (this gap is on a line changed since origin/main)";
        assert!(terminal.contains(label), "{reading:?}:\n{terminal}");
        match expected {
            Some(clause) => {
                assert!(
                    terminal.contains(&format!("{label}{clause}ripr check --root ")),
                    "{reading:?}:\n{terminal}"
                );
                assert!(
                    md.contains(&format!(
                        "- Current change: part of it (this gap is on a line changed since `origin/main`){clause}`ripr check --root "
                    )),
                    "{reading:?}:\n{md}"
                );
            }
            None => {
                assert!(
                    terminal.contains(&format!("{label}\n")),
                    "{reading:?}:\n{terminal}"
                );
                assert!(!md.contains("Start here can name"), "{reading:?}:\n{md}");
            }
        }
    }
}

/// #15278 review: with nothing ranked, pilot's closing line follows what
/// `ripr check` read on a gripped changed spot, binds the printed command to
/// pilot's root, and never reads a check that could not run as agreement.
#[test]
fn pilot_empty_ranking_follows_the_check_reading_of_a_gripped_change() {
    let entries = [classified_with(
        SeamGripClass::StronglyGripped,
        "src/lib.rs",
        10,
        vec![],
        vec![],
    )];
    let artifacts = pilot_artifacts();
    let cases = [
        (
            Some(1),
            "Pilot ranked no gap, but `ripr check` reads your changed code as a gap or cannot tell: run `ripr check --root ",
        ),
        (
            None,
            "Pilot ranked no gap, but ripr could not confirm what `ripr check` reads for your changed code: run `ripr check --root ",
        ),
        (Some(0), "No gap was found, so there is no test to add;"),
    ];
    for (reading, expected) in cases {
        let change = changed("src/lib.rs", 10)
            .with_seams_counted(&entries, None)
            .with_check_reads_open(reading);
        let mut context = pilot_context(&artifacts);
        context.current_change = Some(&change);
        let terminal = render_pilot_terminal(&entries, context);
        assert!(terminal.contains(expected), "{reading:?}:\n{terminal}");
        assert_eq!(
            terminal.contains("so there is no test to add"),
            reading == Some(0),
            "{reading:?}:\n{terminal}"
        );
    }
}

fn weakly_gripped_off_config() -> Result<crate::config::RiprConfig, String> {
    crate::config::tests_only_parse("[severity.seams]\nweakly_gripped = \"off\"\n")
}

/// #18941: the repair start refuses a gap whose class configuration turns off
/// for agent results, so pilot's one route predicate reads the same policy.
/// With the setting off the row reads ineligible with `configured_off` and the
/// summary offers no start; with no config, and with a default config, the
/// same entries keep the offered command.
#[test]
fn pilot_json_row_reads_configured_off_beside_a_null_command() -> Result<(), String> {
    use super::commands::has_repair_route;

    let entries = [route_ready_entry_at(
        &["tests/pricing.rs"],
        "src/zeta.rs",
        5,
    )];
    let off = weakly_gripped_off_config()?;
    let default = crate::config::tests_only_parse("")?;
    if entries[0].class != SeamGripClass::WeaklyGripped
        || !has_repair_route(&entries[0], None)
        || !has_repair_route(&entries[0], Some(&default))
        || has_repair_route(&entries[0], Some(&off))
    {
        return Err("fixture: a routable weakly_gripped seam that only the setting parks".into());
    }
    let artifacts = pilot_artifacts();
    let summary =
        |config: Option<&crate::config::RiprConfig>| -> Result<serde_json::Value, String> {
            let mut context = pilot_context(&artifacts);
            context.config = config;
            serde_json::from_str(&render_pilot_summary_json(&entries, context))
                .map_err(|err| err.to_string())
        };

    let parked = summary(Some(&off))?;
    let row = &parked["top_actionable_seams"][0];
    assert_eq!(row["repair_eligible"], false, "{parked}");
    assert_eq!(
        row["repair_ineligibility"],
        serde_json::json!({"reason": "configured_off", "missing_evidence": []}),
        "{parked}"
    );
    assert!(parked["next"]["repair_command"].is_null(), "{parked}");
    assert!(
        parked["next"]["repair_start_premise"].is_null(),
        "no premise may describe a start that is not offered: {parked}"
    );

    for config in [None, Some(&default)] {
        let offered = summary(config)?;
        let row = &offered["top_actionable_seams"][0];
        assert_eq!(row["repair_eligible"], true, "{offered}");
        assert!(row["repair_ineligibility"].is_null(), "{offered}");
        assert!(offered["next"]["repair_command"].is_string(), "{offered}");
    }
    Ok(())
}

/// #18941: a configured-off seam does not out-rank a routable seam of a class
/// that is still on, although its class ranks first; the route preference and
/// the "no route" total read the same policy.
#[test]
fn pilot_ranking_prefers_a_seam_whose_class_is_not_configured_off() -> Result<(), String> {
    use super::commands::has_repair_route;
    use super::ranking::routable_total;

    let off_class = route_ready_entry_at(&["tests/pricing.rs"], "src/a.rs", 5);
    let mut on_class = route_ready_entry_at(&["tests/pricing.rs"], "src/b.rs", 6);
    on_class.class = SeamGripClass::Ungripped;
    let off = weakly_gripped_off_config()?;
    if off_class.class != SeamGripClass::WeaklyGripped
        || !has_repair_route(&off_class, None)
        || !has_repair_route(&on_class, Some(&off))
        || has_repair_route(&off_class, Some(&off))
    {
        return Err("fixture: two routable seams, only the weakly_gripped one parked".into());
    }
    let entries = [off_class, on_class];
    assert_eq!(
        ranked_places(&top_actionable_seams(&entries, 2, None, None)),
        ranked_places(&[&entries[0], &entries[1]]),
        "without the setting the weakly_gripped seam leads"
    );
    assert_eq!(
        ranked_places(&top_actionable_seams(&entries, 2, None, Some(&off))),
        ranked_places(&[&entries[1], &entries[0]]),
    );
    assert_eq!(routable_total(&entries, None), 2);
    assert_eq!(routable_total(&entries, Some(&off)), 1);
    Ok(())
}

/// #18941: the rendered surfaces rank with the context's configuration, not
/// only the ranking function called directly. Two routable gaps: with the
/// weakly_gripped class turned off, the terminal's top recommendation and the
/// JSON's first row and command move to the gap whose class is still on.
#[test]
fn pilot_surfaces_rank_with_the_context_configuration() -> Result<(), String> {
    use super::commands::has_repair_route;

    let off_class = route_ready_entry_at(&["tests/pricing.rs"], "src/a.rs", 5);
    let mut on_class = route_ready_entry_at(&["tests/pricing.rs"], "src/b.rs", 6);
    on_class.class = SeamGripClass::Ungripped;
    let off = weakly_gripped_off_config()?;
    if !has_repair_route(&off_class, None)
        || !has_repair_route(&on_class, Some(&off))
        || has_repair_route(&off_class, Some(&off))
    {
        return Err("fixture: two routable seams, only the weakly_gripped one parked".into());
    }
    let on_id = on_class.seam.id().as_str().to_string();
    let off_id = off_class.seam.id().as_str().to_string();
    let entries = [off_class, on_class];
    let artifacts = pilot_artifacts();
    let mut context = pilot_context(&artifacts);

    let first_row_and_command =
        |context: PilotSummaryContext<'_>| -> Result<(String, String), String> {
            let json = render_pilot_summary_json(&entries, context);
            let document: serde_json::Value =
                serde_json::from_str(&json).map_err(|err| err.to_string())?;
            let file = document["top_actionable_seams"][0]["file"]
                .as_str()
                .ok_or("no first row")?
                .to_string();
            let command = document["next"]["repair_command"]
                .as_str()
                .ok_or_else(|| format!("no repair command\n{json}"))?
                .to_string();
            Ok((file, command))
        };

    let (file, command) = first_row_and_command(context)?;
    assert_eq!(file, "src/a.rs");
    assert!(command.contains(&off_id), "{command}");

    context.config = Some(&off);
    let (file, command) = first_row_and_command(context)?;
    assert_eq!(file, "src/b.rs");
    assert!(command.contains(&on_id), "{command}");
    let terminal = render_pilot_terminal(&entries, context);
    assert!(terminal.contains("src/b.rs:6"), "{terminal}");
    assert!(terminal.contains(&on_id), "{terminal}");
    assert!(!terminal.contains(&off_id), "{terminal}");
    assert!(
        !terminal.contains("turns this kind of gap off"),
        "{terminal}"
    );
    Ok(())
}

/// #18941: the terminal and Markdown name the setting for a top gap that
/// configuration parked, print no repair command, and do not claim that no gap
/// has a route.
#[test]
fn pilot_human_surfaces_name_the_setting_for_a_configured_off_top_gap() -> Result<(), String> {
    let entries = [route_ready_entry_at(
        &["tests/pricing.rs"],
        "src/zeta.rs",
        5,
    )];
    let off = weakly_gripped_off_config()?;
    let artifacts = pilot_artifacts();
    let mut context = pilot_context(&artifacts);
    let offered = render_pilot_terminal(&entries, context);
    if !offered.contains("ripr agent repair --root")
        || offered.contains("turns this kind of gap off")
    {
        return Err(format!(
            "fixture: the control must offer a start\n{offered}"
        ));
    }

    context.config = Some(&off);
    let terminal = render_pilot_terminal(&entries, context);
    assert!(
        terminal.contains(
            "`ripr.toml` turns this kind of gap off for agent results: `weakly_gripped` under `[severity.seams]`, or an override for this file or crate"
        ),
        "{terminal}"
    );
    assert!(
        terminal.contains("change that setting and rerun `ripr pilot`"),
        "{terminal}"
    );
    assert!(!terminal.contains("ripr agent repair --root"), "{terminal}");
    assert!(
        !terminal.contains("repair route: none of the gaps"),
        "{terminal}"
    );
    assert!(
        !terminal.contains("did not start a repair here"),
        "{terminal}"
    );
    assert!(!terminal.contains("no test file to use"), "{terminal}");

    let markdown = render_pilot_summary_md(&entries, context);
    assert!(
        markdown.contains("- Repair start: not available (`ripr.toml` turns this kind of gap off"),
        "{markdown}"
    );
    assert!(!markdown.contains("ripr agent repair --root"), "{markdown}");
    assert!(
        !markdown.contains("no test target that `ripr agent repair` can use"),
        "{markdown}"
    );
    Ok(())
}

/// #17340 review: pilot names only route evidence the shared humanizer puts in
/// plain words, notes a missing test location beside it, and otherwise keeps
/// the generic placement text instead of printing an internal code.
#[test]
fn pilot_route_needs_names_only_plain_evidence() {
    let needs = |items: &[&str]| {
        super::render::plain_route_needs(
            &items
                .iter()
                .map(|item| (*item).to_string())
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(
        needs(&["producer-owned missing discriminator fact: field_value"]).as_deref(),
        Some("a test assertion that checks the field value")
    );
    assert_eq!(
        needs(&[
            "producer-owned missing discriminator fact: field_value",
            "safe test target",
            "new test proposal blocked: no_test_module",
        ])
        .as_deref(),
        Some("a test assertion that checks the field value, and a test location it can use")
    );
    // Only the first plain item is named.
    assert_eq!(
        needs(&[
            "incomplete evidence stage: activation",
            "producer-owned missing discriminator fact: field_value",
        ])
        .as_deref(),
        Some("a test input that reaches the code")
    );
    // Phrases that do not read as "it still needs ..." are skipped, so a
    // later plain item is named instead.
    assert_eq!(
        needs(&[
            "incomplete evidence stage: opaque",
            "unconfirmed evidence stage: activation",
            "producer-owned missing discriminator fact: return_value",
        ])
        .as_deref(),
        Some("a test assertion that checks the return value")
    );
    // Internal codes alone, or only phrases that do not fit, keep the
    // generic placement text.
    for raw in [
        &["safe test target"][..],
        &["producer-owned test symbol"][..],
        &["new test proposal blocked: no_test_module"][..],
        &["incomplete evidence stage: opaque"][..],
        &[crate::analysis::repair_route::COLLECTION_CONTENTS_CHECK_EVIDENCE][..],
        &[][..],
    ] {
        assert_eq!(needs(raw), None, "{raw:?}");
    }
}

/// A reached effect seam whose route lacks only a test location (internal
/// codes `producer-owned test symbol` and `direct owner relationship`): both
/// the terminal and the Markdown summary keep the generic placement text and
/// never print the raw codes (#17340 review).
fn reached_effect_seam_missing_only_a_test_location() -> ClassifiedSeam {
    let mut entry = classified_with(
        SeamGripClass::WeaklyGripped,
        "src/lib.rs",
        11,
        Vec::new(),
        Vec::new(),
    );
    entry.seam = RepoSeam::new(
        "src/lib.rs",
        "impl Counter::bump",
        SeamKind::SideEffect,
        110,
        11,
        "self.log.record(value)",
        RequiredDiscriminator::Effect {
            sink: "self.log.record".to_string(),
        },
        ExpectedSink::SideEffect,
    );
    entry.evidence.seam_id = entry.seam.id().clone();
    let missing = crate::analysis::repair_route::repair_packet_eligibility(&entry)
        .readiness
        .missing_evidence;
    assert_eq!(
        missing,
        ["producer-owned test symbol", "direct owner relationship"],
        "fixture must lack only a test location"
    );
    entry
}

#[test]
fn pilot_terminal_keeps_placement_text_when_route_lacks_only_a_test_location() {
    let entry = reached_effect_seam_missing_only_a_test_location();
    let artifacts = pilot_artifacts();
    let terminal = render_pilot_terminal(std::slice::from_ref(&entry), pilot_context(&artifacts));
    assert!(
        terminal.contains(
            "  test to add: none: `ripr agent repair` has no test file to use for this gap (for example, the only tests are inline `#[cfg(test)]` in a file outside the test paths, or live in another crate), so it will not start a repair here\n"
        ),
        "{terminal}"
    );
    for raw in [
        "producer-owned test symbol",
        "direct owner relationship",
        "it still needs",
    ] {
        assert!(!terminal.contains(raw), "{raw}: {terminal}");
    }
}

#[test]
fn pilot_summary_md_keeps_placement_text_when_route_lacks_only_a_test_location() {
    let entry = reached_effect_seam_missing_only_a_test_location();
    let artifacts = pilot_artifacts();
    let md = render_pilot_summary_md(std::slice::from_ref(&entry), pilot_context(&artifacts));
    assert!(
        md.contains(
            "- Focused test: none: this seam has no test target that `ripr agent repair` can use (for example, the only tests are inline `#[cfg(test)]` in a file outside the test-surface paths, the only tests are in another crate, or static evidence names no exact discriminator), so it will not start a repair attempt here\n"
        ),
        "{md}"
    );
    for raw in [
        "producer-owned test symbol",
        "direct owner relationship",
        "it still needs",
    ] {
        assert!(!md.contains(raw), "{raw}: {md}");
    }
}

/// #20253: the inventory analyzed nothing only with Rust on, no production
/// file and no seam.
#[test]
fn rust_not_analyzed_needs_rust_on_no_production_file_and_no_seam() -> Result<(), String> {
    for (enabled, files, seams, expected) in [
        (true, 0, 0, true),
        (false, 0, 0, false),
        (true, 1, 0, false),
        (true, 0, 1, false),
    ] {
        // Rust left out: every build reads an empty list (#20634).
        let languages = if enabled { "\"rust\"" } else { "" };
        let config =
            crate::config::tests_only_parse(&format!("[languages]\nenabled = [{languages}]\n"))?;
        assert_eq!(
            RustNotAnalyzed::from_inventory(Path::new("."), &config, files, seams, 2, &[], &[])
                .is_some(),
            expected,
            "enabled={enabled} files={files} seams={seams}"
        );
    }
    Ok(())
}

/// #20253: a skipped test file is not the reason, only name-only skips get the
/// `handwritten_files` step, and paths are escaped in text but not in the data.
#[test]
fn rust_not_analyzed_names_only_skipped_source() -> Result<(), String> {
    let paths = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
    let build = |skipped: &[&str], by_name: &[&str]| {
        RustNotAnalyzed::from_inventory(
            Path::new("."),
            &crate::config::RiprConfig::default(),
            0,
            0,
            1,
            &paths(skipped),
            &paths(by_name),
        )
        .ok_or("an empty inventory is not analyzed")
    };
    for unranked in [
        "tests/gen.rs",
        "examples/api_generated.rs",
        "benches/api_generated.rs",
        "xtask/src/api_generated.rs",
        "build.rs",
        "bindings.rs",
    ] {
        let reason = build(&[unranked], &[unranked])?.reason();
        assert!(
            reason.contains("among the 1 Rust file here"),
            "{unranked}: {reason}"
        );
    }
    for ranked in [
        "examples/app/src/api_generated.rs",
        "src/test/schema.rs",
        "src/api_test.rs",
    ] {
        let step = build(&[ranked], &[ranked])?.next_step();
        assert!(step.contains("handwritten_files"), "{ranked}: {step}");
    }
    let by_name = build(&["src/a_generated.rs"], &["src/a_generated.rs"])?;
    assert!(by_name.next_step().contains("handwritten_files"));
    let mixed = build(
        &[
            "src/a_generated.rs",
            "src/b.rs",
            "src/c.rs",
            "src/d\u{1b}.rs",
        ],
        &["src/a_generated.rs"],
    )?;
    assert!(mixed.next_step().contains("--root <dir>"));
    assert!(mixed.reason().ends_with("src/c.rs and 1 more"));
    let raw = build(&["src/d\u{1b}.rs"], &[])?;
    assert_eq!(raw.generated_files, ["src/d\u{1b}.rs"]);
    for text in [raw.reason(), raw.markdown_reason()] {
        assert!(
            !text.contains('\u{1b}') && text.contains("\\u{1b}"),
            "{text}"
        );
    }
    let markup = build(&["src/<img>/schema.rs"], &[])?;
    assert!(
        markup
            .markdown_verdict()
            .contains("vendored: `src/<img>/schema.rs`. This is not"),
        "{}",
        markup.markdown_verdict()
    );
    Ok(())
}

/// #20253: each other explanation of an empty ranking keeps the
/// "not a clean result" verdict and its marker off the report.
#[test]
fn rust_not_analyzed_verdict_yields_to_other_explanations() -> Result<(), String> {
    use super::PilotLanguageRoutes;
    use crate::domain::LanguageId;

    let artifacts = pilot_artifacts();
    let not_analyzed = RustNotAnalyzed::from_inventory(
        Path::new("."),
        &crate::config::RiprConfig::default(),
        0,
        0,
        1,
        &[],
        &[],
    );
    let routes = |files: &[(LanguageId, &str)],
                  unanalyzed: Vec<(&'static str, usize)>,
                  rust_present: bool| {
        PilotLanguageRoutes::from_discovered(
            Path::new("."),
            false,
            &[LanguageId::Rust],
            true,
            &discovered_files(files),
        )
        .with_unanalyzed(unanalyzed, rust_present)
        .with_rust_not_analyzed(not_analyzed.clone())
    };
    let marked = |context: PilotSummaryContext<'_>| {
        let json = render_pilot_summary_json(&[], context);
        let terminal = render_pilot_terminal(&[], context);
        let marker = json.contains("no_source_analyzed");
        let verdict = terminal.contains("This is not a clean result.")
            && terminal.contains("pilot found no library or program source among");
        (marker, verdict)
    };

    let stray = routes(&[], Vec::new(), true);
    let mut context = pilot_context(&artifacts);
    context.language_routes = Some(&stray);
    assert_eq!(marked(context), (true, true), "control");

    let declined =
        stray
            .clone()
            .with_declined_rust_files(vec![crate::analysis::DeclinedRustFile {
                path: PathBuf::from("x.rs"),
                reason: "static limit rust_source_not_utf8: x".to_string(),
            }]);
    let mut declined_context = context;
    declined_context.language_routes = Some(&declined);
    assert_eq!(marked(declined_context), (false, false), "declined");

    let unreadable = [AnalysisLimitation::new(
        AnalysisLimitationKind::LanguageScopeUnsupported,
        AnalysisStage::LanguageAdapter,
        AnalysisRecovery::new(AnalysisRecoveryKind::InspectFailure, "Restore read access.")?,
    )];
    let mut unreadable_context = context;
    unreadable_context.inventory_evidence_limitations = &unreadable;
    assert_eq!(marked(unreadable_context), (false, false), "unreadable");

    let change = changed("src/pricing.rs", 12).with_scope_limitations(vec![PilotScopeLimitation {
        limitation: AnalysisLimitation::new(
            AnalysisLimitationKind::ProducerFailure,
            AnalysisStage::LanguageAdapter,
            AnalysisRecovery::new(AnalysisRecoveryKind::InspectFailure, "Inspect it.")?,
        ),
        recovery_root: None,
    }]);
    let mut scope_context = context;
    scope_context.current_change = Some(&change);
    assert_eq!(marked(scope_context), (false, false), "incomplete scope");

    // Those causes own the verdict, but the scope line still must not say Rust
    // code was ranked, nor that there is none.
    let plain_change = changed("src/pricing.rs", 12);
    unreadable_context.current_change = Some(&plain_change);
    // Every Rust path unreadable: discovery counts none, beside TypeScript.
    let no_readable_rust = routes(&[(LanguageId::TypeScript, "a.ts")], Vec::new(), false);
    let mut all_unreadable_context = unreadable_context;
    all_unreadable_context.language_routes = Some(&no_readable_rust);
    for (label, other) in [
        ("incomplete scope", scope_context),
        ("unreadable", unreadable_context),
        ("all unreadable", all_unreadable_context),
    ] {
        let terminal = render_pilot_terminal(&[], other);
        assert!(
            terminal.contains("scope: change-first (pilot analyzed no Rust code to rank)"),
            "{label}: {terminal}"
        );
    }

    let python = python_first_use();
    let mut python_context = context;
    python_context.python_first_use = Some(&python);
    assert_eq!(marked(python_context), (false, false), "python card");

    // With no Rust source, the other languages explain the empty ranking.
    for (label, other) in [
        (
            "typescript only",
            routes(&[(LanguageId::TypeScript, "a.ts")], Vec::new(), false),
        ),
        ("go only", routes(&[], vec![("Go", 1)], false)),
    ] {
        let mut other_context = context;
        other_context.language_routes = Some(&other);
        assert_eq!(marked(other_context), (false, false), "{label}");
    }
    Ok(())
}
