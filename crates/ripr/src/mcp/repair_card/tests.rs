#![cfg(not(ripr_lib_test_skip = "mcp"))]
/// Closed gap: the card says "nothing to do" only when the caller's typed
/// `GapItem::is_closed_gap` holds; the pinned `policy_omitted` code never
/// changes and every other case keeps the policy wording.
#[test]
fn policy_omitted_says_nothing_to_do_only_for_a_closed_gap() {
    let reason =
        "is configured off for strongly_gripped seams and is not included in agent results";
    let closed = policy_omitted_failure("seam-a", reason, true);
    assert_eq!(closed.code, "policy_omitted");
    assert!(
        closed.detail.contains("already gripped"),
        "{}",
        closed.detail
    );
    assert!(closed.detail.contains("nothing to do"), "{}", closed.detail);
    assert!(closed.recovery.starts_with("none: the gap is closed"));
    // Negative control: the same strongly_gripped reason for an item that
    // is not a closed gap (weaker class, or exposed but refused for
    // another cause) keeps the policy wording.
    let open = policy_omitted_failure("seam-a", reason, false);
    assert_eq!(open.code, "policy_omitted");
    assert!(!open.detail.contains("nothing to do"), "{}", open.detail);
    assert!(
        open.recovery.contains("inspect it with"),
        "{}",
        open.recovery
    );
}

/// The card's gate is the list's gate: `exposed` AND already gripped.
#[test]
fn closed_gap_needs_exposed_and_seam_already_gripped() -> Result<(), String> {
    let gap = |class: &str, code: Option<&'static str>| -> Result<bool, String> {
        let mut item = GapItem::from_finding(&crate::mcp::gaps::test_finding()?, Path::new("."))?;
        item.class = class.to_string();
        item.repair_readiness.ineligibility = code;
        Ok(item.is_closed_gap())
    };
    let gripped = Some(crate::mcp::repair_admission::SEAM_ALREADY_GRIPPED);
    assert!(gap("exposed", gripped)?);
    assert!(!gap("weakly_exposed", gripped)?);
    assert!(!gap(
        "exposed",
        Some(crate::mcp::repair_admission::SEAM_INVENTORY_TRUNCATED)
    )?);
    assert!(!gap(
        "exposed",
        Some(crate::mcp::repair_admission::SEAM_WORKTREE_SOURCE)
    )?);
    assert!(!gap("exposed", None)?);
    Ok(())
}

use super::*;
use crate::analysis::seams::{
    ExpectedSink, RepoSeam, RequiredDiscriminator, SeamGripClass, SeamKind,
};
use crate::analysis::test_grip_evidence::{RelatedTestGrip, TestGripEvidence, TestTargetEvidence};
use crate::analysis_outcome::{AnalysisOutcome, AnalysisOutcomeCounts, AnalysisOutcomeKind};
use crate::domain::{Confidence, ExposureClass, FindingCanonicalGap, OracleKind, OracleStrength};
use crate::mcp::workspace::CODE_ITEM_NOT_FOUND;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

fn stage(state: crate::domain::StageState) -> crate::domain::StageEvidence {
    crate::domain::StageEvidence::new(state, Confidence::Medium, "test stage")
}

/// The same weakly-gripped predicate-boundary fixture shape the shared
/// handoff tests build: candidate-current grip with a failed
/// discriminate stage, so the readiness gate stays closed. One
/// directly-related strong test carries fixture test-target evidence so
/// the portable workspace identity resolves exactly like a live seam.
fn weakly_gripped_entry() -> ClassifiedSeam {
    let seam = RepoSeam::new(
        "src/pricing.rs",
        "pricing::discounted_total",
        SeamKind::PredicateBoundary,
        42,
        88,
        "amount >= discount_threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount >= discount_threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let seam_id = seam.id().clone();
    ClassifiedSeam {
        seam,
        evidence: TestGripEvidence {
            seam_id,
            related_tests: vec![Arc::new(RelatedTestGrip {
                assertion_targets_non_function: None,
                test_name: "discounted_total_boundary".to_string(),
                file: PathBuf::from("tests/pricing.rs"),
                line: 12,
                test_target: Some(TestTargetEvidence::fixture(
                    "discounted_total_boundary",
                    Path::new("tests/pricing.rs"),
                    12,
                )),
                oracle_kind: OracleKind::ExactValue,
                oracle_strength: OracleStrength::Strong,
                evidence_summary: "asserts the discounted total".to_string(),
                relation_reason: crate::domain::RelationReason::DirectOwnerCall,
                relation_confidence: crate::domain::RelationConfidence::High,
            })],
            reach: stage(crate::domain::StageState::Yes),
            unresolved_reach_limit: None,
            activate: stage(crate::domain::StageState::Yes),
            propagate: stage(crate::domain::StageState::Yes),
            observe: stage(crate::domain::StageState::Yes),
            discriminate: stage(crate::domain::StageState::No),
            observed_values: Vec::new(),
            missing_discriminators: Vec::new(),
            statically_contradicted_related_tests: 0,
            new_test_target: None,
            repair_target_spelled_function_names: BTreeMap::new(),
        },
        class: SeamGripClass::WeaklyGripped,
    }
}

fn output(findings: &[crate::domain::Finding]) -> Result<crate::app::CheckOutput, String> {
    let outcome = AnalysisOutcome::new(
        AnalysisOutcomeKind::CompleteWithFindings,
        Default::default(),
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 2,
            candidate_line_count: 2,
            probe_count: 2,
            finding_count: findings.len() as u64,
        },
        Vec::new(),
    )?;
    Ok(crate::app::CheckOutput {
        value_origins: Default::default(),
        schema_version: crate::app::CHECK_OUTPUT_SCHEMA_VERSION.to_string(),
        harness_projections: Vec::new(),
        tool: "ripr".to_string(),
        mode: crate::app::Mode::Draft,
        root: PathBuf::from("."),
        base: None,
        analysis_outcome: Some(outcome),
        summary: crate::domain::Summary::default(),
        findings: findings.to_vec(),
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided: false,
        unanalyzed_working_tree: false,
        untracked_working_tree_source_paths: Vec::new(),
        ignored_working_tree_source_paths: Vec::new(),
        unlinked_python_tests: None,
        outside_root_changes: None,
        owner_opt_outs: Vec::new(),
        suppression: None,
        partial_scope: None,
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: None,
    })
}

/// One snapshot whose single item and retained finding are the shared
/// gaps test finding, with the card producers injected directly — no
/// analysis, git, or inventory runs in these tests.
fn session_with_card_producers(
    binding: Option<SeamCardBinding>,
) -> Result<WorkspaceSession, String> {
    session_with_completeness(
        binding,
        crate::mcp::repair_admission::InventoryCompleteness::Complete,
    )
}

fn session_with_completeness(
    binding: Option<SeamCardBinding>,
    completeness: crate::mcp::repair_admission::InventoryCompleteness,
) -> Result<WorkspaceSession, String> {
    let output = output(std::slice::from_ref(&super::super::gaps::test_finding()?))?;
    let mut snapshot =
        Snapshot::from_output(&output, Some("root:sha256:a")).map_err(|failure| failure.detail)?;
    let candidate_seams = binding
        .as_ref()
        .map(|b| vec![b.seam.clone()])
        .unwrap_or_default();
    snapshot.card_producers = Some(SnapshotCardProducers {
        config: RiprConfig::default(),
        consumed_sources: Default::default(),
        repository_head: "abc123".to_string(),
        bindings: binding.into_iter().collect(),
        candidate_seams,
        completeness,
    });
    Ok(WorkspaceSession {
        in_flight: false,
        last_good: Some(Arc::new(snapshot)),
        last_failure: None,
        last_failure_base: None,
        workspace_failure: None,
        repairs: std::collections::BTreeMap::new(),
        superseded_attempts: std::collections::BTreeMap::new(),
        desired_base: None,
        desired_source: Default::default(),
        desired_source_defaulted: false,
        superseded_order: std::collections::VecDeque::new(),
        previous_good: None,
    })
}

