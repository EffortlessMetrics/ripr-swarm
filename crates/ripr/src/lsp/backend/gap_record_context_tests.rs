#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_ROOT_SEQUENCE: AtomicUsize = AtomicUsize::new(0);

fn top_gap_named(canonical_gap_id: &str) -> super::super::gap_artifacts::ValidatedGapArtifact {
    use super::super::gap_artifacts::{
        GapArtifactCorpusCurrentness, GapArtifactIdentity, ValidatedActionableGapsArtifact,
        ValidatedGapArtifact, ValidatedGapArtifactCommon,
    };
    ValidatedGapArtifact::ActionableGaps(ValidatedActionableGapsArtifact {
        common: ValidatedGapArtifactCommon {
            repair_kind: None,
            root: None,
            language: None,
            language_status: None,
            gap_state: None,
            related_paths: Vec::new(),
            static_limit_kinds: Vec::new(),
            has_text_static_limit: false,
            verify_cwd: None,
        },
        corpus_currentness: GapArtifactCorpusCurrentness::CurrentRustWorkspace,
        identities: vec![GapArtifactIdentity {
            canonical_gap_id: Some(canonical_gap_id.to_string()),
            seam_id: None,
            finding_id: None,
        }],
        verify_commands: Vec::new(),
        receipt_commands: Vec::new(),
        verify_command_specs: Vec::new(),
        receipt_command_specs: Vec::new(),
    })
}

#[test]
fn latest_attempt_outcome_never_borrows_another_gaps_attempt() -> Result<(), String> {
    let root = temp_root()?;
    let ledger = root.join("target/ripr/reports/swarm-attempt-ledger.json");
    fs::write(
        &ledger,
        serde_json::json!({
            "latest_attempts": [
                { "canonical_gap_id": "gap:rust:other", "outcome": "evidence_improved" },
                { "canonical_gap_id": "gap:rust:top", "outcome": "no_movement" }
            ]
        })
        .to_string(),
    )
    .map_err(|err| format!("write attempt ledger failed: {err}"))?;

    // The top gap's own attempt is found even when it is not first.
    let top = top_gap_named("gap:rust:top");
    assert_eq!(
        read_latest_attempt_outcome(&ledger, Some(&top)),
        serde_json::json!("no_movement")
    );
    // A gap with no attempt of its own has no outcome; the first entry
    // belongs to another gap.
    let unattempted = top_gap_named("gap:rust:never-attempted");
    assert_eq!(
        read_latest_attempt_outcome(&ledger, Some(&unattempted)),
        serde_json::json!("not_available")
    );
    fs::remove_dir_all(&root)
        .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
    Ok(())
}

#[test]
fn collect_context_packet_for_gap_id_reads_explicit_ledger() -> Result<(), String> {
    let root = temp_root()?;
    write_gap_ledger(&root)?;
    let args_value = serde_json::json!({
        "gap_id": "gap:pr:pricing:threshold-boundary",
        "source_currentness": "candidate_current",
        "gap_ledger": DEFAULT_GAP_DECISION_LEDGER_OUT,
    });
    let args = args_value
        .as_object()
        .ok_or_else(|| "expected object args".to_string())?;

    let packet = collect_gap_record_context_packet(
        &root,
        &crate::config::RiprConfig::default(),
        args,
        "gap:pr:pricing:threshold-boundary",
    )
    .ok_or_else(|| "expected gap packet".to_string())?;

    assert_eq!(packet["source"], "gap_decision_ledger");
    let gap_packet = &packet["packets"][0];
    assert_eq!(gap_packet["gap_id"], "gap:pr:pricing:threshold-boundary");
    assert_eq!(
        gap_packet["repair_route"]["route_kind"],
        "AddBoundaryAssertion"
    );
    assert_eq!(
        gap_packet["verification_commands"][0],
        "cargo xtask fixtures boundary_gap"
    );

    fs::remove_dir_all(&root)
        .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
    Ok(())
}

#[test]
fn collect_context_packet_for_gap_id_matches_canonical_gap_id() -> Result<(), String> {
    let root = temp_root()?;
    write_gap_ledger(&root)?;
    let args_value = serde_json::json!({
        "gap_id": "gap:rust:pricing:threshold-boundary",
        "source_currentness": "candidate_current",
        "gap_ledger": DEFAULT_GAP_DECISION_LEDGER_OUT,
    });
    let args = args_value
        .as_object()
        .ok_or_else(|| "expected object args".to_string())?;

    let packet = collect_gap_record_context_packet(
        &root,
        &crate::config::RiprConfig::default(),
        args,
        "gap:rust:pricing:threshold-boundary",
    )
    .ok_or_else(|| "expected gap packet".to_string())?;

    assert_eq!(
        packet["packets"][0]["gap_id"],
        "gap:pr:pricing:threshold-boundary"
    );
    fs::remove_dir_all(&root)
        .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
    Ok(())
}