fn session_with_finding_and_binding(
    finding: crate::domain::Finding,
    binding: SeamCardBinding,
) -> Result<WorkspaceSession, String> {
    let output = output(std::slice::from_ref(&finding))?;
    let mut snapshot =
        Snapshot::from_output(&output, Some("root:sha256:a")).map_err(|failure| failure.detail)?;
    let candidate_seams = vec![binding.seam.clone()];
    snapshot.card_producers = Some(SnapshotCardProducers {
        config: RiprConfig::default(),
        consumed_sources: Default::default(),
        repository_head: "abc123".to_string(),
        bindings: vec![binding],
        candidate_seams,
        completeness: crate::mcp::repair_admission::InventoryCompleteness::Complete,
    });
    Ok(WorkspaceSession {
        in_flight: false,
        last_good: Some(Arc::new(snapshot)),
        last_failure: None,
        last_failure_base: None,
        workspace_failure: None,
        repairs: std::collections::BTreeMap::new(),
        superseded_attempts: std::collections::BTreeMap::new(),
        desired_base: None,
        desired_source: Default::default(),
        desired_source_defaulted: false,
        superseded_order: std::collections::VecDeque::new(),
        previous_good: None,
    })
}

fn binding_for(entry: &ClassifiedSeam, item_finding_id: &str) -> SeamCardBinding {
    SeamCardBinding {
        item_finding_id: item_finding_id.to_string(),
        seam: entry.clone(),
        currentness: RepairCardSnapshotCurrentness::Current,
    }
}

fn temp_root() -> Result<PathBuf, String> {
    let suffix = crate::testing::unique_temp_suffix();
    Ok(std::env::temp_dir().join(format!("ripr-mcp-repair-card-{suffix}")))
}

/// A committed repository whose one production file holds a boundary seam.
fn refresh_repo() -> Result<PathBuf, String> {
    let root = temp_root()?;
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("src/foo.rs"),
        "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
    )
    .map_err(|error| error.to_string())?;
    let git = crate::testing::fixture_git::fixture_git_ok;
    git(&root, &["init", "-q"])?;
    git(
        &root,
        &["config", "user.email", "ripr-test@example.invalid"],
    )?;
    git(&root, &["config", "user.name", "RIPR Test"])?;
    git(&root, &["add", "."])?;
    git(&root, &["commit", "-q", "--no-gpg-sign", "-m", "fixture"])?;
    Ok(root)
}

fn refresh_completeness(
    root: &Path,
) -> Result<super::super::repair_admission::InventoryCompleteness, String> {
    let mut finding = super::super::gaps::test_finding()?;
    finding.probe.location.file = root.join("src/foo.rs");
    let inventory = gather_seam_inventory(root, &RiprConfig::default(), &[finding])
        .map_err(|failure| format!("refresh inventory failed: {}", failure.code))?;
    Ok(inventory.completeness)
}

/// #13340: a refresh whose scoped evidence pass failed closed (the
/// shared-table warm panicked) must not report a complete inventory; the
/// healthy control on a separate root stays complete.
#[test]
fn failed_evidence_warm_makes_the_refresh_inventory_unverified() -> Result<(), String> {
    use super::super::repair_admission::InventoryCompleteness;
    use crate::analysis::test_grip_evidence::WarmPanicGuard;
    let control = refresh_repo()?;
    let healthy = refresh_completeness(&control);
    let _ = std::fs::remove_dir_all(&control);
    assert_eq!(healthy?, InventoryCompleteness::Complete);

    for point in [1, 2] {
        let root = refresh_repo()?;
        let armed = {
            let _armed = WarmPanicGuard::arm(point);
            refresh_completeness(&root)
        };
        let _ = std::fs::remove_dir_all(&root);
        match armed? {
            InventoryCompleteness::Unverified(detail) => assert!(
                detail.contains("seam evidence pass failed"),
                "arm({point}): {detail}"
            ),
            other => return Err(format!("arm({point}) must be Unverified: {other:?}")),
        }
    }
    Ok(())
}

#[test]
fn inventory_changed_files_keep_the_relative_wire_spelling() -> Result<(), String> {
    // The inventory corpus is bare workspace-relative, so changed scope
    // must be too: joining the root would absolutize the scope and lose
    // every changed seam. An in-root item normalizes the `./` wire
    // prefix away; an out-of-root item keeps its absolute fallback
    // spelling.
    let root = temp_root()?;
    let mut inside = super::super::gaps::test_finding()?;
    inside.probe.location.file = root.join("src/lib.rs");
    let mut outside = super::super::gaps::test_finding()?;
    outside.probe.location.file = std::env::temp_dir().join("ripr-card-scope-elsewhere/lib.rs");

    let changed = inventory_changed_files(&root, &[inside, outside]);
    if changed.first().map(PathBuf::as_path) != Some(Path::new("src/lib.rs")) {
        return Err(format!("in-root scope must stay relative: {changed:?}"));
    }
    if changed.get(1).is_none_or(|path| !path.is_absolute()) {
        return Err(format!("out-of-root scope must stay absolute: {changed:?}"));
    }
    Ok(())
}

#[test]
fn inventory_changed_files_decode_the_stable_wire_escaping() -> Result<(), String> {
    // GapItem.file carries stable-path encoding (`%` as `%25`), while
    // the inventory corpus holds raw workspace-relative spellings: the
    // scope boundary must decode, or the %-named seam drops out of card
    // scope (#6874). The wire spelling itself stays encoded.
    let root = temp_root()?;
    let mut finding = super::super::gaps::test_finding()?;
    finding.probe.location.file = root.join("pricing_%FF.rs");
    let item = GapItem::from_finding(&finding, &root)?;
    if item.file != "pricing_%25FF.rs" {
        return Err(format!("wire spelling must stay encoded: {}", item.file));
    }
    let changed = inventory_changed_files(&root, std::slice::from_ref(&finding));
    if changed.first().map(PathBuf::as_path) != Some(Path::new("pricing_%FF.rs")) {
        return Err(format!(
            "scope must decode to the corpus spelling: {changed:?}"
        ));
    }
    Ok(())
}

#[test]
fn guidance_is_withheld_only_for_an_explicitly_ready_card() {
    // Negative control: a ready card carries no finding_guidance.
    assert!(!card_is_not_ready(
        &json!({ "readiness": { "repair_ready": true } })
    ));
    // Not ready, false, or malformed readiness all keep guidance (fail-closed).
    assert!(card_is_not_ready(
        &json!({ "readiness": { "repair_ready": false } })
    ));
    assert!(card_is_not_ready(&json!({ "readiness": {} })));
    assert!(card_is_not_ready(&json!({})));
    // mcp_detail_routes is independent of readiness: a ready card that
    // names a CLI route still gets its MCP twin.
    let ready = json!({
        "readiness": { "repair_ready": true },
        "detail_references": [{ "route": "ripr explain probe:x" }],
    });
    assert_eq!(mcp_detail_routes(&ready, "gap:x").len(), 1);
}

#[test]
fn mcp_detail_routes_twin_only_cli_routes_once() {
    let card = json!({
        "canonical_next_action": { "stop": { "detail_route": "ripr agent packet --seam-id s --json" } },
        "detail_references": [
            { "route": "ripr agent packet --seam-id s --json" },
            { "route": "ripr explain probe:x" },
            { "route": null },
            { "state": "unavailable" },
            { "route": "cargo test" },
        ],
    });
    // #17485: the tool and the id are named once for all routes, and a
    // reference with no route (absent or null) contributes none.
    assert_eq!(
        mcp_detail_routes(&card, "gap:x"),
        [json!({
            "mcp_tool": "ripr_get_gap",
            "canonical_id": "gap:x",
            "cli_routes": [
                "ripr agent packet --seam-id s --json",
                "ripr explain probe:x"
            ],
        })]
    );
    // Negative control: a card that names no CLI route gains no twin.
    assert!(mcp_detail_routes(&json!({ "detail_references": [] }), "gap:x").is_empty());
}

#[test]
fn repair_card_resource_uri_parsing_is_strict() {
    assert_eq!(
        repair_card_resource_id("ripr://repair-card/gap:test:1"),
        Some("gap:test:1")
    );
    // #5268 review: a producer canonical id embeds a workspace-relative
    // path, so the suffix is read whole and a nested id must resolve.
    assert_eq!(
        repair_card_resource_id(
            "ripr://repair-card/gap:rust:src/lib.rs:discount:predicate_boundary:predicate:amount==fee"
        ),
        Some("gap:rust:src/lib.rs:discount:predicate_boundary:predicate:amount==fee")
    );
    // #9895: one trailing slash normalizes away; a second one misses.
    assert_eq!(
        repair_card_resource_id("ripr://repair-card/gap:test:1/"),
        Some("gap:test:1")
    );
    assert_eq!(
        repair_card_resource_id("ripr://repair-card/gap:test:1//"),
        None
    );
    assert_eq!(repair_card_resource_id("ripr://repair-card//"), None);
    for other in [
        "ripr://workspace/status",
        "ripr://repair-card/",
        "ripr://gap/gap:test:1",
        "https://example.com/repair-card/x",
    ] {
        assert_eq!(repair_card_resource_id(other), None, "{other}");
    }
}