#[test]
fn collect_context_packet_for_gap_id_uses_default_ledger_path() -> Result<(), String> {
    let root = temp_root()?;
    write_gap_ledger(&root)?;
    let args_value = serde_json::json!({
        "gap_id": "gap:pr:pricing:threshold-boundary",
        "source_currentness": "candidate_current",
    });
    let args = args_value
        .as_object()
        .ok_or_else(|| "expected object args".to_string())?;

    let packet = collect_gap_record_context_packet(
        &root,
        &crate::config::RiprConfig::default(),
        args,
        "gap:pr:pricing:threshold-boundary",
    )
    .ok_or_else(|| "expected gap packet".to_string())?;

    assert_eq!(packet["source"], "gap_decision_ledger");
    assert_eq!(
        packet["packets"][0]["repair_card"]["source_artifact"],
        display_path(&root.join(DEFAULT_GAP_DECISION_LEDGER_OUT))
    );
    fs::remove_dir_all(&root)
        .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
    Ok(())
}

/// Every reader of the saved gap reports uses one a command in this checkout
/// wrote and names the reason for one Git tracks (#17514).
#[test]
fn a_gap_report_that_git_tracks_supplies_no_packet() -> Result<(), String> {
    let config = crate::config::RiprConfig::default();
    let gap_id = "gap:pr:pricing:threshold-boundary";
    let actionable = Path::new(DEFAULT_ACTIONABLE_GAPS_OUT);
    let ledger = Path::new(DEFAULT_GAP_DECISION_LEDGER_OUT);
    for tracked in [false, true] {
        let root = temp_root()?;
        write_gap_ledger(&root)?;
        fs::write(root.join(actionable), "{}").map_err(|err| format!("write: {err}"))?;
        crate::testing::fixture_git::fixture_git_ok(&root, &["init"])?;
        if tracked {
            crate::testing::fixture_git::fixture_git_ok(&root, &["add", "--force", "."])?;
        }

        let args = serde_json::Map::new();
        for packet in [
            collect_gap_record_context_packet(&root, &config, &args, gap_id),
            collect_repair_packet_from_ledger(&root, &config, &root.join(ledger), None),
            collect_repair_packet_from_actionable_gaps(
                &root,
                &config,
                &root.join(actionable),
                None,
            ),
        ] {
            let refused = packet
                .as_ref()
                .and_then(|packet| packet["reason"].as_str())
                .is_some_and(|reason| {
                    reason.starts_with("tracked_by_git: ") && reason.contains("git rm --cached")
                });
            assert_eq!(refused, tracked, "{packet:?}");
        }
        let rejections = crate::lsp::gap_artifacts::validate_workspace_gap_artifact_report(
            &root,
            &[crate::domain::LanguageId::Rust],
            &config,
        )
        .rejections;
        let refused = rejections
            .iter()
            .filter(|rejection| rejection.as_str() == "tracked_by_git")
            .count();
        assert_eq!(refused, if tracked { 2 } else { 0 }, "{rejections:?}");
        fs::remove_dir_all(&root)
            .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
    }
    Ok(())
}

/// Synthetic unit ledger: unknown IDs select no record even when the
/// unrelated artifact is stale; selected records still require admission.
#[test]
fn collect_context_unknown_gap_does_not_project_an_unrelated_stale_ledger() -> Result<(), String> {
    let owned_root = super::super::tests::unique_lsp_test_root("context-unrelated-stale-ledger")?;
    let root = owned_root.path();
    fs::create_dir_all(root.join("target/ripr/reports"))
        .map_err(|err| format!("create reports directory failed: {err}"))?;
    write_gap_ledger(root)?;
    let args_value = serde_json::json!({ "gap_ledger": DEFAULT_GAP_DECISION_LEDGER_OUT });
    let args = args_value
        .as_object()
        .ok_or_else(|| "expected object args".to_string())?;
    let config = crate::config::RiprConfig::default();
    let selected_id = "gap:rust:pricing:threshold-boundary";
    let current = collect_gap_record_context_packet(root, &config, args, selected_id)
        .ok_or_else(|| "expected the current selected context".to_string())?;
    assert_eq!(current["source"], "gap_decision_ledger");
    assert_eq!(
        current["packets"][0]["gap_id"],
        "gap:pr:pricing:threshold-boundary"
    );
    assert_eq!(
        current["packets"][0]["verification_commands"][0],
        "cargo xtask fixtures boundary_gap"
    );
    assert!(collect_gap_record_context_packet(root, &config, args, "gap:rust:absent").is_none());
    let ledger_path = root.join(DEFAULT_GAP_DECISION_LEDGER_OUT);
    let ledger_bytes =
        fs::read(&ledger_path).map_err(|err| format!("read original ledger failed: {err}"))?;
    let ledger: serde_json::Value = serde_json::from_slice(&ledger_bytes)
        .map_err(|err| format!("parse original ledger failed: {err}"))?;
    fs::create_dir_all(root.join("tests"))
        .map_err(|err| format!("create test directory failed: {err}"))?;
    fs::write(
        root.join("tests/unclaimed_corpus.rs"),
        "#[test] fn unclaimed_corpus() { assert_eq!(2 + 2, 4); }\n",
    )
    .map_err(|err| format!("write unclaimed test failed: {err}"))?;
    let key = crate::analysis::workspace_cache_key_at_with_config(root, &config)?;
    assert_ne!(
        ledger["source_subject"]["corpus"]["files_content_hash"], key.files_content_hash,
        "the existing corpus owner must detect the unclaimed addition"
    );
    assert_eq!(
        fs::read(&ledger_path).map_err(|err| format!("read retained ledger failed: {err}"))?,
        ledger_bytes
    );
    let stale = collect_gap_record_context_packet(root, &config, args, selected_id)
        .ok_or_else(|| "expected a stale selected-record refusal".to_string())?;
    assert_eq!(stale["status"], "not_actionable_or_incomplete");
    assert!(
        stale["reason"]
            .as_str()
            .is_some_and(|s| s.starts_with("stale_corpus:"))
    );
    assert!(stale.get("packets").is_none() && stale.get("verify_command").is_none());
    assert!(
        collect_gap_record_context_packet(root, &config, args, "gap:rust:absent").is_none(),
        "an unknown gap selects no record from the unchanged stale ledger"
    );
    Ok(())
}