#[test]
fn card_read_fails_closed_on_every_missing_producer_fact() -> Result<(), String> {
    // No snapshot at all.
    let empty = WorkspaceSession::default();
    match empty.repair_card_document("gap:any", None, None) {
        Ok(value) => return Err(format!("no_snapshot expected: {value}")),
        Err(failure) if failure.code == CODE_NO_SNAPSHOT => {}
        Err(failure) => return Err(format!("unexpected code: {}", failure.code)),
    }
    // Snapshot without bound card producers (committed by a refresh that
    // predates the card projection).
    let output = output(std::slice::from_ref(&super::super::gaps::test_finding()?))?;
    let snapshot =
        Snapshot::from_output(&output, Some("root:sha256:a")).map_err(|failure| failure.detail)?;
    let legacy = WorkspaceSession {
        last_good: Some(Arc::new(snapshot)),
        ..WorkspaceSession::default()
    };
    match legacy.repair_card_document("gap:test:1", None, None) {
        Ok(value) => return Err(format!("producer-less snapshot must fail closed: {value}")),
        Err(failure) if failure.code == CODE_NO_SNAPSHOT => {}
        Err(failure) => return Err(format!("unexpected code: {}", failure.code)),
    }
    // Producers present but no seam binds the item.
    let unbound = session_with_card_producers(None)?;
    match unbound.repair_card_document("gap:test:1", None, Some(Path::new("."))) {
        Ok(value) => return Err(format!("unbound item must fail closed: {value}")),
        Err(failure) if failure.code == CODE_SEAM_NOT_FOUND => {}
        Err(failure) => return Err(format!("unexpected code: {}", failure.code)),
    }
    // Unknown item identity.
    match unbound.repair_card_document("gap:missing", None, None) {
        Ok(value) => return Err(format!("unknown item must fail closed: {value}")),
        Err(failure) if failure.code == CODE_ITEM_NOT_FOUND => {}
        Err(failure) => return Err(format!("unexpected code: {}", failure.code)),
    }
    Ok(())
}

#[test]
fn card_read_refuses_truncated_or_unverified_inventory() -> Result<(), String> {
    use crate::mcp::repair_admission::InventoryCompleteness;
    // #9231: even with the item bound to a seam, a truncated or
    // unverifiable repo inventory refuses with `incomplete_inventory`
    // (the `ripr agent card` kind), ahead of the binding lookup.
    for completeness in [
        InventoryCompleteness::Truncated {
            analyzed: 1,
            total: 5,
        },
        InventoryCompleteness::Unverified("inventory failed".to_string()),
    ] {
        let session = session_with_completeness(None, completeness.clone())?;
        match session.repair_card_document("gap:test:1", None, Some(Path::new("."))) {
            Ok(value) => return Err(format!("{completeness:?} must refuse: {value}")),
            Err(failure) if failure.code == CODE_INCOMPLETE_INVENTORY => {}
            Err(failure) => return Err(format!("unexpected code: {}", failure.code)),
        }
    }
    Ok(())
}

#[test]
fn stale_snapshot_and_in_flight_read_fail_closed() -> Result<(), String> {
    let session = session_with_card_producers(None)?;
    match session.repair_card_document("gap:test:1", Some("snapshot:sha256:old"), None) {
        Ok(value) => return Err(format!("stale snapshot must fail closed: {value}")),
        Err(failure) if failure.code == super::super::workspace::CODE_STALE_SNAPSHOT => {}
        Err(failure) => return Err(format!("unexpected code: {}", failure.code)),
    }
    let in_flight = WorkspaceSession {
        in_flight: true,
        ..WorkspaceSession::default()
    };
    match in_flight.repair_card_document("gap:test:1", None, None) {
        Ok(value) => return Err(format!("in-flight read must fail closed: {value}")),
        Err(failure) if failure.code == super::super::workspace::CODE_ANALYSIS_IN_FLIGHT => {}
        Err(failure) => return Err(format!("unexpected code: {}", failure.code)),
    }
    Ok(())
}

/// #19222: the repair card re-reads the files the snapshot captured, to prove
/// the card still describes the checkout. A checkout can hold a FIFO at a
/// source path, so the custody read must refuse it — the typed
/// `stale_snapshot` refusal — instead of blocking the adapter on `open`
/// forever.
#[cfg(unix)]
#[test]
fn a_fifo_at_a_captured_source_is_refused_instead_of_blocking() -> Result<(), String> {
    let root = temp_root()?;
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("create root: {error}"))?;
    let made = std::process::Command::new("mkfifo")
        .arg(root.join("src/foo.rs"))
        .status()
        .map_err(|error| format!("mkfifo: {error}"))?;
    assert!(made.success(), "mkfifo failed");
    let mut consumed_sources = crate::analysis::consumed_source::ConsumedRustSources::default();
    consumed_sources.record(Path::new("src/foo.rs"), Some(b"pub fn f() {}\n"));
    let finding = super::super::gaps::test_finding()?;
    let snapshot = Snapshot::from_output(
        &output(std::slice::from_ref(&finding))?,
        Some("root:sha256:a"),
    )
    .map_err(|failure| failure.detail)?;
    let producers = SnapshotCardProducers {
        config: RiprConfig::default(),
        consumed_sources,
        repository_head: "abc123".to_string(),
        bindings: Default::default(),
        candidate_seams: Default::default(),
        completeness: crate::mcp::repair_admission::InventoryCompleteness::Complete,
    };
    let item = GapItem::from_finding(&finding, Path::new("."))?;
    // Run on a thread so a regression fails instead of hanging the suite.
    let (tx, rx) = std::sync::mpsc::channel();
    let probe = root.clone();
    std::thread::spawn(move || {
        let _ = tx.send(super::verify_consumed_paths(
            &probe,
            &snapshot,
            &item,
            &producers.consumed_sources,
            &[PathBuf::from("src/foo.rs")],
            "the repair card",
        ));
    });
    let refusal = rx
        .recv_timeout(std::time::Duration::from_secs(20))
        .map_err(|error| format!("the custody read blocked on the FIFO: {error}"))?;
    match refusal {
        Err(failure) if failure.code == CODE_STALE_SNAPSHOT => Ok(()),
        Ok(()) => Err("a FIFO at a captured source must refuse the card".to_string()),
        Err(failure) => Err(format!("unexpected code: {}", failure.code)),
    }
}

#[test]
fn witness_bound_card_projects_the_shared_handoff_card() -> Result<(), String> {
    let entry = weakly_gripped_entry();
    // The finding carries the seam's own producer gap identity, so the
    // shared owner-discriminated matcher binds the witness.
    let canonical_id = repair_packet_eligibility(&entry)
        .readiness
        .canonical_gap_id
        .clone()
        .ok_or_else(|| "fixture seam must name a canonical gap".to_string())?;
    let mut finding = super::super::gaps::test_finding()?;
    let base = finding
        .canonical_gap
        .take()
        .ok_or_else(|| "fixture finding lost its gap".to_string())?;
    finding.canonical_gap = Some(FindingCanonicalGap {
        id: canonical_id.clone(),
        owner: entry.seam.owner().to_string(),
        ..base
    });
    let binding = binding_for(&entry, &finding.id);
    let session = session_with_finding_and_binding(finding, binding)?;
    // The durable attempt store read needs a real directory; an empty
    // temp root inventories as zero attempts.
    let root = temp_root()?;
    std::fs::create_dir_all(&root).map_err(|error| format!("create temp root: {error}"))?;
    let read = session.repair_card_document(&canonical_id, None, Some(&root));
    std::fs::remove_dir_all(&root).map_err(|error| format!("clean temp root: {error}"))?;
    let document = read.map_err(|failure| failure.detail)?;
    if document.pointer("/schema_version").and_then(Value::as_str)
        != Some(REPAIR_CARD_SCHEMA_VERSION)
    {
        return Err(format!("card document lost its schema: {document}"));
    }
    if document
        .pointer("/card/schema_version")
        .and_then(Value::as_str)
        != Some(crate::domain::REPAIR_CARD_SCHEMA_VERSION)
    {
        return Err("the projected card must keep the repair_card.v1 schema".to_string());
    }
    if document
        .pointer("/card/subject/seam_id")
        .and_then(Value::as_str)
        != Some(entry.seam.id().as_str())
    {
        return Err("the card subject must name the bound seam".to_string());
    }
    if document
        .pointer("/card/subject/finding_id")
        .and_then(Value::as_str)
        != Some("finding:test:1")
    {
        return Err("the witness-bound card must name the finding identity".to_string());
    }
    // #11213: the not-ready card carries the finding's own guidance, equal
    // to what ripr_get_gap serves, and names the MCP tool beside every
    // CLI route without rewriting the CLI string.
    let guidance = document
        .get("finding_guidance")
        .ok_or_else(|| format!("a not-ready card must carry finding_guidance: {document}"))?;
    // A not-ready card names no repair start: ripr_prepare_repair would refuse.
    if document.get("repair_route").is_some() {
        return Err(format!(
            "a not-ready card must not name repair_route: {document}"
        ));
    }
    if guidance.pointer("/gap_route/tool").and_then(Value::as_str) != Some("ripr_get_gap") {
        return Err(format!("guidance must route to ripr_get_gap: {guidance}"));
    }
    let gap = session.get_gap(&canonical_id, None).map_err(|f| f.detail)?;
    for field in ["missing", "recommended_next_step"] {
        let served = gap.pointer(&format!("/item/{field}"));
        if served.is_none() || guidance.get(field) != served {
            return Err(format!(
                "guidance {field} must equal ripr_get_gap: {guidance} vs {served:?}"
            ));
        }
    }
    let routes = document
        .get("mcp_detail_routes")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("CLI-only detail routes need MCP twins: {document}"))?;
    let stop_route = document
        .pointer("/card/canonical_next_action/stop/detail_route")
        .and_then(Value::as_str);
    if let Some(stop_route) = stop_route
        && !routes
            .iter()
            .filter_map(|r| r.get("cli_routes").and_then(Value::as_array))
            .flatten()
            .any(|route| route.as_str() == Some(stop_route))
    {
        return Err(format!("stop route lacks its MCP twin: {routes:?}"));
    }
    // The weakly-gripped fixture never exposes a route: the gate stays
    // closed and the wire card carries the typed none, never a weakened
    // or invented next action.
    if document.pointer("/card/next_action") != Some(&Value::Null) {
        return Err("a gated route must project next_action null".to_string());
    }
    if document
        .pointer("/currentness/repository_head")
        .and_then(Value::as_str)
        != Some("abc123")
    {
        return Err("the card must bind the analyzed snapshot head".to_string());
    }
    // #17485: the basis names the read-time evidence re-check, which
    // refuses a changed evidence file with stale_snapshot, instead of saying
    // post-refresh edits stay invisible; the per-card limitations are one
    // non-empty pointer, not four repeated sentences.
    let basis = document
        .pointer("/currentness/basis")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if basis != super::CURRENTNESS_BASIS
        || !basis.contains("stale_snapshot")
        || basis.contains("visible only after")
    {
        return Err(format!("currentness basis drifted: {basis}"));
    }
    if document.get("limitations") != Some(&serde_json::json!([super::CARD_LIMITATIONS])) {
        return Err(format!(
            "card limitations drifted: {:?}",
            document.get("limitations")
        ));
    }
    let snapshot_link = document
        .pointer("/links/snapshot")
        .and_then(Value::as_str)
        .ok_or_else(|| "the card document lost its snapshot link".to_string())?;
    if !snapshot_link.starts_with("ripr://snapshot/snapshot:sha256:") {
        return Err(format!("snapshot link drifted: {snapshot_link}"));
    }
    let references = document
        .pointer("/card/detail_references")
        .and_then(Value::as_array)
        .ok_or_else(|| "card lost its detail references".to_string())?;
    if references.len() != 9 {
        return Err(format!(
            "the wire card must route all nine evidence families, got {}",
            references.len()
        ));
    }
    Ok(())
}

/// #16981: a snapshot analyzed against an explicit base (a `trunk`-only
/// checkout has no default base) serves card CLI routes that replay that
/// base, in the card and in `mcp_detail_routes`; a default-base snapshot
/// keeps the short routes.
#[test]
fn card_cli_routes_carry_the_snapshot_explicit_base() -> Result<(), String> {
    let entry = weakly_gripped_entry();
    let canonical_id = repair_packet_eligibility(&entry)
        .readiness
        .canonical_gap_id
        .clone()
        .ok_or_else(|| "fixture seam must name a canonical gap".to_string())?;
    let mut finding = super::super::gaps::test_finding()?;
    let gap = finding
        .canonical_gap
        .take()
        .ok_or_else(|| "fixture finding lost its gap".to_string())?;
    finding.canonical_gap = Some(FindingCanonicalGap {
        id: canonical_id.clone(),
        owner: entry.seam.owner().to_string(),
        ..gap
    });
    let root = temp_root()?;
    std::fs::create_dir_all(&root).map_err(|error| format!("create temp root: {error}"))?;
    let read = |base: Option<&str>| -> Result<Vec<String>, String> {
        let mut session =
            session_with_finding_and_binding(finding.clone(), binding_for(&entry, &finding.id))?;
        if let Some(snapshot) = session.last_good.as_mut().and_then(Arc::get_mut) {
            snapshot.base = base.map(str::to_string);
        }
        let document = session
            .repair_card_document(&canonical_id, None, Some(&root))
            .map_err(|failure| failure.detail)?;
        let mut routes = document
            .pointer("/card/detail_references")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("card lost its detail references: {document}"))?
            .iter()
            .filter_map(|reference| reference.get("route").and_then(Value::as_str))
            .map(str::to_string)
            .collect::<Vec<_>>();
        routes.extend(
            document
                .get("mcp_detail_routes")
                .and_then(Value::as_array)
                .ok_or_else(|| format!("CLI routes need MCP twins: {document}"))?
                .iter()
                .filter_map(|entry| entry.get("cli_routes").and_then(Value::as_array))
                .flatten()
                .filter_map(Value::as_str)
                .map(|route| format!("mcp:{route}")),
        );
        Ok(routes)
    };
    let named = read(Some("trunk"));
    let default = read(None);
    std::fs::remove_dir_all(&root).map_err(|error| format!("clean temp root: {error}"))?;
    let (named, default) = (named?, default?);
    for expected in [
        "ripr explain --base trunk finding:test:1",
        "ripr check --base trunk --json",
        "mcp:ripr explain --base trunk finding:test:1",
        "mcp:ripr check --base trunk --json",
    ] {
        if !named.iter().any(|route| route == expected) {
            return Err(format!("explicit-base card lacks `{expected}`: {named:?}"));
        }
    }
    if named
        .iter()
        .any(|route| route.ends_with("ripr check --json") || route.contains("ripr explain finding"))
    {
        return Err(format!(
            "explicit-base card kept a base-less route: {named:?}"
        ));
    }
    for expected in [
        "ripr explain finding:test:1",
        "ripr check --json",
        "mcp:ripr explain finding:test:1",
        "mcp:ripr check --json",
    ] {
        if !default.iter().any(|route| route == expected) {
            return Err(format!("default-base card lacks `{expected}`: {default:?}"));
        }
    }
    if default.iter().any(|route| route.contains("--base")) {
        return Err(format!("default-base card invented a base: {default:?}"));
    }
    Ok(())
}

#[test]
fn refusal_kinds_travel_under_their_pinned_wire_spellings() -> Result<(), String> {
    let cases = [
        (
            AgentCardError::refusal(
                AgentCardRefusalKind::SeamNotFound,
                "seam missing".to_string(),
            ),
            CODE_SEAM_NOT_FOUND,
        ),
        (
            AgentCardError::refusal(
                AgentCardRefusalKind::IdentityUnnameable,
                "no portable identity".to_string(),
            ),
            CODE_IDENTITY_UNNAMEABLE,
        ),
        (
            AgentCardError::refusal(
                AgentCardRefusalKind::BudgetOverflow,
                "card exceeded its budget".to_string(),
            ),
            CODE_BUDGET_OVERFLOW,
        ),
        (
            AgentCardError::refusal(
                AgentCardRefusalKind::IncompleteInventory,
                "the candidate inventory was truncated".to_string(),
            ),
            // A truncated or unverified repo-wide seam inventory raises
            // this refusal on the card read (#9231); a kind must map to
            // the same machine state on every transport.
            CODE_INCOMPLETE_INVENTORY,
        ),
        (
            AgentCardError::operational("the producer could not complete".to_string()),
            CODE_ANALYSIS_FAILED,
        ),
    ];
    for (error, expected) in cases {
        let failure = agent_card_failure(error);
        if failure.code != expected {
            return Err(format!(
                "expected {expected}, got {} ({})",
                failure.code, failure.detail
            ));
        }
        if failure.detail.is_empty() || failure.recovery.is_empty() {
            return Err("typed failures must carry detail and recovery".to_string());
        }
    }
    Ok(())
}