/// The fixture ledger with its verify and receipt commands replaced.
fn write_gap_ledger_with_commands(root: &Path, verify: &str, receipt: &str) -> Result<(), String> {
    let path = root.join(DEFAULT_GAP_DECISION_LEDGER_OUT);
    let mut ledger = serde_json::from_str::<serde_json::Value>(gap_ledger_json())
        .map_err(|err| format!("parse fixture ledger failed: {err}"))?;
    let record = ledger
        .pointer_mut("/records/0")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or("fixture ledger has no first record")?;
    record.insert(
        "verification_commands".to_string(),
        serde_json::json!([verify]),
    );
    record.insert("receipt_command".to_string(), serde_json::json!(receipt));
    let stamped = crate::output::gap_source_subject::with_source_subject_for_test(root, ledger);
    fs::write(path, stamped.to_string())
        .map_err(|err| format!("write gap ledger in {} failed: {err}", root.display()))
}

/// #4001: the context packet's copied commands name the selected workspace
/// root instead of the recorded `--root .`, and a command naming another
/// root withholds the packet with a typed refusal.
#[test]
fn collect_context_packet_binds_recorded_commands_to_the_workspace_root() -> Result<(), String> {
    let gap_id = "gap:pr:pricing:threshold-boundary";
    let args_value = serde_json::json!({ "gap_id": gap_id });
    let args = args_value
        .as_object()
        .ok_or_else(|| "expected object args".to_string())?;
    let config = crate::config::RiprConfig::default();

    let root = temp_root()?;
    write_gap_ledger_with_commands(
        &root,
        "ripr agent verify --root . --json",
        "ripr agent receipt --root . --json",
    )?;
    let packet = collect_gap_record_context_packet(&root, &config, args, gap_id)
        .ok_or_else(|| "expected gap packet".to_string())?;
    let bound = crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(
        &root.to_string_lossy(),
    ));
    let verify = format!("ripr agent verify --root {bound} --json");
    let receipt = format!("ripr agent receipt --root {bound} --json");
    let gap_packet = &packet["packets"][0];
    if gap_packet["verification_commands"][0] != verify.as_str()
        || gap_packet["verify_command"] != verify.as_str()
        || gap_packet["receipt_command"] != receipt.as_str()
    {
        return Err(format!(
            "commands must name the workspace root: {gap_packet}"
        ));
    }
    if packet.to_string().contains("--root . ") {
        return Err(format!("packet carries a portable root: {packet}"));
    }

    write_gap_ledger_with_commands(
        &root,
        "ripr agent verify --root ../elsewhere --json",
        "ripr agent receipt --root . --json",
    )?;
    let withheld = collect_gap_record_context_packet(&root, &config, args, gap_id)
        .ok_or_else(|| "expected a typed sentinel".to_string())?;
    // The record reader already refuses this spelling before the binder
    // sees it; either typed refusal is a withheld packet.
    if withheld["status"] != "not_actionable_or_incomplete"
        || withheld.get("packets").is_some()
        || withheld.to_string().contains("elsewhere")
    {
        return Err(format!(
            "a foreign root must withhold the packet: {withheld}"
        ));
    }
    fs::remove_dir_all(&root)
        .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
    Ok(())
}