/// #15240: the rendered recommendation is stable path text, so a selected
/// test named `tests/pric%ing.rs` renders as `tests/pric%25ing.rs`. The
/// custody list must hold the native spelling only: an edit to an
/// unrelated captured file literally named `tests/pric%25ing.rs` is not a
/// drift (control), while an edit to the selected test is.
#[test]
fn custody_paths_decode_a_percent_named_recommendation() -> Result<(), String> {
    use crate::output::agent_seam_packets::{
        TASK_WRITE_TARGETED_TEST, recommended_test_for, task_for,
    };
    let selected = "tests/pric%ing.rs";
    let unrelated = "tests/pric%25ing.rs";
    let mut entry = weakly_gripped_entry();
    // Make the seam actionable, the shape the packet producer's own
    // targeted-test fixture uses: a free owner call, a passing
    // discriminate stage with an observed value, and one missing
    // equality-boundary discriminator.
    entry.seam = entry
        .seam
        .clone()
        .with_owner_call(crate::analysis::seams::OwnerCallShape::Free);
    entry.evidence.discriminate = stage(crate::domain::StageState::Yes);
    entry.evidence.observed_values = vec![
        crate::domain::ValueFact {
            line: 12,
            text: "discounted_total(50, 100)".to_string(),
            value: "50".to_string(),
            context: crate::domain::ValueContext::FunctionArgument,
        }
        .into(),
    ];
    entry.evidence.missing_discriminators = vec![crate::domain::MissingDiscriminatorFact {
        value: "discount_threshold (equality boundary)".to_string(),
        reason: "observed values do not include the equality-boundary case".to_string(),
        flow_sink: None,
        shape: crate::domain::DiscriminatorShape::Other,
        drafted_boundary: None,
    }];
    let grip = entry
        .evidence
        .related_tests
        .first_mut()
        .and_then(Arc::get_mut)
        .ok_or("fixture related test must be uniquely owned")?;
    grip.file = PathBuf::from(selected);
    grip.test_target = Some(TestTargetEvidence::fixture(
        "discounted_total_boundary",
        Path::new(selected),
        12,
    ));
    // Preconditions: the recommendation branch runs and renders the
    // encoded spelling, so the collision this test guards is real.
    if task_for(&entry) != TASK_WRITE_TARGETED_TEST {
        return Err(format!(
            "fixture must route a targeted test, got {}",
            task_for(&entry)
        ));
    }
    let rendered = recommended_test_for(&entry).file;
    if rendered != unrelated {
        return Err(format!(
            "fixture recommendation must render {unrelated}, got {rendered}"
        ));
    }
    let paths = crate::app::repair_card_handoff::evidence_probe_paths(&entry);
    let expected = vec![PathBuf::from("src/pricing.rs"), PathBuf::from(selected)];
    if paths != expected {
        return Err(format!(
            "custody paths must keep native spellings, got {paths:?}"
        ));
    }
    let mut consumed = crate::analysis::consumed_source::ConsumedRustSources::default();
    consumed.record(Path::new("src/pricing.rs"), Some(b"fn a() {}\n"));
    consumed.record(Path::new(selected), Some(b"fn t() {}\n"));
    consumed.record(Path::new(unrelated), Some(b"fn u() {}\n"));
    fn read(edited: &'static str) -> impl FnMut(&Path) -> Option<Vec<u8>> {
        move |path: &Path| {
            let text = path.to_str()?;
            Some(match text {
                "src/pricing.rs" => b"fn a() {}\n".to_vec(),
                _ if text == edited => b"edited\n".to_vec(),
                "tests/pric%ing.rs" => b"fn t() {}\n".to_vec(),
                "tests/pric%25ing.rs" => b"fn u() {}\n".to_vec(),
                _ => return None,
            })
        }
    }
    if let Some(drift) = consumed.first_drift(paths.iter().map(PathBuf::as_path), read(unrelated)) {
        return Err(format!(
            "an edit to the unrelated file must not block the card: {}",
            drift.describe()
        ));
    }
    if consumed
        .first_drift(paths.iter().map(PathBuf::as_path), read(selected))
        .is_none()
    {
        return Err("an edit to the selected test must be a custody drift".to_string());
    }
    Ok(())
}

/// #15240: preparing a bound item also checks the item's own file and its
/// fix-site file, which the seam's evidence files need not include. Here
/// the fix site (`tests/checkout.rs`) is not one of the seam's evidence
/// files (`src/pricing.rs`, `tests/pricing.rs`); unchanged bytes prepare
/// the ready transaction (control), changed bytes are refused as stale.
#[test]
fn prepare_checks_a_bound_item_fix_site_outside_the_seam_evidence() -> Result<(), String> {
    let dir = temp_root()?;
    std::fs::create_dir_all(dir.join("src")).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(dir.join("tests")).map_err(|error| error.to_string())?;
    std::fs::write(dir.join("src/lib.rs"), b"fn a() {}\n").map_err(|error| error.to_string())?;
    let fix = dir.join("tests/checkout.rs");
    std::fs::write(&fix, b"fn t() {}\n").map_err(|error| error.to_string())?;
    let entry = weakly_gripped_entry();
    if crate::app::repair_card_handoff::evidence_probe_paths(&entry)
        .iter()
        .any(|path| path == Path::new("tests/checkout.rs"))
    {
        return Err("fixture fix site must lie outside the seam evidence".to_string());
    }
    let mut session = crate::mcp::repair::tests::session_with(
        &[super::super::gaps::test_finding()?],
        "root:sha256:a",
    )?;
    let snapshot = session
        .last_good
        .as_mut()
        .and_then(Arc::get_mut)
        .ok_or("fixture snapshot must be uniquely owned")?;
    let fix_site = snapshot
        .require_item("gap:test:1")
        .map_err(|failure| failure.detail)?
        .repair_readiness
        .fix_site
        .as_ref()
        .map(|site| site.file.clone());
    if fix_site.as_deref() != Some("tests/checkout.rs") {
        return Err(format!("fixture fix site moved: {fix_site:?}"));
    }
    // The item file is captured too: a bound item's own file with no
    // digest is refused as not verifiable, which would mask the control.
    let mut consumed = crate::analysis::consumed_source::ConsumedRustSources::default();
    consumed.record(Path::new("src/lib.rs"), Some(b"fn a() {}\n"));
    consumed.record(Path::new("tests/checkout.rs"), Some(b"fn t() {}\n"));
    snapshot.card_producers = Some(SnapshotCardProducers {
        config: RiprConfig::default(),
        consumed_sources: consumed,
        repository_head: "abc123".to_string(),
        bindings: vec![binding_for(&entry, "finding:test:1")],
        candidate_seams: vec![entry.clone()],
        completeness: crate::mcp::repair_admission::InventoryCompleteness::Complete,
    });
    let prepare = |session: &mut WorkspaceSession| {
        session.prepare_repair("gap:test:1", None, Some("root:sha256:a"), Some(&dir))
    };
    // Control: the unchanged tree mints the ready transaction.
    let control = prepare(&mut session)
        .map_err(|failure| format!("unchanged bound item must prepare: {}", failure.detail))?;
    if control.pointer("/repair_packet_ready") != Some(&serde_json::Value::Bool(true))
        || control.pointer("/attempt/attempt_id").is_none()
    {
        return Err(format!("unchanged bound item must be ready: {control}"));
    }
    std::fs::write(&fix, b"fn changed() {}\n").map_err(|error| error.to_string())?;
    let result = prepare(&mut session);
    std::fs::remove_dir_all(&dir).map_err(|error| error.to_string())?;
    match result {
        Err(failure)
            if failure.code == CODE_STALE_SNAPSHOT
                && failure.detail.contains("tests/checkout.rs") =>
        {
            Ok(())
        }
        other => Err(format!("changed bound fix site must be stale: {other:?}")),
    }
}

/// #15908/#15240: a rendered item or fix-site spelling converts to the
/// native digest key without folding a Unix file-name backslash into a
/// separator; `%5C` decodes to that byte, and a `./` prefix is dropped.
#[test]
fn native_item_path_keeps_a_unix_backslash_file_name_byte() -> Result<(), String> {
    let cases: [(&str, &str); 3] = [
        ("./src/lib.rs", "src/lib.rs"),
        (
            "src/a%5Cb.rs",
            if cfg!(windows) {
                "src/a/b.rs"
            } else {
                "src/a\\b.rs"
            },
        ),
        ("src/discount%25.rs", "src/discount%.rs"),
    ];
    for (rendered, native) in cases {
        if native_item_path(rendered) != Path::new(native) {
            return Err(format!(
                "{rendered}: expected {native}, got {}",
                native_item_path(rendered).display()
            ));
        }
    }
    if cfg!(unix) && native_item_path("src\\lib.rs") == Path::new("src/lib.rs") {
        return Err("a Unix backslash must stay a file-name byte".to_string());
    }
    Ok(())
}

#[test]
fn seam_binding_requires_the_gap_owner_match() -> Result<(), String> {
    let entry = weakly_gripped_entry();
    repair_packet_eligibility(&entry)
        .readiness
        .canonical_gap_id
        .as_ref()
        .ok_or_else(|| "fixture seam must name a canonical gap".to_string())?;
    let output = output(std::slice::from_ref(&super::super::gaps::test_finding()?))?;
    let mut snapshot =
        Snapshot::from_output(&output, Some("root:sha256:a")).map_err(|failure| failure.detail)?;
    // The binding names the snapshot item itself (`finding:test:1`), so the
    // read proceeds past binding selection and the fail-closed result
    // can only come from the owner discrimination: the fixture finding's
    // gap owner (`checkout`) is not the seam's owner
    // (`pricing::discounted_total`), so no committed finding names this
    // item with the bound seam's owner.
    snapshot.card_producers = Some(SnapshotCardProducers {
        config: RiprConfig::default(),
        consumed_sources: Default::default(),
        repository_head: "abc123".to_string(),
        bindings: vec![binding_for(&entry, "finding:test:1")],
        candidate_seams: vec![entry.clone()],
        completeness: crate::mcp::repair_admission::InventoryCompleteness::Complete,
    });
    let session = WorkspaceSession {
        last_good: Some(Arc::new(snapshot)),
        ..WorkspaceSession::default()
    };
    match session.repair_card_document("gap:test:1", None, None) {
        Ok(value) => Err(format!(
            "owner-mismatched binding must fail closed: {value}"
        )),
        Err(failure) if failure.code == CODE_SEAM_NOT_FOUND => Ok(()),
        Err(failure) => Err(format!("unexpected code: {}", failure.code)),
    }
}

#[test]
fn item_binding_owner_discriminates_at_bind_time() -> Result<(), String> {
    let entry = weakly_gripped_entry();
    let canonical_id = repair_packet_eligibility(&entry)
        .readiness
        .canonical_gap_id
        .clone()
        .ok_or_else(|| "fixture seam must name a canonical gap".to_string())?;
    let owner = entry.seam.owner().to_string();
    // Positive: a finding that names the readiness gap with this seam's
    // owner credits the seam with the item at bind time.
    let mut finding = super::super::gaps::test_finding()?;
    let gap = finding
        .canonical_gap
        .as_mut()
        .ok_or_else(|| "fixture finding must name a canonical gap".to_string())?;
    gap.id = canonical_id.clone();
    gap.owner = owner;
    let matched_output = output(std::slice::from_ref(&finding))?;
    let snapshot = Snapshot::from_output(&matched_output, Some("root:sha256:a"))
        .map_err(|failure| failure.detail)?;
    let bound = item_bound_by_seam(&snapshot, &entry, std::slice::from_ref(&entry))
        .ok_or_else(|| "owner-matching seam must bind its item at bind time".to_string())?;
    if bound.canonical_id != canonical_id {
        return Err(format!("bound the wrong item: {}", bound.canonical_id));
    }
    // Negative: a finding that names the same gap with a different owner
    // must not credit this seam with the item — the committed finding is
    // the producer of the gap-to-owner record, so the bind fails closed.
    let mut other = super::super::gaps::test_finding()?;
    let other_gap = other
        .canonical_gap
        .as_mut()
        .ok_or_else(|| "fixture finding must name a canonical gap".to_string())?;
    other_gap.id = canonical_id;
    other_gap.owner = "checkout".to_string();
    let other_output = output(std::slice::from_ref(&other))?;
    let other_snapshot = Snapshot::from_output(&other_output, Some("root:sha256:a"))
        .map_err(|failure| failure.detail)?;
    if item_bound_by_seam(&other_snapshot, &entry, std::slice::from_ref(&entry)).is_some() {
        return Err("owner-mismatched seam must bind no item at bind time".to_string());
    }
    Ok(())
}

/// A live-shaped headline seam: the file and rust-index symbol-id owner a
/// produced B4-style finding names, with no related-test evidence (the
/// bind needs identity only, never grip).
fn live_shaped_entry() -> ClassifiedSeam {
    live_shaped_entry_at(12)
}