/// #4001: the packet's typed routes show the same bound commands. One
/// display that names another root drops the typed routes, while the plain
/// commands, which do bind, stay.
#[test]
fn context_packet_binds_typed_routes_or_leaves_them_out() -> Result<(), String> {
    use crate::agent::command_specs::{agent_receipt_command_spec, agent_verify_command_spec};
    use crate::output::gap_decision_ledger::GapRecordCommandSpecs;

    let root = Path::new("/work space");
    let mut record = parse_gap_records_json_for_root(gap_ledger_json(), Some(root))?
        .into_iter()
        .next()
        .ok_or("fixture ledger has no record")?;
    let specs = GapRecordCommandSpecs {
        verify: vec![agent_verify_command_spec(
            ".",
            "before.json",
            "after.json",
            None,
        )],
        receipt: vec![agent_receipt_command_spec(
            ".",
            "verify.json",
            "seam-a",
            None,
        )],
        ..GapRecordCommandSpecs::default()
    };
    record.verification_commands = vec![specs.verify[0].display.clone()];
    record.receipt_command = Some(specs.receipt[0].display.clone());
    record.command_specs = Some(specs.clone());

    let bound = super::command_handler::record_with_bound_commands(root, &record)
        .ok_or("a portable record must bind")?;
    let typed = bound.command_specs.as_ref().ok_or("typed routes lost")?;
    assert_eq!(typed.verify[0].display, bound.verification_commands[0]);
    assert_eq!(
        Some(&typed.receipt[0].display),
        bound.receipt_command.as_ref()
    );
    assert!(!typed.verify[0].display.contains("--root . "));
    assert!(typed.verify[0].same_route(&specs.verify[0]));
    assert!(typed.receipt[0].same_route(&specs.receipt[0]));

    let mut foreign = record.clone();
    if let Some(specs) = foreign.command_specs.as_mut() {
        specs.receipt[0].display = "ripr agent receipt --root /elsewhere --json".to_string();
    }
    let partial = super::command_handler::record_with_bound_commands(root, &foreign)
        .ok_or("the plain commands still bind")?;
    assert_eq!(partial.command_specs, None);
    assert_eq!(partial.verification_commands, bound.verification_commands);
    Ok(())
}

fn temp_root() -> Result<PathBuf, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| format!("system clock before UNIX_EPOCH: {err}"))?
        .as_nanos();
    let sequence = TEMP_ROOT_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let process_id = std::process::id();
    let root = std::env::temp_dir().join(format!(
        "ripr-lsp-gap-record-context-{process_id}-{stamp}-{sequence}"
    ));
    fs::create_dir_all(root.join("target/ripr/reports"))
        .map_err(|err| format!("create temp root {} failed: {err}", root.display()))?;
    Ok(root)
}

/// Writes the fixture ledger stamped against `root` as the producer does
/// (#4544); the fixture's source files are absent, so the stamp is current.
fn write_gap_ledger(root: &Path) -> Result<(), String> {
    let path = root.join(DEFAULT_GAP_DECISION_LEDGER_OUT);
    let ledger = serde_json::from_str::<serde_json::Value>(gap_ledger_json())
        .map_err(|err| format!("parse fixture ledger failed: {err}"))?;
    let stamped = crate::output::gap_source_subject::with_source_subject_for_test(root, ledger);
    fs::write(path, stamped.to_string())
        .map_err(|err| format!("write gap ledger in {} failed: {err}", root.display()))
}