fn live_shaped_entry_at(byte_offset: usize) -> ClassifiedSeam {
    let seam = RepoSeam::new(
        "src/lib.rs",
        "src/lib.rs::discounted_total",
        SeamKind::PredicateBoundary,
        byte_offset,
        2,
        "amount > discount_threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount > discount_threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let seam_id = seam.id().clone();
    ClassifiedSeam {
        seam,
        evidence: TestGripEvidence {
            seam_id,
            related_tests: vec![Arc::new(RelatedTestGrip {
                assertion_targets_non_function: None,
                test_name: "discounted_total_boundary".to_string(),
                file: PathBuf::from("tests/pricing.rs"),
                line: 12,
                test_target: Some(TestTargetEvidence::fixture(
                    "discounted_total_boundary",
                    Path::new("tests/pricing.rs"),
                    12,
                )),
                oracle_kind: OracleKind::ExactValue,
                oracle_strength: OracleStrength::Strong,
                evidence_summary: "asserts the discounted total".to_string(),
                relation_reason: crate::domain::RelationReason::DirectOwnerCall,
                relation_confidence: crate::domain::RelationConfidence::High,
            })],
            reach: stage(crate::domain::StageState::Yes),
            unresolved_reach_limit: None,
            activate: stage(crate::domain::StageState::Yes),
            propagate: stage(crate::domain::StageState::Yes),
            observe: stage(crate::domain::StageState::Yes),
            discriminate: stage(crate::domain::StageState::No),
            observed_values: Vec::new(),
            missing_discriminators: Vec::new(),
            statically_contradicted_related_tests: 0,
            new_test_target: None,
            repair_target_spelled_function_names: BTreeMap::new(),
        },
        class: SeamGripClass::WeaklyGripped,
    }
}

/// #7162: a produced finding whose gap structurally names the seam binds
/// the seam to the finding's item — the join the content-hash branch can
/// never make. A sibling owner and an ambiguous duplicate twin both bind
/// nothing.
#[test]
fn producer_shaped_finding_binds_its_item_at_bind_time() -> Result<(), String> {
    let entry = live_shaped_entry();
    let producer_id = "gap:rust:src/lib.rs:discounted_total:predicate_boundary:predicate:amount==discount_threshold";
    let seam_gap_id = repair_packet_eligibility(&entry)
        .readiness
        .canonical_gap_id
        .clone()
        .ok_or_else(|| "fixture seam must name a canonical gap".to_string())?;
    if producer_id == seam_gap_id {
        return Err("the producer id must differ from the content-hash id".to_string());
    }
    // Positive: the unique producer match binds the finding's item.
    let mut finding = super::super::gaps::test_finding()?;
    let gap = finding
        .canonical_gap
        .as_mut()
        .ok_or_else(|| "fixture finding must name a canonical gap".to_string())?;
    gap.id = producer_id.to_string();
    gap.file = "src/lib.rs".to_string();
    gap.owner = "discounted_total".to_string();
    gap.probe_kind = "predicate".to_string();
    // #7177: the probe line must fall on the seam.
    finding.probe.location.line = entry.seam.display_line();
    let matched_output = output(std::slice::from_ref(&finding))?;
    let snapshot = Snapshot::from_output(&matched_output, Some("root:sha256:a"))
        .map_err(|failure| failure.detail)?;
    let bound = item_bound_by_seam(&snapshot, &entry, std::slice::from_ref(&entry))
        .ok_or_else(|| "producer-shaped seam must bind its item at bind time".to_string())?;
    if bound.canonical_id != producer_id {
        return Err(format!("bound the wrong item: {}", bound.canonical_id));
    }
    // Negative: the same gap shape with a sibling owner binds nothing.
    let mut other = super::super::gaps::test_finding()?;
    let other_gap = other
        .canonical_gap
        .as_mut()
        .ok_or_else(|| "fixture finding must name a canonical gap".to_string())?;
    other_gap.id = producer_id.to_string();
    other_gap.file = "src/lib.rs".to_string();
    other_gap.owner = "other_total".to_string();
    other_gap.probe_kind = "predicate".to_string();
    let other_output = output(std::slice::from_ref(&other))?;
    let other_snapshot = Snapshot::from_output(&other_output, Some("root:sha256:a"))
        .map_err(|failure| failure.detail)?;
    if item_bound_by_seam(&other_snapshot, &entry, std::slice::from_ref(&entry)).is_some() {
        return Err("a sibling owner's gap must bind no item at bind time".to_string());
    }
    // Negative: twin findings sharing the shape are ambiguous and bind
    // nothing rather than crediting the seam with a sibling's item.
    let mut twin = finding.clone();
    twin.id = "finding:test:2".to_string();
    let twin_output = output(&[finding, twin])?;
    let twin_snapshot = Snapshot::from_output(&twin_output, Some("root:sha256:a"))
        .map_err(|failure| failure.detail)?;
    if item_bound_by_seam(&twin_snapshot, &entry, std::slice::from_ref(&entry)).is_some() {
        return Err("ambiguous producer twins must bind no item at bind time".to_string());
    }
    Ok(())
}

/// #7162: binding is not projection — an exposed finding (which the
/// witness authority deliberately refuses to relabel as a gap) still binds
/// its seam to its item; the card simply carries no witness, exactly like
/// the CLI card for the same seam.
#[test]
fn exposed_finding_binds_its_item_without_projecting_a_witness() -> Result<(), String> {
    let entry = live_shaped_entry();
    let producer_id = "gap:rust:src/lib.rs:discounted_total:predicate_boundary:predicate:amount==discount_threshold";
    let mut finding = super::super::gaps::test_finding()?;
    finding.class = ExposureClass::Exposed;
    finding.activation.missing_discriminators.clear();
    let gap = finding
        .canonical_gap
        .as_mut()
        .ok_or_else(|| "fixture finding must name a canonical gap".to_string())?;
    gap.id = producer_id.to_string();
    gap.file = "src/lib.rs".to_string();
    gap.owner = "discounted_total".to_string();
    gap.probe_kind = "predicate".to_string();
    // #7177: the probe line must fall on the seam.
    finding.probe.location.line = entry.seam.display_line();
    let matched_output = output(std::slice::from_ref(&finding))?;
    let snapshot = Snapshot::from_output(&matched_output, Some("root:sha256:a"))
        .map_err(|failure| failure.detail)?;
    let bound = item_bound_by_seam(&snapshot, &entry, std::slice::from_ref(&entry))
        .ok_or_else(|| "an exposed finding must still bind its item".to_string())?;
    if bound.canonical_id != producer_id {
        return Err(format!("bound the wrong item: {}", bound.canonical_id));
    }
    let readiness = repair_packet_eligibility(&entry).readiness;
    if witness_from_findings(
        &snapshot.findings,
        &entry,
        readiness.canonical_gap_id.as_deref(),
        std::slice::from_ref(&entry),
    )
    .is_some()
    {
        return Err("an exposed finding must project no witness".to_string());
    }
    Ok(())
}

/// #7179: nested-span collision — two headline predicate boundaries in one
/// function (same file/owner/kind) where an outer span strictly encloses an
/// inner span (e.g. `(a > 10) == flag` lines 2..4 vs `a > 10` line 2..2).
/// One producer finding at the inner comparison's line binds the inner seam
/// only and never the outer seam, preserving the inner binding in MCP.
#[test]
fn nested_seam_binds_inner_and_refuses_outer_at_bind_time() -> Result<(), String> {
    let outer_span = crate::analysis::seams::SeamSpan {
        start_line: 2,
        start_column: 1,
        end_line: 4,
        end_column: 10,
    };
    let inner_span = crate::analysis::seams::SeamSpan {
        start_line: 2,
        start_column: 5,
        end_line: 2,
        end_column: 11,
    };
    let mut outer = live_shaped_entry_at(12);
    outer.seam = outer.seam.with_span(outer_span);
    let mut inner = live_shaped_entry_at(16);
    inner.seam = inner.seam.with_span(inner_span);
    let candidates = [outer.clone(), inner.clone()];

    let producer_id = "gap:rust:src/lib.rs:discounted_total:predicate_boundary:predicate:amount==discount_threshold";
    let mut finding = super::super::gaps::test_finding()?;
    let gap = finding
        .canonical_gap
        .as_mut()
        .ok_or_else(|| "fixture finding must name a canonical gap".to_string())?;
    gap.id = producer_id.to_string();
    gap.file = "src/lib.rs".to_string();
    gap.owner = "discounted_total".to_string();
    gap.probe_kind = "predicate".to_string();
    finding.probe.location.line = 2;

    let matched_output = output(std::slice::from_ref(&finding))?;
    let snapshot = Snapshot::from_output(&matched_output, Some("root:sha256:a"))
        .map_err(|failure| failure.detail)?;

    let inner_bound = item_bound_by_seam(&snapshot, &inner, &candidates);
    if inner_bound.is_none() {
        return Err("the inner seam must bind the finding on its span".to_string());
    }

    let outer_bound = item_bound_by_seam(&snapshot, &outer, &candidates);
    if outer_bound.is_some() {
        return Err("the outer seam must not bind the inner finding's item".to_string());
    }

    // When candidates are recorded, inner resolves the card document while
    // outer fails closed with seam_not_found.
    let mut session_snapshot = snapshot;
    session_snapshot.card_producers = Some(SnapshotCardProducers {
        config: RiprConfig::default(),
        consumed_sources: Default::default(),
        repository_head: "abc123".to_string(),
        bindings: vec![binding_for(&inner, &finding.id)],
        candidate_seams: candidates.to_vec(),
        completeness: crate::mcp::repair_admission::InventoryCompleteness::Complete,
    });
    let session = WorkspaceSession {
        last_good: Some(Arc::new(session_snapshot)),
        ..WorkspaceSession::default()
    };
    let root = temp_root()?;
    std::fs::create_dir_all(&root).map_err(|error| format!("create temp root: {error}"))?;
    let read = session.repair_card_document(producer_id, None, Some(&root));
    std::fs::remove_dir_all(&root).map_err(|error| format!("clean temp root: {error}"))?;
    let card_doc =
        read.map_err(|fail| format!("inner repair card document failed: {}", fail.detail))?;
    if card_doc.is_null() {
        return Err("inner repair card document must not be null".to_string());
    }

    // Negative: if outer were somehow bound, re-verification at read time refuses outer.
    let mut outer_session_snapshot = Snapshot::from_output(&matched_output, Some("root:sha256:a"))
        .map_err(|failure| failure.detail)?;
    outer_session_snapshot.card_producers = Some(SnapshotCardProducers {
        config: RiprConfig::default(),
        consumed_sources: Default::default(),
        repository_head: "abc123".to_string(),
        bindings: vec![binding_for(&outer, &finding.id)],
        candidate_seams: candidates.to_vec(),
        completeness: crate::mcp::repair_admission::InventoryCompleteness::Complete,
    });
    let outer_session = WorkspaceSession {
        last_good: Some(Arc::new(outer_session_snapshot)),
        ..WorkspaceSession::default()
    };
    let root = temp_root()?;
    std::fs::create_dir_all(&root).map_err(|error| format!("create temp root: {error}"))?;
    let outer_read = outer_session.repair_card_document(producer_id, None, Some(&root));
    std::fs::remove_dir_all(&root).map_err(|error| format!("clean temp root: {error}"))?;
    match outer_read {
        Err(failure) if failure.code == CODE_SEAM_NOT_FOUND => {}
        other => {
            return Err(format!(
                "outer seam must fail with seam_not_found, got: {other:?}"
            ));
        }
    }

    Ok(())
}

/// #7162: an item claimed by two sibling seams binds neither — the
/// ambiguity is refused at commit time instead of letting the read bind
/// the first claimant.
#[test]
fn retain_unambiguous_item_bindings_drops_shared_items() -> Result<(), String> {
    let entry = weakly_gripped_entry();
    let mut bindings = vec![
        binding_for(&entry, "gap:shared"),
        binding_for(&entry, "gap:shared"),
        binding_for(&entry, "gap:single"),
    ];
    retain_unambiguous_item_bindings(&mut bindings);
    if bindings.len() != 1 {
        return Err(format!(
            "shared claims must drop, leaving one binding: {}",
            bindings.len()
        ));
    }
    if bindings[0].item_finding_id != "gap:single" {
        return Err("the singleton claim must survive".to_string());
    }
    Ok(())
}

/// A snapshot whose single item carries `finding_id` and whose complete
/// card producers bind no seam at all, so the card read reaches the shared
/// unknown-item resolver.
fn unbound_session_for_finding_id(finding_id: &str) -> Result<WorkspaceSession, String> {
    let mut finding = super::super::gaps::test_finding()?;
    finding.id = finding_id.to_string();
    let output = output(std::slice::from_ref(&finding))?;
    let mut snapshot =
        Snapshot::from_output(&output, Some("root:sha256:a")).map_err(|failure| failure.detail)?;
    snapshot.card_producers = Some(SnapshotCardProducers {
        config: RiprConfig::default(),
        consumed_sources: Default::default(),
        repository_head: "abc123".to_string(),
        bindings: Vec::new(),
        candidate_seams: Vec::new(),
        completeness: crate::mcp::repair_admission::InventoryCompleteness::Complete,
    });
    Ok(WorkspaceSession {
        last_good: Some(Arc::new(snapshot)),
        ..WorkspaceSession::default()
    })
}

/// A non-Rust item's `seam_not_found` is a terminal state the shared reason
/// sentence names, so its recovery and derived remedy must not send an agent
/// back to `ripr_list_gaps` to retry (an endless loop); they route to the
/// same manual route `ripr_prepare_repair` gives.
#[test]
fn terminal_seam_not_found_never_routes_back_to_relist_and_retry() -> Result<(), String> {
    let read = |finding_id: &str| -> Result<AttemptFailure, String> {
        match unbound_session_for_finding_id(finding_id)?.repair_card_document(
            "gap:test:1",
            None,
            Some(Path::new(".")),
        ) {
            Ok(value) => Err(format!("unbound item must fail closed: {value}")),
            Err(failure) if failure.code == CODE_SEAM_NOT_FOUND => Ok(failure),
            Err(failure) => Err(format!("unexpected code: {}", failure.code)),
        }
    };
    for terminal_id in [
        "probe:calc.py:python_preview:a25bff80",
        "probe:src/a.ts:typescript_preview:0123abcd",
    ] {
        let failure = read(terminal_id)?;
        if !failure.detail.contains("terminal state") {
            return Err(format!(
                "{terminal_id}: the shared terminal reason must survive: {}",
                failure.detail
            ));
        }
        if failure.recovery.contains("ripr_list_gaps") {
            return Err(format!(
                "{terminal_id}: a terminal refusal must not route to re-listing: {}",
                failure.recovery
            ));
        }
        let remedy = &failure.value()["remedy"];
        if remedy["tool"] != "ripr_get_gap" || remedy["retry_stated"] != false {
            return Err(format!(
                "{terminal_id}: remedy must route to ripr_get_gap without a retry: {remedy}"
            ));
        }
    }
    // The other terminal branch: a static_unknown finding id never gains a
    // seam either, so it must not route back to re-listing.
    let static_unknown = read("probe:src/a.rs:static_unknown:0123abcd")?;
    let remedy = &static_unknown.value()["remedy"];
    if static_unknown.recovery.contains("ripr_list_gaps")
        || remedy["tool"] != "ripr_get_gap"
        || remedy["retry_stated"] != false
    {
        return Err(format!(
            "a static_unknown id must route to ripr_get_gap without a retry: {} / {remedy}",
            static_unknown.recovery
        ));
    }
    // An in-snapshot Rust id with no seam is covered by
    // listed_rust_id_without_a_seam_never_routes_back_to_relist (#16996).
    Ok(())
}

/// A snapshot whose single item carries `finding_id` and whose complete card
/// producers hold no seam at all, so a card read of that listed item reaches
/// the shared unknown-item resolver.
fn session_listing_unbound_finding(finding_id: &str) -> Result<WorkspaceSession, String> {
    let mut finding = super::super::gaps::test_finding()?;
    finding.id = finding_id.to_string();
    let output = output(std::slice::from_ref(&finding))?;
    let mut snapshot =
        Snapshot::from_output(&output, Some("root:sha256:a")).map_err(|failure| failure.detail)?;
    snapshot.card_producers = Some(SnapshotCardProducers {
        config: RiprConfig::default(),
        consumed_sources: Default::default(),
        repository_head: "abc123".to_string(),
        bindings: Vec::new(),
        candidate_seams: Vec::new(),
        completeness: crate::mcp::repair_admission::InventoryCompleteness::Complete,
    });
    Ok(WorkspaceSession {
        last_good: Some(Arc::new(snapshot)),
        ..WorkspaceSession::default()
    })
}

/// #16996: a fresh Rust probe id the snapshot lists, which the seam
/// inventory resolves to no seam (a compound `while` condition whose seams
/// name only its sub-expressions), must not be called stale nor routed back
/// to `ripr_list_gaps`: re-listing returns the same id and the agent loops.
/// It routes to the manual `ripr_get_gap` route with no retry. A non-Rust
/// listed item keeps the CLI's terminal cause on the same route; an id the
/// snapshot does not hold (the genuinely stale case) still refuses with
/// `item_not_found` and keeps the re-list-then-retry route.
#[test]
fn listed_rust_id_without_a_seam_never_routes_back_to_relist() -> Result<(), String> {
    let fresh = "probe:src_ast_parse.rs:predicate:2745328f";
    let session = session_listing_unbound_finding(fresh)?;
    // Precondition: the id is in the current snapshot.
    if session
        .active_snapshot(None)
        .map_err(|failure| failure.detail)?
        .item(fresh)
        .is_none()
    {
        return Err("fixture must list the fresh id in the snapshot".to_string());
    }
    let failure = match session.repair_card_document(fresh, None, Some(Path::new("."))) {
        Ok(value) => return Err(format!("unbound listed item must fail closed: {value}")),
        Err(failure) if failure.code == CODE_SEAM_NOT_FOUND => failure,
        Err(failure) => return Err(format!("unexpected code: {}", failure.code)),
    };
    if failure.detail.contains("stale") || !failure.detail.contains("in the current snapshot") {
        return Err(format!(
            "a listed id must be called current, never stale: {}",
            failure.detail
        ));
    }
    if failure.recovery.contains("ripr_list_gaps") {
        return Err(format!(
            "a listed id must not route back to re-listing: {}",
            failure.recovery
        ));
    }
    let remedy = &failure.value()["remedy"];
    if remedy["tool"] != "ripr_get_gap" || remedy["retry_stated"] != false {
        return Err(format!(
            "remedy must route to ripr_get_gap without a retry: {remedy}"
        ));
    }

    // Alternate: a listed non-Rust item keeps the CLI's terminal cause and
    // the same non-looping route.
    let python = "probe:calc.py:python_preview:a25bff80";
    let failure = match session_listing_unbound_finding(python)?.repair_card_document(
        python,
        None,
        Some(Path::new(".")),
    ) {
        Ok(value) => return Err(format!("non-Rust item must fail closed: {value}")),
        Err(failure) if failure.code == CODE_SEAM_NOT_FOUND => failure,
        Err(failure) => return Err(format!("unexpected code: {}", failure.code)),
    };
    if !failure.detail.contains("covers Rust files only")
        || failure.value()["remedy"]["tool"] != "ripr_get_gap"
    {
        return Err(format!(
            "non-Rust item must keep the CLI cause and the gap route: {} / {}",
            failure.detail,
            failure.value()["remedy"]
        ));
    }

    // Negative: an id the snapshot does not hold is the stale case and
    // keeps the re-list-then-retry route.
    let stale = "probe:src_ast_parse.rs:predicate:00000000";
    let failure = match session.repair_card_document(stale, None, Some(Path::new("."))) {
        Ok(value) => return Err(format!("unlisted id must fail closed: {value}")),
        Err(failure) if failure.code == CODE_ITEM_NOT_FOUND => failure,
        Err(failure) => return Err(format!("unexpected code: {}", failure.code)),
    };
    let remedy = &failure.value()["remedy"];
    if remedy["tool"] != "ripr_list_gaps" || remedy["retry_stated"] != true {
        return Err(format!(
            "an unlisted id must keep the re-list-then-retry route: {remedy}"
        ));
    }
    Ok(())
}