/// #4544: the command-time context and repair packet readers re-check
/// the ledger stamp; an edited anchor file or a missing stamp returns a
/// typed sentinel instead of a current-looking packet.
#[test]
fn gap_packets_disclose_stale_or_unverifiable_ledger_subject() -> Result<(), String> {
    let root = temp_root()?;
    let result = (|| {
        write_gap_ledger(&root)?;
        let args_value = serde_json::json!({
            "gap_id": "gap:pr:pricing:threshold-boundary",
            "gap_ledger": DEFAULT_GAP_DECISION_LEDGER_OUT,
        });
        let args = args_value
            .as_object()
            .ok_or_else(|| "expected object args".to_string())?;
        let ledger_path = root.join(DEFAULT_GAP_DECISION_LEDGER_OUT);
        let gap_id = "gap:pr:pricing:threshold-boundary";

        let current = collect_gap_record_context_packet(
            &root,
            &crate::config::RiprConfig::default(),
            args,
            gap_id,
        )
        .ok_or_else(|| "expected a current packet".to_string())?;
        if current["status"] == "not_actionable_or_incomplete" {
            return Err(format!(
                "a current ledger must render its packet: {current}"
            ));
        }

        // The anchor file appears after the ledger stamped it as absent.
        fs::create_dir_all(root.join("src")).map_err(|err| err.to_string())?;
        fs::write(root.join("src/pricing.rs"), "pub fn price() {}\n")
            .map_err(|err| err.to_string())?;
        for packet in [
            collect_gap_record_context_packet(
                &root,
                &crate::config::RiprConfig::default(),
                args,
                gap_id,
            ),
            collect_repair_packet_from_ledger(
                &root,
                &crate::config::RiprConfig::default(),
                &ledger_path,
                Some(gap_id),
            ),
        ] {
            let packet = packet.ok_or_else(|| "expected a stale sentinel".to_string())?;
            let reason = packet["reason"].as_str().unwrap_or_default();
            if packet["status"] != "not_actionable_or_incomplete"
                || !reason.starts_with("stale_subject: src/pricing.rs changed")
                || !reason.contains("ripr reports gap-ledger")
            {
                return Err(format!("unexpected stale packet: {packet}"));
            }
        }

        // A ledger without a stamp cannot be matched to the workspace.
        fs::write(&ledger_path, gap_ledger_json()).map_err(|err| err.to_string())?;
        let packet = collect_gap_record_context_packet(
            &root,
            &crate::config::RiprConfig::default(),
            args,
            gap_id,
        )
        .ok_or_else(|| "expected an unverifiable sentinel".to_string())?;
        if !packet["reason"]
            .as_str()
            .unwrap_or_default()
            .starts_with("unverifiable_subject: source_subject_missing")
        {
            return Err(format!("unexpected unstamped packet: {packet}"));
        }
        Ok(())
    })();
    fs::remove_dir_all(&root)
        .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
    result
}

fn gap_ledger_json() -> &'static str {
    r#"{
  "schema_version": "0.1",
  "tool": "ripr",
  "kind": "gap_decision_ledger",
  "root": ".",
  "records": [
    {
      "gap_id": "gap:pr:pricing:threshold-boundary",
      "source_currentness": "candidate_current",
      "canonical_gap_id": "gap:rust:pricing:threshold-boundary",
      "kind": "MissingBoundaryAssertion",
      "language": "rust",
      "language_status": "stable",
      "scope": "pr_local",
      "evidence_class": "static_exposure",
      "gap_state": "actionable",
      "policy_state": "new",
      "repairability": "repairable",
      "repair_route": {
        "route_kind": "AddBoundaryAssertion",
        "target_file": "tests/pricing.rs",
        "target_line": 33,
        "related_test": "tests/pricing.rs::discount_threshold",
        "assertion_shape": "assert_eq!(price(threshold), expected)",
        "changed_behavior": "amount >= threshold",
        "stop_conditions": ["Stop if the target owner moved."]
      },
      "anchor": {
        "file": "src/pricing.rs",
        "line": 42,
        "owner": "pricing::discounted_total",
        "dedupe_fingerprint": "gap:rust:pricing:threshold-boundary"
      },
      "evidence_ids": ["evidence:pricing"],
      "projection_eligibility": {
        "agent_packet": { "eligible": true, "reason": "bounded_repair_route" }
      },
      "verification_commands": ["cargo xtask fixtures boundary_gap"],
      "receipt_command": "ripr outcome --before target/ripr/workflow/before.json --after target/ripr/workflow/after.json --out target/ripr/receipts/gap-pr-pricing.targeted-test-outcome.json",
      "authority_boundary": "advisory"
    }
  ]
}"#
}

// -- coverage-gap tests --
//
// These pin the previously-uncovered None branches of
// `collect_gap_record_context_packet`, `context_arguments`,
// `gap_record_matches`, and the missing match arms of
// `evidence_stage_status`. Region coverage on this file was 85.35%
// before; the branches below are pure-function paths with no
// production-code change.

#[test]
fn collect_gap_record_context_packet_with_blank_gap_id_returns_none() -> Result<(), String> {
    let root = temp_root()?;
    write_gap_ledger(&root)?;
    let args_value = serde_json::json!({
        "gap_id": "   ",
        "gap_ledger": DEFAULT_GAP_DECISION_LEDGER_OUT,
    });
    let args = args_value
        .as_object()
        .ok_or_else(|| "expected object args".to_string())?;

    assert!(
        collect_gap_record_context_packet(
            &root,
            &crate::config::RiprConfig::default(),
            args,
            "   "
        )
        .is_none()
    );

    fs::remove_dir_all(&root)
        .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
    Ok(())
}

#[test]
fn collect_gap_record_context_packet_with_missing_ledger_file_returns_none() -> Result<(), String> {
    let root = temp_root()?;
    let args_value = serde_json::json!({
        "gap_id": "gap:pr:pricing:threshold-boundary",
        "source_currentness": "candidate_current",
        "gap_ledger": DEFAULT_GAP_DECISION_LEDGER_OUT,
    });
    let args = args_value
        .as_object()
        .ok_or_else(|| "expected object args".to_string())?;

    assert!(
        collect_gap_record_context_packet(
            &root,
            &crate::config::RiprConfig::default(),
            args,
            "gap:pr:pricing:threshold-boundary"
        )
        .is_none()
    );

    fs::remove_dir_all(&root)
        .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
    Ok(())
}

#[test]
fn collect_gap_record_context_packet_with_malformed_ledger_returns_sentinel() -> Result<(), String>
{
    let root = temp_root()?;
    let path = root.join(DEFAULT_GAP_DECISION_LEDGER_OUT);
    fs::write(path, "{ not valid json")
        .map_err(|err| format!("write malformed ledger in {} failed: {err}", root.display()))?;
    let args_value = serde_json::json!({
        "gap_id": "gap:pr:pricing:threshold-boundary",
        "source_currentness": "candidate_current",
        "gap_ledger": DEFAULT_GAP_DECISION_LEDGER_OUT,
    });
    let args = args_value
        .as_object()
        .ok_or_else(|| "expected object args".to_string())?;

    let packet = collect_gap_record_context_packet(
        &root,
        &crate::config::RiprConfig::default(),
        args,
        "gap:pr:pricing:threshold-boundary",
    )
    .ok_or_else(|| "expected malformed-artifact sentinel, not null".to_string())?;
    assert_eq!(packet["kind"], "repair_packet");
    assert_eq!(packet["status"], "not_actionable_or_incomplete");
    assert_eq!(packet["reason"], MALFORMED_GAP_LEDGER_REASON);

    fs::remove_dir_all(&root)
        .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
    Ok(())
}

#[test]
fn collect_gap_record_context_packet_rejects_out_of_root_ledger() -> Result<(), String> {
    let root = temp_root()?;
    // A client-supplied absolute path outside the workspace root must not
    // be read, even when the file exists and is a valid ledger.
    let outside = std::env::temp_dir().join(format!(
        "ripr-lsp-gap-record-outside-{}-{}",
        std::process::id(),
        TEMP_ROOT_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&outside)
        .map_err(|err| format!("create outside dir {} failed: {err}", outside.display()))?;
    let outside_ledger = outside.join("gap-decision-ledger.json");
    fs::write(&outside_ledger, gap_ledger_json()).map_err(|err| {
        format!(
            "write outside ledger {} failed: {err}",
            outside_ledger.display()
        )
    })?;
    let args_value = serde_json::json!({
        "gap_id": "gap:pr:pricing:threshold-boundary",
        "source_currentness": "candidate_current",
        "gap_ledger": outside_ledger,
    });
    let args = args_value
        .as_object()
        .ok_or_else(|| "expected object args".to_string())?;

    assert!(
        collect_gap_record_context_packet(
            &root,
            &crate::config::RiprConfig::default(),
            args,
            "gap:pr:pricing:threshold-boundary"
        )
        .is_none()
    );

    fs::remove_dir_all(&outside)
        .map_err(|err| format!("remove outside dir {} failed: {err}", outside.display()))?;
    fs::remove_dir_all(&root)
        .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
    Ok(())
}

#[test]
fn collect_gap_record_context_packet_accepts_in_root_absolute_ledger() -> Result<(), String> {
    let root = temp_root()?;
    write_gap_ledger(&root)?;
    // An absolute path that stays at-or-below the root remains readable.
    let absolute_ledger = root.join(DEFAULT_GAP_DECISION_LEDGER_OUT);
    let args_value = serde_json::json!({
        "gap_id": "gap:pr:pricing:threshold-boundary",
        "source_currentness": "candidate_current",
        "gap_ledger": absolute_ledger,
    });
    let args = args_value
        .as_object()
        .ok_or_else(|| "expected object args".to_string())?;

    let packet = collect_gap_record_context_packet(
        &root,
        &crate::config::RiprConfig::default(),
        args,
        "gap:pr:pricing:threshold-boundary",
    )
    .ok_or_else(|| "expected gap packet".to_string())?;
    assert_eq!(packet["source"], "gap_decision_ledger");

    fs::remove_dir_all(&root)
        .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
    Ok(())
}

#[test]
fn collect_gap_record_context_packet_rejects_symlink_escape_ledger() -> Result<(), String> {
    let root = temp_root()?;
    let outside = std::env::temp_dir().join(format!(
        "ripr-lsp-gap-record-symlink-outside-{}-{}",
        std::process::id(),
        TEMP_ROOT_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&outside)
        .map_err(|err| format!("create outside dir {} failed: {err}", outside.display()))?;
    let outside_ledger = outside.join("gap-decision-ledger.json");
    fs::write(&outside_ledger, gap_ledger_json()).map_err(|err| {
        format!(
            "write outside ledger {} failed: {err}",
            outside_ledger.display()
        )
    })?;
    let link = root.join("linked-ledger");
    #[cfg(unix)]
    let link_result = std::os::unix::fs::symlink(&outside_ledger, &link);
    #[cfg(windows)]
    let link_result = std::os::windows::fs::symlink_file(&outside_ledger, &link);
    if let Err(err) = link_result {
        eprintln!("skipping symlink escape test: {err}");
        let _ = fs::remove_dir_all(&outside);
        let _ = fs::remove_dir_all(&root);
        return Ok(());
    }
    let args_value = serde_json::json!({
        "gap_id": "gap:pr:pricing:threshold-boundary",
        "source_currentness": "candidate_current",
        "gap_ledger": "linked-ledger",
    });
    let args = args_value
        .as_object()
        .ok_or_else(|| "expected object args".to_string())?;

    assert!(
        collect_gap_record_context_packet(
            &root,
            &crate::config::RiprConfig::default(),
            args,
            "gap:pr:pricing:threshold-boundary"
        )
        .is_none(),
        "symlink escape out of the workspace root must be rejected"
    );

    fs::remove_dir_all(&outside)
        .map_err(|err| format!("remove outside dir {} failed: {err}", outside.display()))?;
    fs::remove_dir_all(&root)
        .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
    Ok(())
}

#[test]
fn collect_gap_record_context_packet_with_unknown_gap_id_returns_none() -> Result<(), String> {
    let root = temp_root()?;
    write_gap_ledger(&root)?;
    let args_value = serde_json::json!({
        "gap_id": "gap:pr:unknown:missing",
        "source_currentness": "candidate_current",
        "gap_ledger": DEFAULT_GAP_DECISION_LEDGER_OUT,
    });
    let args = args_value
        .as_object()
        .ok_or_else(|| "expected object args".to_string())?;

    assert!(
        collect_gap_record_context_packet(
            &root,
            &crate::config::RiprConfig::default(),
            args,
            "gap:pr:unknown:missing"
        )
        .is_none()
    );

    fs::remove_dir_all(&root)
        .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
    Ok(())
}

#[test]
fn collect_gap_record_context_packet_with_blank_ledger_arg_falls_back_to_default()
-> Result<(), String> {
    let root = temp_root()?;
    write_gap_ledger(&root)?;
    let args_value = serde_json::json!({
        "gap_id": "gap:pr:pricing:threshold-boundary",
        "source_currentness": "candidate_current",
        "gap_ledger": "   ",
    });
    let args = args_value
        .as_object()
        .ok_or_else(|| "expected object args".to_string())?;

    let packet = collect_gap_record_context_packet(
        &root,
        &crate::config::RiprConfig::default(),
        args,
        "gap:pr:pricing:threshold-boundary",
    )
    .ok_or_else(|| "expected gap packet".to_string())?;
    assert_eq!(
        packet["packets"][0]["repair_card"]["source_artifact"],
        display_path(&root.join(DEFAULT_GAP_DECISION_LEDGER_OUT))
    );

    fs::remove_dir_all(&root)
        .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
    Ok(())
}

/// Parse miss for unreadably shaped arguments: `None` here is a bad
/// request, not "no evidence". Dispatch converts it to InvalidParams
/// (#4358) instead of JSON-RPC `result: null`.
fn assert_context_arguments_parse_miss_is_typed_invalid_params(
    arguments: &[LSPAny],
    command: &str,
    keys: &[&'static str],
    shapes: &str,
) -> Result<(), String> {
    if context_arguments(arguments).is_some() {
        return Err(
            "unreadably shaped args are a parse miss at `context_arguments`, not a packet"
                .to_string(),
        );
    }
    let error = match context_command_target(command, arguments, keys, shapes) {
        Ok(target) => {
            return Err(format!(
                "dispatch must convert a parse miss into InvalidParams, got target {target:?}"
            ));
        }
        Err(error) => error,
    };
    if error.code != tower_lsp_server::jsonrpc::ErrorCode::InvalidParams {
        return Err(format!(
            "expected InvalidParams, got code {:?}: {}",
            error.code, error.message
        ));
    }
    if !(error.message.contains(command) && error.message.contains("expects one object")) {
        return Err(format!(
            "error must name the command and accepted object shape: {}",
            error.message
        ));
    }
    Ok(())
}

#[test]
fn context_arguments_returns_none_for_empty_argument_list() -> Result<(), String> {
    assert_context_arguments_parse_miss_is_typed_invalid_params(
        &[],
        COLLECT_CONTEXT_COMMAND,
        &["gap_id", "seam_id", "finding_id"],
        COLLECT_CONTEXT_ARGUMENT_SHAPES,
    )?;
    assert_context_arguments_parse_miss_is_typed_invalid_params(
        &[],
        COLLECT_EVIDENCE_CONTEXT_COMMAND,
        &["seam_id"],
        COLLECT_EVIDENCE_CONTEXT_ARGUMENT_SHAPES,
    )
}

#[test]
fn context_arguments_returns_none_when_first_argument_is_not_an_object() -> Result<(), String> {
    let arg = serde_json::Value::String("not-an-object".to_string());
    let arguments = std::slice::from_ref(&arg);
    assert_context_arguments_parse_miss_is_typed_invalid_params(
        arguments,
        COLLECT_CONTEXT_COMMAND,
        &["gap_id", "seam_id", "finding_id"],
        COLLECT_CONTEXT_ARGUMENT_SHAPES,
    )?;
    assert_context_arguments_parse_miss_is_typed_invalid_params(
        arguments,
        COLLECT_EVIDENCE_CONTEXT_COMMAND,
        &["seam_id"],
        COLLECT_EVIDENCE_CONTEXT_ARGUMENT_SHAPES,
    )?;
    let null_arg = serde_json::Value::Null;
    assert_context_arguments_parse_miss_is_typed_invalid_params(
        std::slice::from_ref(&null_arg),
        COLLECT_CONTEXT_COMMAND,
        &["gap_id", "seam_id", "finding_id"],
        COLLECT_CONTEXT_ARGUMENT_SHAPES,
    )
}

#[test]
fn gap_record_matches_compares_pr_local_and_canonical_ids() -> Result<(), String> {
    let records = crate::output::gap_decision_ledger::parse_gap_records_json(gap_ledger_json())
        .map_err(|err| format!("parse fixture ledger failed: {err}"))?;
    let record = records
        .first()
        .ok_or_else(|| "expected fixture to contain one record".to_string())?;

    assert!(gap_record_matches(
        record,
        "gap:pr:pricing:threshold-boundary"
    ));
    assert!(gap_record_matches(
        record,
        "gap:rust:pricing:threshold-boundary"
    ));
    assert!(!gap_record_matches(record, "gap:pr:other:missing"));
    Ok(())
}

#[test]
fn absolute_join_keeps_absolute_paths_and_joins_relative_paths() -> Result<(), String> {
    // Use the host platform's temp_dir to produce an absolute path
    // without embedding a platform-specific literal — the policy gate
    // rejects literal Windows-drive paths committed to repository docs.
    let root = std::env::temp_dir();
    let already_absolute = root.join("already-absolute.json");
    if !already_absolute.is_absolute() {
        return Err(format!(
            "expected temp_dir-derived path to be absolute, got {}",
            already_absolute.display()
        ));
    }

    assert_eq!(absolute_join(&root, &already_absolute), already_absolute);
    assert_eq!(
        absolute_join(&root, Path::new("nested/file.json")),
        root.join("nested/file.json")
    );
    Ok(())
}

#[test]
fn evidence_stage_status_maps_every_stage_state_variant() {
    use crate::domain::Confidence;

    let cases = [
        (StageState::Yes, "present"),
        (StageState::Weak, "weak"),
        (StageState::No, "missing"),
        (StageState::Unknown, "unknown"),
        (StageState::Opaque, "opaque"),
        (StageState::NotApplicable, "not_applicable"),
    ];
    for (state, expected) in cases {
        let label = format!("{state:?}");
        let evidence = StageEvidence::new(state, Confidence::Medium, "");
        assert_eq!(
            evidence_stage_status(&evidence),
            expected,
            "unexpected status for stage state {label}"
        );
    }
}

#[test]
fn display_path_normalizes_backslashes_to_forward_slashes() {
    // Display-only: `\` is rewritten on Windows hosts; a Unix `\` is a
    // filename byte and stays visible.
    let path = std::path::PathBuf::from(r"a\b\c.rs");
    let expected = if cfg!(windows) {
        "a/b/c.rs"
    } else {
        r"a\b\c.rs"
    };
    assert_eq!(display_path(&path), expected);
}

#[test]
fn refresh_failed_log_message_formats_actionable_duration_and_message() {
    let formatted =
        refresh_failed_log_message("analysis crashed", std::time::Duration::from_millis(420));
    assert!(
        formatted.starts_with("ripr analysis refresh failed after "),
        "missing prefix in {formatted}"
    );
    assert!(
        formatted.ends_with(": analysis crashed"),
        "missing message suffix in {formatted}"
    );
}

/// #20523: a packet whose receipt command records `not_run` says how to record
/// the real outcome; a command that already carries one needs no such step.
#[test]
fn repair_packets_say_how_to_set_the_receipt_status() {
    for (command, expected) in [
        ("ripr receipt write --gap g --status not_run", true),
        ("ripr receipt write --gap g --status passed", false),
        ("ripr outcome --before a.json --after b.json", false),
    ] {
        let mut packet = serde_json::json!({ "receipt_command": command });
        super::insert_receipt_status_step(&mut packet);
        assert_eq!(
            packet["receipt_status_step"]
                .as_str()
                .is_some_and(|step| step.contains("--status")),
            expected,
            "{command}: {packet}"
        );
    }
}
