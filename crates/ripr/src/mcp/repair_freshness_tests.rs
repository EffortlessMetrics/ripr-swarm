#![cfg(not(ripr_lib_test_skip = "mcp"))]
//! #5399: genuine durable attempts, not hand-authored currentness flags.

use super::*;
use crate::app::repair_attempt::{
    BeforeArtifactSource, BeginRepairAttemptOptions, RepairAttemptId, begin_repair_attempt_with,
    edit_cage_policy_from_packet, find_manifest_artifact_by_role, finish_repair_attempt,
    load_repair_attempt_manifest, receipt_binding_from, retain_terminal_evidence,
    write_edit_cage_baseline,
};
use std::path::PathBuf;

#[cfg(unix)]
#[path = "repair_root_tests.rs"]
mod root_tests;

#[cfg(unix)]
#[path = "repair_manifest_root_tests.rs"]
mod manifest_root_tests;

/// Own only an exclusively created test directory, including setup failures
/// and assertion unwinds. Durable proof receipts live outside this fixture.
struct FixtureRoot(PathBuf);

impl std::ops::Deref for FixtureRoot {
    type Target = Path;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for FixtureRoot {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            eprintln!("remove freshness fixture {}: {error}", self.0.display());
        }
    }
}

fn git(root: &Path, args: &[&str]) -> Result<(), String> {
    crate::testing::fixture_git::fixture_git_ok(root, args)
}

fn write(path: &Path, contents: &str) -> Result<(), String> {
    std::fs::write(path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

fn snapshot(root: &Path, grip: &str) -> Result<String, String> {
    // Evidence-grade envelope: terminal readers bind the verify document to
    // the retained before snapshot's recomputed content commitment.
    crate::testing::verify_fixture::mint_repo_exposure_snapshot(
        root,
        json!([crate::testing::verify_fixture::snapshot_seam(
            "seam:freshness",
            "predicate_boundary",
            "src/subject.rs",
            1,
            grip,
        )]),
    )
}

fn prepared(label: &str) -> Result<(FixtureRoot, RepairAttemptId), String> {
    prepare_at(fixture_root(label)?)
}

fn fixture_root(label: &str) -> Result<FixtureRoot, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("fixture clock: {error}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-mcp-freshness-{label}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir(&root).map_err(|error| format!("create {}: {error}", root.display()))?;
    Ok(FixtureRoot(root))
}

fn prepare_at(root: FixtureRoot) -> Result<(FixtureRoot, RepairAttemptId), String> {
    prepare_with_baseline(root, BaselineFixture::Unambiguous)
}

#[derive(Clone, Copy)]
enum BaselineFixture {
    Unambiguous,
    Ambiguous,
    Missing,
}

fn prepare_with_baseline(
    root: FixtureRoot,
    capture: BaselineFixture,
) -> Result<(FixtureRoot, RepairAttemptId), String> {
    std::fs::create_dir(root.join("tests")).map_err(|error| error.to_string())?;
    git(&root, &["init"])?;
    git(
        &root,
        &["config", "user.email", "ripr-test@example.invalid"],
    )?;
    git(&root, &["config", "user.name", "RIPR Test"])?;
    write(&root.join(".gitignore"), "/target/\n")?;
    write(&root.join("README.md"), "retained repair fixture\n")?;
    write(&root.join("tests/target.rs"), "#[test]\nfn focused() {}\n")?;
    git(&root, &["add", "."])?;
    git(&root, &["commit", "--no-gpg-sign", "-m", "prepared"])?;
    let workflow = root.join("target/ripr/workflow");
    std::fs::create_dir_all(&workflow).map_err(|error| error.to_string())?;
    let before = workflow.join("before.json");
    let packet = workflow.join("packet.json");
    let baseline = workflow.join("baseline.json");
    write(&before, &snapshot(&root, "weakly_gripped")?)?;
    let verify_spec = crate::agent::command_specs::agent_verify_command_spec(
        ".",
        "target/ripr/workflow/before.json",
        "target/ripr/workflow/after.json",
        None,
    );
    let receipt_spec = crate::agent::command_specs::agent_receipt_command_spec(
        ".",
        "target/ripr/workflow/agent-verify.json",
        "seam:freshness",
        None,
    );
    verify_spec.validate().map_err(|error| error.to_string())?;
    receipt_spec.validate().map_err(|error| error.to_string())?;
    let packet_text = json!({
        "seam_id": "seam:freshness",
        "allowed_edit_surface": ["tests/target.rs"],
        "forbidden_files": [],
        "command_specs": { "verify": verify_spec, "receipt": receipt_spec },
    })
    .to_string();
    write(&packet, &packet_text)?;
    let policy = edit_cage_policy_from_packet(&packet_text, "seam:freshness")?;
    if matches!(capture, BaselineFixture::Ambiguous) {
        crate::testing::fixture_git::stage_case_collision_index_entries(&root)?;
    }
    write_edit_cage_baseline(&root, &baseline, &policy)?;
    let mut sources = vec![
        BeforeArtifactSource {
            role: "before_snapshot",
            path: &before,
        },
        BeforeArtifactSource {
            role: "agent_packet",
            path: &packet,
        },
    ];
    // A legacy manifest can omit the role. The compatibility baseline still
    // exists, so this control also detects accidental workflow fallback.
    if !matches!(capture, BaselineFixture::Missing) {
        sources.push(BeforeArtifactSource {
            role: "edit_cage_baseline",
            path: &baseline,
        });
    }
    let result = begin_repair_attempt_with(BeginRepairAttemptOptions {
        root: &root,
        root_argument: &root,
        seam_id: "seam:freshness",
        sources: &sources,
        expected_repository_head: None,
        next_command_suffix: None,
        store: None,
    })?;
    if result.manifest.state != RepairAttemptState::AwaitingEdit {
        return Err("fixture did not publish one awaiting attempt".to_string());
    }
    Ok((root, result.manifest.repair_attempt_id))
}

fn parity(root: &Path, id: &RepairAttemptId, expected: &str) -> Result<(Value, Value), String> {
    let session = WorkspaceSession::default();
    let attempt = session
        .repair_attempt_document(id.as_str(), Some(root), None)
        .map_err(|failure| failure.detail)?;
    let receipt_id = super::receipt_id_for_test_wire(id.as_str())?;
    let receipt = session
        .receipt_status_document(&receipt_id, Some(root), None)
        .map_err(|failure| failure.detail)?;
    let cli = crate::app::agent_status::build_agent_attempt_status(root, root, None, id)?;
    // Decision assertions come before additive metadata. The old implementation
    // must fail for offering continuation, not merely for a missing new field.
    if matches!(expected, "historical" | "unknown") {
        assert!(
            attempt["next_command"].is_null(),
            "old continuation escaped: {attempt}"
        );
        assert_eq!(attempt["command_routes"], json!([]));
        assert_eq!(
            receipt["status"],
            if expected == "historical" {
                "stale"
            } else {
                "limited"
            }
        );
    }
    for document in [&attempt, &receipt] {
        assert_eq!(document["currentness"]["state"], expected);
        assert_eq!(document["currentness"]["state"], cli.attempt.currentness);
        assert_eq!(
            document["currentness"]["head_current"],
            json!(cli.attempt.head_current)
        );
        assert_eq!(
            document["currentness"]["evidence_head"],
            json!(cli.attempt.evidence_head)
        );
    }
    assert_eq!(attempt["attempt_id"], id.as_str());
    assert_eq!(receipt["attempt"]["attempt_id"], id.as_str());
    Ok((attempt, receipt))
}

fn receipt_document(root: &Path, id: &RepairAttemptId) -> Result<Value, String> {
    let receipt_id = super::receipt_id_for_test_wire(id.as_str())?;
    WorkspaceSession::default()
        .receipt_status_document(&receipt_id, Some(root), None)
        .map_err(|failure| failure.detail)
}

fn with_unavailable_git<T>(
    root: &Path,
    observe: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    std::fs::rename(root.join(".git"), root.join(".git-unavailable"))
        .map_err(|error| error.to_string())?;
    // Cargo directs TMPDIR under target/, inside the checkout. Without a
    // local discovery barrier, Git could report the enclosing repository's
    // valid HEAD instead of the unreadable fixture HEAD this case requires.
    write(
        &root.join(".git"),
        "gitdir: .git-missing-for-freshness-test\n",
    )?;
    let observed = match crate::agent::artifact::current_git_head(root) {
        Ok(head) => Err(format!(
            "unavailable-HEAD fixture still discovered Git HEAD {head}"
        )),
        Err(_) => observe(),
    };
    // Preserve the discovery-barrier bytes in the fixture until closeout.
    std::fs::rename(root.join(".git"), root.join(".git-unavailable-marker"))
        .map_err(|error| error.to_string())?;
    std::fs::rename(root.join(".git-unavailable"), root.join(".git"))
        .map_err(|error| error.to_string())?;
    observed
}

#[test]
fn durable_currentness_keeps_ordinary_descendant_continuation() -> Result<(), String> {
    let (root, id) = prepared("descendant")?;
    let (before, _) = parity(&root, &id, "current")?;
    assert!(before["next_command"].is_string());
    assert_eq!(before["command_routes"].as_array().map(Vec::len), Some(2));
    write(
        &root.join("tests/target.rs"),
        "#[test]\nfn focused() {}\n\n#[test]\nfn added() { assert_eq!(1, 1); }\n",
    )?;
    git(&root, &["add", "tests/target.rs"])?;
    git(&root, &["commit", "--no-gpg-sign", "-m", "focused edit"])?;
    let (after, receipt) = parity(&root, &id, "current")?;
    assert_eq!(after["next_command"], before["next_command"]);
    assert_eq!(after["command_routes"], before["command_routes"]);
    assert_eq!(receipt["status"], "awaiting_edit");
    Ok(())
}

#[test]
fn durable_currentness_refuses_diverged_continuation_without_rewriting_attempt()
-> Result<(), String> {
    let (root, id) = prepared("diverged")?;
    let manifest_path = root.join(format!(
        "target/ripr/repair-attempts/{}/attempt.json",
        id.as_str()
    ));
    let bytes = std::fs::read(&manifest_path).map_err(|error| error.to_string())?;
    git(&root, &["checkout", "--orphan", "other-history"])?;
    git(&root, &["commit", "--no-gpg-sign", "-m", "unrelated root"])?;
    let (attempt, receipt) = parity(&root, &id, "historical")?;
    assert!(attempt["next_command"].is_null());
    assert_eq!(attempt["command_routes"], json!([]));
    assert_eq!(receipt["status"], "stale");
    assert_eq!(receipt["attempt"]["state"], "awaiting_edit");
    assert_eq!(
        std::fs::read(&manifest_path).map_err(|error| error.to_string())?,
        bytes
    );
    assert_eq!(parity(&root, &id, "historical")?, (attempt, receipt));
    Ok(())
}

#[test]
fn durable_currentness_does_not_reuse_recorded_after_admission() -> Result<(), String> {
    let (root, id) = prepared("terminal")?;
    finish_and_issue(&root, &id)?;
    let before = receipt_document(&root, &id)?;
    assert_eq!(before["status"], "improved");
    assert_eq!(before["receipt"]["status"], "issued");
    git(&root, &["add", "tests/target.rs"])?;
    git(&root, &["commit", "--no-gpg-sign", "-m", "later head"])?;
    let (_, receipt) = parity(&root, &id, "historical")?;
    assert_eq!(receipt["currentness"]["after_current"], true);
    assert_eq!(receipt["status"], "stale");
    assert_eq!(receipt["receipt"], before["receipt"]);
    Ok(())
}

fn finish_and_issue(root: &Path, id: &RepairAttemptId) -> Result<(), String> {
    let packet = finish_without_receipt(root, id)?;
    issue_terminal_receipt(root, id, &packet)
}

fn finish_without_receipt(root: &Path, id: &RepairAttemptId) -> Result<PathBuf, String> {
    write(
        &root.join("tests/target.rs"),
        "#[test]\nfn focused() {}\n\n#[test]\nfn added() { assert_eq!(1, 1); }\n",
    )?;
    let manifest = load_repair_attempt_manifest(root, id)?;
    let packet = find_manifest_artifact_by_role(&manifest, "agent_packet")
        .ok_or_else(|| "fixture lost retained packet".to_string())?;
    let packet_path = root.join(&packet.path);
    let after = finish_repair_attempt(
        root,
        id,
        &packet_path,
        crate::edit_cage::HeadMovement::AdmitDescendantCommits,
    )?;
    assert!(after.current);
    assert_eq!(
        load_repair_attempt_manifest(root, id)?.state,
        RepairAttemptState::ReadyToFinish
    );
    Ok(packet_path)
}

fn issue_terminal_receipt(root: &Path, id: &RepairAttemptId, packet: &Path) -> Result<(), String> {
    issue_terminal_receipt_with_grip(root, id, packet, "strongly_gripped", "improved")
}

fn issue_terminal_receipt_with_grip(
    root: &Path,
    id: &RepairAttemptId,
    packet: &Path,
    after_grip: &str,
    expected_movement: &str,
) -> Result<(), String> {
    use crate::output::agent_receipt::{
        AgentReceiptAnalysisOutcome, AgentReceiptArtifactProvenance, AgentReceiptProvenance,
        render_agent_receipt_value_json,
    };
    let after_path = "target/ripr/workflow/after.json";
    let verify_path = "target/ripr/workflow/agent-verify.json";
    let receipt_path = "target/ripr/workflow/agent-receipt.json";
    // The verify document names the retained before snapshot, not the
    // workflow copy: terminal readers resolve that path to the attempt's
    // digest-bound bytes and recompute the content commitment from them.
    let manifest = load_repair_attempt_manifest(root, id)?;
    let retained_before = root.join(
        &find_manifest_artifact_by_role(&manifest, "before_snapshot")
            .ok_or_else(|| "fixture lost retained before".to_string())?
            .path,
    );
    let before = std::fs::read_to_string(&retained_before).map_err(|error| error.to_string())?;
    let after = snapshot(root, after_grip)?;
    write(&root.join(after_path), &after)?;
    let report = crate::output::outcome::targeted_test_outcome_report_from_json(
        &before,
        &after,
        retained_before.display().to_string(),
        after_path.to_string(),
        None,
    )?;
    let before_identity =
        crate::agent::artifact::validate_repo_exposure_artifact(root, &before, "fixture before")?;
    let after_identity =
        crate::agent::artifact::validate_repo_exposure_artifact(root, &after, "fixture after")?;
    let before_produced_from_dirty = before_identity.historical_produced_from_dirty();
    let after_produced_from_dirty = after_identity.historical_produced_from_dirty();
    let binding = crate::output::outcome::AgentVerifyArtifactBinding {
        before_content_sha256: before_identity.content_sha256,
        after_content_sha256: after_identity.content_sha256,
        before_produced_from_dirty,
        after_produced_from_dirty,
    };
    // Production digest shape (`sha256:`-prefixed): the receipt's recorded
    // verify digest must match the retained verify bytes exactly.
    let digest = |bytes: &[u8]| format!("sha256:{:x}", Sha256::digest(bytes));
    let verify = crate::output::outcome::render_agent_verify_json_with_currentness(
        &report,
        Some("current"),
        &binding,
    )?;
    let verify_value: Value = serde_json::from_str(&verify).map_err(|error| error.to_string())?;
    let movement_rows = if expected_movement == "unchanged" {
        &verify_value["unchanged_seams"]
    } else {
        &verify_value["changed_seams"]
    };
    assert_eq!(movement_rows.as_array().map(Vec::len), Some(1));
    assert_eq!(movement_rows[0]["seam_id"], "seam:freshness");
    assert_eq!(movement_rows[0]["change"], expected_movement);
    write(&root.join(verify_path), &verify)?;
    let artifact = |path: &str, bytes: &[u8]| AgentReceiptArtifactProvenance {
        path: path.to_string(),
        sha256: digest(bytes),
    };
    let outcome = crate::analysis_outcome::AnalysisOutcome::new(
        crate::analysis_outcome::AnalysisOutcomeKind::CompleteWithFindings,
        Default::default(),
        crate::analysis_outcome::AnalysisOutcomeCounts {
            finding_count: 1,
            ..Default::default()
        },
        Vec::new(),
    )?;
    let rendered = render_agent_receipt_value_json(
        &verify_value,
        verify_path.to_string(),
        "seam:freshness",
        None,
        &[],
        AgentReceiptProvenance {
            ripr_version: env!("CARGO_PKG_VERSION").to_string(),
            repo_root: ".".to_string(),
            config_fingerprint: None,
            command_template_version: "fixture".to_string(),
            generated_at: "2026-10-04T00:00:00Z".to_string(),
            workflow_artifact: None,
            before_artifact: artifact(&retained_before.display().to_string(), before.as_bytes()),
            after_artifact: artifact(after_path, after.as_bytes()),
            verify_artifact: artifact(verify_path, verify.as_bytes()),
        },
        AgentReceiptAnalysisOutcome::Present(Box::new(outcome)),
    )?;
    let mut receipt: Value = serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
    // Exactly the CLI producer binding path, before immutable retention.
    receipt["repair_attempt"] =
        receipt_binding_from(root, None, "seam:freshness", packet, Some(id.as_str()))
            .map_err(|error| error.message())?;
    write(&root.join(receipt_path), &receipt.to_string())?;
    retain_terminal_evidence(
        root,
        id,
        &[
            BeforeArtifactSource {
                role: "agent_verify",
                path: &root.join(verify_path),
            },
            BeforeArtifactSource {
                role: "agent_receipt",
                path: &root.join(receipt_path),
            },
        ],
    )?;
    let manifest = load_repair_attempt_manifest(root, id)?;
    assert!(matches!(
        load_attempt_terminal_receipt(root, &manifest),
        AttemptTerminalReceipt::Issued { .. }
    ));
    Ok(())
}

#[test]
fn durable_currentness_issued_receipt_at_unknown_head_is_limited() -> Result<(), String> {
    let (root, id) = prepared("issued-unknown")?;
    finish_and_issue(&root, &id)?;
    let before = receipt_document(&root, &id)?;
    assert_eq!(before["status"], "improved");
    let (_, receipt) = with_unavailable_git(&root, || parity(&root, &id, "unknown"))?;
    assert_eq!(receipt["receipt"], before["receipt"]);
    Ok(())
}

#[test]
fn durable_currentness_keeps_tampered_terminal_evidence_invalid_at_historical_head()
-> Result<(), String> {
    let (root, id) = prepared("tampered")?;
    finish_and_issue(&root, &id)?;
    let before = receipt_document(&root, &id)?;
    assert_eq!(before["receipt"]["status"], "issued");
    let manifest = load_repair_attempt_manifest(&root, &id)?;
    let verify = find_terminal_artifact_by_role(&manifest, "agent_verify")
        .ok_or_else(|| "fixture lost retained verify".to_string())?;
    // Deliberate negative corruption of this fixture only, never a new
    // producer status or a replacement receipt.
    write(&root.join(&verify.path), "{\"tampered\":true}")?;
    git(&root, &["add", "tests/target.rs"])?;
    git(&root, &["commit", "--no-gpg-sign", "-m", "later head"])?;
    let receipt_id = super::receipt_id_for_test_wire(id.as_str())?;
    let receipt = WorkspaceSession::default()
        .receipt_status_document(&receipt_id, Some(&root), None)
        .map_err(|failure| failure.detail)?;
    assert_eq!(receipt["status"], "invalid");
    assert_eq!(receipt["receipt"]["status"], "unavailable");
    assert_eq!(receipt["currentness"]["state"], "historical");
    Ok(())
}

/// #5256 F1 on the MCP path: a retained receipt whose three verdict strings
/// were flipped and whose manifest digest was rebound must read `invalid` /
/// `unavailable` from the receipt-status document, never `improved`.
#[test]
fn forged_terminal_verdict_reads_invalid_on_mcp_receipt_status() -> Result<(), String> {
    let (root, id) = prepared("forged-verdict")?;
    let packet = finish_without_receipt(&root, &id)?;
    issue_terminal_receipt_with_grip(&root, &id, &packet, "weakly_gripped", "unchanged")?;
    let honest = receipt_document(&root, &id)?;
    assert_eq!(honest["status"], "unchanged");
    assert_eq!(honest["receipt"]["status"], "issued");
    let manifest = load_repair_attempt_manifest(&root, &id)?;
    let receipt_path = root.join(
        &find_terminal_artifact_by_role(&manifest, "agent_receipt")
            .ok_or_else(|| "fixture lost retained receipt".to_string())?
            .path,
    );
    let mut forged: Value = serde_json::from_str(
        &std::fs::read_to_string(&receipt_path).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    forged["summary"]["receipt_state"] = json!("receipt_movement_improved");
    forged["summary"]["next_action"]["kind"] = json!("improved");
    forged["seam"]["change"] = json!("improved");
    assert_eq!(forged["provenance"]["movement"], "unchanged");
    let forged_bytes = serde_json::to_string_pretty(&forged).map_err(|error| error.to_string())?;
    write(&receipt_path, &forged_bytes)?;
    let manifest_path = root.join(format!(
        "target/ripr/repair-attempts/{}/attempt.json",
        id.as_str()
    ));
    let mut manifest_value: Value = serde_json::from_str(
        &std::fs::read_to_string(&manifest_path).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    let entry = manifest_value["terminal_artifacts"]
        .as_array_mut()
        .ok_or_else(|| "fixture lost terminal_artifacts".to_string())?
        .iter_mut()
        .find(|artifact| artifact["role"] == "agent_receipt")
        .ok_or_else(|| "fixture lost its agent_receipt entry".to_string())?;
    entry["sha256"] = json!(format!(
        "sha256:{:x}",
        Sha256::digest(forged_bytes.as_bytes())
    ));
    entry["bytes"] = json!(forged_bytes.len() as u64);
    write(
        &manifest_path,
        &serde_json::to_string_pretty(&manifest_value).map_err(|error| error.to_string())?,
    )?;
    let forged_document = receipt_document(&root, &id)?;
    assert_eq!(forged_document["status"], "invalid");
    assert_eq!(forged_document["receipt"]["status"], "unavailable");
    Ok(())
}

#[test]
fn durable_currentness_unknown_head_never_offers_continuation() -> Result<(), String> {
    let (root, id) = prepared("unknown")?;
    let (attempt, receipt) = with_unavailable_git(&root, || parity(&root, &id, "unknown"))?;
    assert!(attempt["next_command"].is_null());
    assert_eq!(attempt["command_routes"], json!([]));
    assert_eq!(receipt["status"], "limited");
    Ok(())
}

/// Compare the public CLI DTO decision with the durable MCP document, while
/// proving repeated reads leave all retained attempt files unchanged.
fn selected_action_parity(
    root: &Path,
    id: &RepairAttemptId,
    expected_class: &str,
    expected_step: Option<&str>,
) -> Result<Value, String> {
    let manifest = load_repair_attempt_manifest(root, id)?;
    let attempt_directory = root.join(format!("target/ripr/repair-attempts/{}", id.as_str()));
    let mut paths = vec![attempt_directory.join("attempt.json")];
    paths.extend(
        manifest
            .artifacts
            .iter()
            .map(|artifact| root.join(&artifact.path)),
    );
    paths.extend(
        manifest
            .terminal_artifacts
            .iter()
            .map(|artifact| root.join(&artifact.path)),
    );
    let before = paths
        .iter()
        .map(|path| {
            std::fs::read(path).map_err(|error| format!("read {}: {error}", path.display()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let cli = crate::app::agent_status::build_agent_attempt_status(root, root, None, id)?;
    assert_eq!(cli.attempt.status_class, expected_class);
    assert_eq!(
        cli.next_action.as_ref().map(|action| action.step.as_str()),
        expected_step
    );
    // #10009: decision parity with the CLI is on the *action* (step and
    // presence); the rendered command intentionally differs in the root
    // binding — the CLI binds the selected repository for paste-and-run,
    // the bounded MCP projection renders the portable root `.` and never
    // names the host-local checkout (ADR 0022).
    let cli_command = cli
        .next_action
        .as_ref()
        .map(|action| action.command.as_str());
    let session = WorkspaceSession::default();
    let document = session
        .repair_attempt_document(id.as_str(), Some(root), None)
        .map_err(|failure| failure.detail)?;
    assert_eq!(
        document["next_command"].is_null(),
        cli_command.is_none(),
        "MCP/CLI next-action presence diverged"
    );
    if let (Some(mcp_rendered), Some(cli_rendered)) =
        (document["next_command"].as_str(), cli_command)
    {
        // The CLI renders the bound root through `root_path_display` (#4287:
        // a literal backslash in a Unix root is a filename character and is
        // kept, not rewritten to `/`) and shell-quotes it when the spelling
        // needs one, so compare against that rendered token, not the raw path.
        let host_root = crate::agent::loop_commands::shell_arg(
            &crate::agent::loop_commands::root_path_display(root),
        );
        assert!(
            cli_rendered.contains(host_root.as_str()),
            "CLI restart display must bind the selected repository: {cli_rendered}"
        );
        // The MCP projection must not name the host root in ANY spelling:
        // raw, display, or shell-quoted.
        for spelling in [
            root.to_string_lossy().into_owned(),
            crate::agent::loop_commands::display_path(root),
            host_root,
        ] {
            assert!(
                !mcp_rendered.contains(spelling.as_str()),
                "MCP projection leaked the host-local root ({spelling}): {mcp_rendered}"
            );
        }
        assert!(
            mcp_rendered.contains("--root ."),
            "MCP projection must render the portable root: {mcp_rendered}"
        );
    }
    assert_eq!(document["attempt_id"], id.as_str());
    // The primary RED discriminator is semantic: the inherited projection
    // offers the stored after even when the CLI finishes or restarts before.
    assert_eq!(document["seam_id"], manifest.seam_id);
    assert_eq!(document["currentness"]["state"], "current");
    assert_eq!(document["currentness"]["state"], cli.attempt.currentness);
    if expected_step == Some("repair_attempt_after") {
        assert_eq!(document["command_routes"].as_array().map(Vec::len), Some(2));
        // Ordinary after-phase routes share the status renderer (#7879):
        // MCP/CLI next_command name `ripr continue`. Persisted attempt.json
        // keeps the advanced spelling for machine drivers and trust-bound
        // routes the façade cannot run.
        let rendered = document["next_command"]
            .as_str()
            .ok_or_else(|| "missing awaiting next_command".to_string())?;
        assert!(
            rendered.starts_with("ripr continue --root . "),
            "ordinary after-phase projection must name `ripr continue` with the portable root: {rendered}"
        );
        assert!(
            !rendered.contains("--phase after"),
            "ordinary after-phase projection must not teach `--phase after`: {rendered}"
        );
        assert_ne!(document["next_command"], json!(manifest.next_command));
        assert!(
            manifest.next_command.contains("--phase after"),
            "persisted next_command stays advanced: {}",
            manifest.next_command
        );
    } else {
        assert_eq!(document["command_routes"], json!([]));
        assert_ne!(document["next_command"], manifest.next_command);
    }
    assert_eq!(
        session
            .repair_attempt_document(id.as_str(), Some(root), None)
            .map_err(|failure| failure.detail)?,
        document
    );
    for (path, bytes) in paths.iter().zip(before) {
        assert_eq!(
            std::fs::read(path).map_err(|error| error.to_string())?,
            bytes
        );
    }
    Ok(document)
}

#[test]
fn durable_selected_action_finished_current_has_no_continuation() -> Result<(), String> {
    let (root, id) = prepared("action-finished")?;
    finish_and_issue(&root, &id)?;
    assert_eq!(receipt_document(&root, &id)?["status"], "improved");
    selected_action_parity(&root, &id, "finished_current", None)?;
    Ok(())
}

#[test]
fn durable_selected_action_failed_current_restarts_before() -> Result<(), String> {
    let (root, id) = prepared("action-failed")?;
    // The real finish producer evaluates this forbidden edit; no manifest
    // state or after verdict is authored by the test.
    write(
        &root.join("tests/target.rs"),
        "#[test]\nfn focused() {}\n\n#[test]\nfn added() { assert_eq!(1, 1); }\n",
    )?;
    write(&root.join("outside.rs"), "pub fn forbidden() {}\n")?;
    let manifest = load_repair_attempt_manifest(&root, &id)?;
    let packet = find_manifest_artifact_by_role(&manifest, "agent_packet")
        .ok_or_else(|| "fixture lost retained packet".to_string())?;
    let after = finish_repair_attempt(
        &root,
        &id,
        &root.join(&packet.path),
        crate::edit_cage::HeadMovement::AdmitDescendantCommits,
    )?;
    assert!(after.current);
    assert_eq!(
        after.verdict.status,
        crate::edit_cage::EditCageVerdictStatus::Violated
    );
    assert!(
        after
            .verdict
            .violations
            .iter()
            .any(|violation| violation.path == "outside.rs")
    );
    assert_eq!(
        load_repair_attempt_manifest(&root, &id)?.state,
        RepairAttemptState::Failed
    );
    selected_action_parity(&root, &id, "failed", Some("repair_attempt_before"))?;
    Ok(())
}

#[test]
fn durable_selected_action_open_gap_current_restarts_before() -> Result<(), String> {
    let (root, id) = prepared("action-open-gap")?;
    let packet = finish_without_receipt(&root, &id)?;
    issue_terminal_receipt_with_grip(&root, &id, &packet, "weakly_gripped", "unchanged")?;
    assert_eq!(receipt_document(&root, &id)?["status"], "unchanged");
    selected_action_parity(&root, &id, "limited", Some("repair_attempt_before"))?;
    Ok(())
}

#[test]
fn durable_selected_action_awaiting_and_descendant_keep_after() -> Result<(), String> {
    let (root, id) = prepared("action-positive")?;
    let before = selected_action_parity(&root, &id, "awaiting_edit", Some("repair_attempt_after"))?;
    write(
        &root.join("tests/target.rs"),
        "#[test]\nfn focused() {}\n\n#[test]\nfn added() { assert_eq!(1, 1); }\n",
    )?;
    git(&root, &["add", "tests/target.rs"])?;
    git(&root, &["commit", "--no-gpg-sign", "-m", "focused edit"])?;
    let after = selected_action_parity(&root, &id, "awaiting_edit", Some("repair_attempt_after"))?;
    assert_eq!(after["next_command"], before["next_command"]);
    assert_eq!(after["command_routes"], before["command_routes"]);
    Ok(())
}

#[test]
fn durable_selected_action_tampered_terminal_restarts_without_old_routes() -> Result<(), String> {
    let (root, id) = prepared("action-tampered")?;
    finish_and_issue(&root, &id)?;
    let manifest = load_repair_attempt_manifest(&root, &id)?;
    let verify = find_terminal_artifact_by_role(&manifest, "agent_verify")
        .ok_or_else(|| "fixture lost retained verify".to_string())?;
    write(&root.join(&verify.path), "{\"tampered\":true}")?;
    assert_eq!(receipt_document(&root, &id)?["status"], "invalid");
    selected_action_parity(
        &root,
        &id,
        "corrupt_or_unavailable",
        Some("repair_attempt_before"),
    )?;
    Ok(())
}

#[test]
fn durable_selected_action_open_gap_unknown_head_does_not_offer_restart() -> Result<(), String> {
    let (root, id) = prepared("action-open-unknown")?;
    let packet = finish_without_receipt(&root, &id)?;
    issue_terminal_receipt_with_grip(&root, &id, &packet, "weakly_gripped", "unchanged")?;
    selected_action_parity(&root, &id, "limited", Some("repair_attempt_before"))?;
    let (attempt, receipt) = with_unavailable_git(&root, || parity(&root, &id, "unknown"))?;
    assert!(attempt["next_command"].is_null());
    assert_eq!(attempt["command_routes"], json!([]));
    assert_eq!(receipt["status"], "limited");
    Ok(())
}

/// #13216: producer-created before evidence, shared status, both MCP reads,
/// repeat repair and ordinary continue must make the same readiness decision.
#[test]
fn retained_baseline_readiness_is_shared_across_lifecycle_consumers() -> Result<(), String> {
    use crate::app::task_first::{
        ContinueSelection, reusable_awaiting_attempt, select_continue_attempt,
    };
    for (label, capture, expected_ambiguity, disposition) in [
        (
            "baseline-clean",
            BaselineFixture::Unambiguous,
            Some(false),
            "resumable",
        ),
        (
            "baseline-ambiguous",
            BaselineFixture::Ambiguous,
            Some(true),
            "baseline_ambiguous",
        ),
        (
            "baseline-missing",
            BaselineFixture::Missing,
            None,
            "baseline_unavailable",
        ),
    ] {
        let (root, id) = prepare_with_baseline(fixture_root(label)?, capture)?;
        let manifest = load_repair_attempt_manifest(&root, &id)?;
        let manifest_path = root.join(format!(
            "target/ripr/repair-attempts/{}/attempt.json",
            id.as_str()
        ));
        let original = std::fs::read(&manifest_path).map_err(|error| error.to_string())?;
        let baseline = repair_attempt_baseline_reading(&root, &manifest);
        assert_eq!(baseline.ambiguous(), expected_ambiguity);
        let usable = matches!(capture, BaselineFixture::Unambiguous);
        let class = if usable { "awaiting_edit" } else { "limited" };
        let step = if usable {
            "repair_attempt_after"
        } else {
            "repair_attempt_before"
        };
        let document = selected_action_parity(&root, &id, class, Some(step))?;
        assert_eq!(document["baseline_ambiguous"], json!(expected_ambiguity));
        assert_eq!(document["state"], "awaiting_edit");
        assert_eq!(receipt_document(&root, &id)?["status"], class);
        let cli = crate::app::agent_status::build_agent_attempt_status(&root, &root, None, &id)?;
        assert_eq!(cli.attempt.state, Some("awaiting_edit"));
        assert_eq!(cli.attempt.baseline_ambiguous, expected_ambiguity);
        let inventory = crate::app::agent_status::build_agent_status_report(&root, &root);
        assert_eq!(inventory.repair_attempts.len(), 1);
        assert_eq!(inventory.repair_attempts[0].disposition, disposition);
        assert_eq!(
            inventory
                .next_command
                .as_ref()
                .map(|next| next.step.as_str()),
            Some(step)
        );
        assert_eq!(
            reusable_awaiting_attempt(&root, "seam:freshness").is_some(),
            usable
        );
        for selected_id in [None, Some(id.as_str())] {
            match select_continue_attempt(&root, selected_id)? {
                ContinueSelection::Proceed { attempt_id } if usable => assert_eq!(attempt_id, id),
                ContinueSelection::BaselineBlocked { reports, total } if !usable => {
                    assert_eq!(reports.len(), 1);
                    assert_eq!(total, 1);
                    assert_eq!(reports[0].attempt.status_class, "limited");
                    assert_eq!(reports[0].attempt.attempt_id, id.as_str());
                }
                _ => {
                    return Err(format!(
                        "{label}: ordinary continuation disagrees with baseline"
                    ));
                }
            }
        }
        assert_eq!(
            std::fs::read(&manifest_path).map_err(|error| error.to_string())?,
            original
        );
        // An in-memory prose change cannot change the digest-bound reading.
        let mut without_prose = manifest.clone();
        without_prose.limitations.clear();
        assert_eq!(
            repair_attempt_baseline_reading(&root, &without_prose),
            baseline
        );
        if !usable {
            assert!(
                document["command_routes"]
                    .as_array()
                    .is_some_and(Vec::is_empty)
            );
            assert!(
                cli.limitations
                    .first()
                    .is_some_and(|line| line.contains("baseline"))
            );
        }
        if matches!(capture, BaselineFixture::Missing) {
            assert!(document["baseline_unavailable_reason"].as_str().is_some());
            assert!(cli.attempt.baseline_unavailable_reason.is_some());
        }
        if matches!(capture, BaselineFixture::Ambiguous) {
            // A different compatibility capture cannot cure retained history.
            let compatibility_path = root.join("target/ripr/workflow/baseline.json");
            let bytes = std::fs::read(&compatibility_path).map_err(|error| error.to_string())?;
            let mut replacement: Value =
                serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
            replacement["ambiguous"] = json!(false);
            write(&compatibility_path, &replacement.to_string())?;
            let reread =
                crate::app::agent_status::build_agent_attempt_status(&root, &root, None, &id)?;
            assert_eq!(reread.attempt.baseline_ambiguous, Some(true));
            assert_eq!(reread.attempt.status_class, "limited");
        }
    }
    Ok(())
}

/// Artifact failures are failures, not an omitted boolean interpreted as a
/// clean capture. The existing inventory corruption barrier stays in force.
#[test]
fn retained_baseline_artifact_failures_never_offer_continuation() -> Result<(), String> {
    use crate::app::task_first::{reusable_awaiting_attempt, select_continue_attempt};
    for damage in ["tampered", "missing", "directory"] {
        let (root, id) = prepared(&format!("baseline-{damage}"))?;
        let manifest = load_repair_attempt_manifest(&root, &id)?;
        let artifact = find_manifest_artifact_by_role(&manifest, "edit_cage_baseline")
            .ok_or_else(|| "fixture lost its baseline".to_string())?;
        let retained = root.join(&artifact.path);
        match damage {
            "tampered" => write(&retained, "{broken baseline")?,
            "missing" => std::fs::remove_file(&retained).map_err(|error| error.to_string())?,
            _ => {
                std::fs::remove_file(&retained).map_err(|error| error.to_string())?;
                std::fs::create_dir(&retained).map_err(|error| error.to_string())?;
            }
        }
        let reading = repair_attempt_baseline_reading(&root, &manifest);
        assert_eq!(reading.ambiguous(), None);
        assert!(!reading.permits_continuation());
        assert!(reading.unavailable_reason().is_some());
        let status = crate::app::agent_status::build_agent_attempt_status(&root, &root, None, &id)?;
        assert_eq!(status.attempt.status_class, "corrupt_or_unavailable");
        assert_eq!(status.attempt.baseline_ambiguous, None);
        assert!(status.next_action.is_none());
        let inventory = crate::app::agent_status::build_agent_status_report(&root, &root);
        assert!(inventory.repair_attempts.is_empty());
        assert!(inventory.next_command.is_none());
        assert!(
            inventory
                .warnings
                .iter()
                .any(|warning| warning.kind == "repair_attempt_unreadable")
        );
        assert!(reusable_awaiting_attempt(&root, "seam:freshness").is_none());
        for selected_id in [None, Some(id.as_str())] {
            assert!(
                matches!(
                    select_continue_attempt(&root, selected_id),
                    Err(reason) if reason.contains(artifact.path.as_str())
                ),
                "{damage} baseline: continue {selected_id:?} must refuse the damaged retained artifact"
            );
        }
        let session = WorkspaceSession::default();
        let receipt_id = super::receipt_id_for_test_wire(id.as_str())?;
        for (route, result) in [
            (
                "repair attempt",
                session.repair_attempt_document(id.as_str(), Some(&root), None),
            ),
            (
                "receipt status",
                session.receipt_status_document(&receipt_id, Some(&root), None),
            ),
        ] {
            assert!(
                matches!(result, Err(failure) if failure.code == CODE_ATTEMPT_INVALID),
                "{damage} baseline: {route} must refuse as attempt_invalid"
            );
        }
    }
    Ok(())
}

/// Explicit low-level after still records the true Incomparable verdict; the
/// advisory fix neither rewrites the manifest nor invents a terminal state.
#[test]
fn ambiguous_baseline_keeps_explicit_after_finish_authority() -> Result<(), String> {
    let (root, id) = prepare_with_baseline(
        fixture_root("baseline-explicit-after")?,
        BaselineFixture::Ambiguous,
    )?;
    let manifest = load_repair_attempt_manifest(&root, &id)?;
    let packet = find_manifest_artifact_by_role(&manifest, "agent_packet")
        .ok_or_else(|| "fixture lost retained packet".to_string())?;
    let after = finish_repair_attempt(
        &root,
        &id,
        &root.join(&packet.path),
        crate::edit_cage::HeadMovement::AdmitDescendantCommits,
    )?;
    assert_eq!(
        after.verdict.status,
        crate::edit_cage::EditCageVerdictStatus::Incomparable
    );
    assert_eq!(
        load_repair_attempt_manifest(&root, &id)?.state,
        RepairAttemptState::Incomparable
    );
    assert_eq!(receipt_document(&root, &id)?["status"], "limited");
    selected_action_parity(&root, &id, "incomparable", Some("repair_attempt_before"))?;
    Ok(())
}

#[test]
fn baseline_block_preserves_an_existing_refusal_budget_and_history() -> Result<(), String> {
    use crate::app::repair_attempt::{
        REPAIR_ATTEMPT_AFTER_REFUSAL_BUDGET, record_repair_attempt_after_refusal,
    };
    use crate::app::task_first::{ContinueSelection, select_continue_attempt};
    let (root, id) = prepare_with_baseline(
        fixture_root("baseline-with-spent-budget")?,
        BaselineFixture::Ambiguous,
    )?;
    for _ in 0..REPAIR_ATTEMPT_AFTER_REFUSAL_BUDGET {
        record_repair_attempt_after_refusal(&root, &id, "retained refusal fixture")?;
    }
    let before = load_repair_attempt_manifest(&root, &id)?;
    assert!(crate::app::repair_attempt::after_refusal_budget_exhausted(
        &before
    ));
    assert!(matches!(
        select_continue_attempt(&root, Some(id.as_str()))?,
        ContinueSelection::BaselineBlocked { .. }
    ));
    match select_continue_attempt(&root, None)? {
        ContinueSelection::NoneAvailable {
            prepared,
            terminal,
            trust_bound,
        } => {
            assert_eq!((prepared, terminal, trust_bound), (0, 1, 0));
        }
        _ => return Err("implicit continue must keep the spent-budget exclusion".to_string()),
    }
    assert_eq!(load_repair_attempt_manifest(&root, &id)?, before);
    Ok(())
}

/// Only detailed blocked reports are capped; the eligibility scan must still
/// see a clean attempt beyond that cap and must retain the full blocked total.
#[test]
fn blocked_baseline_reports_are_bounded_after_complete_selection() -> Result<(), String> {
    use crate::app::repair_attempt::{
        BeforeRepairAttemptIdentity, begin_repair_attempt_with_identity,
    };
    use crate::app::task_first::{
        CONTINUE_BASELINE_REPORT_LIMIT, ContinueSelection, select_continue_attempt,
    };
    let (root, id) = prepare_with_baseline(
        fixture_root("baseline-report-bound")?,
        BaselineFixture::Ambiguous,
    )?;
    let manifest = load_repair_attempt_manifest(&root, &id)?;
    let paths = manifest
        .artifacts
        .iter()
        .map(|artifact| root.join(&artifact.path))
        .collect::<Vec<_>>();
    let sources = manifest
        .artifacts
        .iter()
        .zip(&paths)
        .map(|(artifact, path)| BeforeArtifactSource {
            role: &artifact.role,
            path,
        })
        .collect::<Vec<_>>();
    let total = CONTINUE_BASELINE_REPORT_LIMIT + 2;
    let mut identities = (0..total)
        .map(|_| BeforeRepairAttemptIdentity::prepare(&root, "seam:freshness"))
        .collect::<Result<Vec<_>, _>>()?;
    identities.sort_by(|left, right| left.attempt_id().cmp(right.attempt_id()));
    // Reserve the lexically last identity for the clean candidate, so the
    // sorted production inventory places more than the report cap before it.
    let clean_identity = identities
        .pop()
        .ok_or_else(|| "fixture did not allocate a clean identity".to_string())?;
    for identity in identities {
        begin_repair_attempt_with_identity(
            BeginRepairAttemptOptions {
                root: &root,
                root_argument: &root,
                seam_id: "seam:freshness",
                sources: &sources,
                expected_repository_head: None,
                next_command_suffix: None,
                store: None,
            },
            &identity,
        )?;
    }
    match select_continue_attempt(&root, None)? {
        ContinueSelection::BaselineBlocked {
            reports,
            total: observed,
        } => {
            assert_eq!(observed, total);
            assert_eq!(reports.len(), CONTINUE_BASELINE_REPORT_LIMIT);
            assert!(
                reports
                    .iter()
                    .all(|report| report.attempt.status_class == "limited")
            );
            assert!(reports.iter().all(|report| {
                report
                    .next_action
                    .as_ref()
                    .is_some_and(|next| next.step == "repair_attempt_before")
            }));
        }
        _ => {
            return Err(
                "blocked population must not manufacture continuation/completion".to_string(),
            );
        }
    }
    // The index condition is removed and a genuinely new clean capture is
    // published after the blocked population. Eligibility is never truncated.
    git(&root, &["reset", "--mixed", "HEAD"])?;
    let baseline_path = root.join("target/ripr/workflow/clean-after-blocked.json");
    let packet = find_manifest_artifact_by_role(&manifest, "agent_packet")
        .ok_or_else(|| "fixture lost packet".to_string())?;
    let packet_text =
        std::fs::read_to_string(root.join(&packet.path)).map_err(|error| error.to_string())?;
    let policy = edit_cage_policy_from_packet(&packet_text, "seam:freshness")?;
    write_edit_cage_baseline(&root, &baseline_path, &policy)?;
    let clean_sources = sources
        .iter()
        .map(|source| BeforeArtifactSource {
            role: source.role,
            path: if source.role == "edit_cage_baseline" {
                &baseline_path
            } else {
                source.path
            },
        })
        .collect::<Vec<_>>();
    let clean = begin_repair_attempt_with_identity(
        BeginRepairAttemptOptions {
            root: &root,
            root_argument: &root,
            seam_id: "seam:freshness",
            sources: &clean_sources,
            expected_repository_head: None,
            next_command_suffix: None,
            store: None,
        },
        &clean_identity,
    )?;
    assert!(!clean.baseline_ambiguous);
    let entries = inventory_repair_attempts_from(&root, None)?;
    let clean_position = entries
        .iter()
        .position(|entry| match entry {
            RepairAttemptInventoryEntry::Valid(manifest) => {
                manifest.repair_attempt_id == clean.manifest.repair_attempt_id
            }
            _ => false,
        })
        .ok_or_else(|| "clean candidate was not inventoried".to_string())?;
    assert!(clean_position >= CONTINUE_BASELINE_REPORT_LIMIT);
    match select_continue_attempt(&root, None)? {
        ContinueSelection::Proceed { attempt_id } => {
            assert_eq!(attempt_id, clean.manifest.repair_attempt_id);
        }
        _ => {
            return Err(
                "full eligibility scan must find the clean candidate beyond the report bound"
                    .to_string(),
            );
        }
    }
    Ok(())
}

/// The retained packet bytes the durable route projection reads, with the
/// loaded manifest that names them. Calling the projection directly bypasses
/// the store's digest validation, so each case isolates the route logic.
fn retained_packet(
    root: &Path,
    id: &RepairAttemptId,
) -> Result<
    (
        crate::app::repair_attempt::RepairAttemptManifest,
        PathBuf,
        Value,
    ),
    String,
> {
    let manifest = load_repair_attempt_manifest(root, id)?;
    let artifact = find_manifest_artifact_by_role(&manifest, "agent_packet")
        .ok_or("fixture manifest must retain an agent_packet")?;
    let path = root.join(&artifact.path);
    let packet: Value = serde_json::from_slice(
        &std::fs::read(&path).map_err(|error| format!("read {}: {error}", path.display()))?,
    )
    .map_err(|error| error.to_string())?;
    Ok((manifest, path, packet))
}

#[test]
fn durable_command_routes_project_typed_specs_tagged_with_their_route_role() -> Result<(), String> {
    let (root, id) = prepared("routes-typed")?;
    let (manifest, path, packet) = retained_packet(&root, &id)?;
    let (routes, limitations) = durable_command_routes(&root, &manifest);
    assert!(limitations.is_empty(), "{limitations:?}");
    let roles: Vec<_> = routes
        .iter()
        .map(|route| route["route_role"].clone())
        .collect();
    assert_eq!(roles, vec![json!("verify"), json!("receipt")]);
    // The typed spec itself, not a reconstruction of its display, is projected.
    let verify: crate::domain::CommandSpec =
        serde_json::from_value(packet["command_specs"]["verify"].clone())
            .map_err(|error| error.to_string())?;
    let mut expected = command_spec_document(&verify);
    expected["route_role"] = json!("verify");
    assert_eq!(routes[0], expected);
    // A batch-shaped packet is read from its first packet entry.
    write(
        &path,
        &json!({"packets": [{"command_specs": packet["command_specs"].clone()}]}).to_string(),
    )?;
    let (nested, nested_limitations) = durable_command_routes(&root, &manifest);
    assert_eq!(nested, routes);
    assert!(nested_limitations.is_empty());
    Ok(())
}

#[test]
fn durable_command_routes_report_an_unreadable_or_non_json_packet_without_routes()
-> Result<(), String> {
    let (root, id) = prepared("routes-unreadable")?;
    let (manifest, path, _) = retained_packet(&root, &id)?;
    write(&path, "{ not json")?;
    let (routes, limitations) = durable_command_routes(&root, &manifest);
    assert!(routes.is_empty());
    assert_eq!(
        limitations,
        vec!["the retained packet is not JSON; command routes stay unprojected".to_string()]
    );
    std::fs::remove_file(&path).map_err(|error| error.to_string())?;
    let (routes, limitations) = durable_command_routes(&root, &manifest);
    assert!(routes.is_empty());
    assert_eq!(limitations.len(), 1, "{limitations:?}");
    assert!(
        limitations[0].contains("could not be read; command routes stay unprojected"),
        "{limitations:?}"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn durable_command_routes_refuse_fifo_packet_without_blocking() -> Result<(), String> {
    use std::sync::mpsc;
    use std::time::Duration;

    let (root, id) = prepared("routes-fifo")?;
    let (manifest, path, _) = retained_packet(&root, &id)?;
    std::fs::remove_file(&path).map_err(|error| error.to_string())?;
    let made = std::process::Command::new("mkfifo")
        .arg(&path)
        .status()
        .map_err(|error| format!("mkfifo: {error}"))?;
    assert!(made.success(), "mkfifo failed");
    let (tx, rx) = mpsc::channel();
    let manifest_probe = manifest.clone();
    let root_probe = root.0.clone();
    std::thread::spawn(move || {
        let _ = tx.send(durable_command_routes(&root_probe, &manifest_probe));
    });
    let (routes, limitations) = rx
        .recv_timeout(Duration::from_secs(10))
        .map_err(|error| format!("fifo packet route projection blocked: {error}"))?;
    assert!(routes.is_empty());
    assert_eq!(limitations.len(), 1);
    assert!(
        limitations[0].contains("could not be read; command routes stay unprojected"),
        "{limitations:?}"
    );
    std::fs::remove_file(&path).map_err(|error| error.to_string())?;
    write(&path, &json!({"command_specs": []}).to_string())?;
    let (routes, limitations) = durable_command_routes(&root, &manifest);
    assert!(routes.is_empty());
    assert!(limitations.is_empty());
    Ok(())
}

#[test]
fn durable_command_routes_stay_silent_for_legacy_packets_and_missing_artifacts()
-> Result<(), String> {
    let (root, id) = prepared("routes-legacy")?;
    let (mut manifest, path, _) = retained_packet(&root, &id)?;
    // A legacy packet without a command_specs block is normal: no routes and
    // no limitation to report.
    write(&path, &json!({"seam_id": "seam:freshness"}).to_string())?;
    assert_eq!(
        durable_command_routes(&root, &manifest),
        (Vec::new(), Vec::new())
    );
    // A manifest that retains no packet at all projects nothing.
    manifest
        .artifacts
        .retain(|artifact| artifact.role != "agent_packet");
    assert_eq!(
        durable_command_routes(&root, &manifest),
        (Vec::new(), Vec::new())
    );
    Ok(())
}

#[test]
fn durable_command_routes_refuse_a_spec_under_the_wrong_role_or_invalid_shape() -> Result<(), String>
{
    let (root, id) = prepared("routes-wrong-role")?;
    let (manifest, path, packet) = retained_packet(&root, &id)?;
    let specs = &packet["command_specs"];
    let with_specs = |specs: Value| {
        let mut changed = packet.clone();
        changed["command_specs"] = specs;
        write(&path, &changed.to_string())
    };
    // A receipt spec filed under `verify` is not a verify route; the valid
    // receipt route survives and the refusal names the role.
    with_specs(json!({"verify": specs["receipt"].clone(), "receipt": specs["receipt"].clone()}))?;
    let (routes, limitations) = durable_command_routes(&root, &manifest);
    assert_eq!(routes.len(), 1);
    assert_eq!(routes[0]["route_role"], "receipt");
    assert_eq!(
        limitations,
        vec![
            "the retained packet's verify route is not a valid typed CommandSpec and stays unprojected"
                .to_string()
        ]
    );
    // A block that does not parse as a CommandSpec is omitted, never rebuilt.
    with_specs(json!({"verify": {"display": "cargo test"}, "receipt": specs["receipt"].clone()}))?;
    let (routes, limitations) = durable_command_routes(&root, &manifest);
    assert_eq!(routes.len(), 1);
    assert_eq!(routes[0]["route_role"], "receipt");
    assert!(limitations[0].contains("verify route is not a valid typed CommandSpec"));
    // Both slots swapped: nothing is projected and both roles are named.
    with_specs(json!({"verify": specs["receipt"].clone(), "receipt": specs["verify"].clone()}))?;
    let (routes, limitations) = durable_command_routes(&root, &manifest);
    assert!(routes.is_empty());
    assert_eq!(limitations.len(), 2);
    assert!(limitations[0].contains("verify route"));
    assert!(limitations[1].contains("receipt route"));
    // An absent slot is skipped silently.
    with_specs(json!({"verify": specs["verify"].clone()}))?;
    let (routes, limitations) = durable_command_routes(&root, &manifest);
    assert_eq!(routes.len(), 1);
    assert_eq!(routes[0]["route_role"], "verify");
    assert!(limitations.is_empty());
    Ok(())
}

/// #15244: the durable check MCP prepare uses finds the live awaiting attempt
/// the CLI's single-attempt rule finds, for its own seam only.
#[test]
fn durable_attempt_for_seam_finds_the_live_attempt_for_its_seam_only() -> Result<(), String> {
    let (root, id) = prepared("dup-live")?;
    let found = durable_attempt_for_seam(&root, "seam:freshness")
        .map_err(|failure| failure.detail)?
        .ok_or_else(|| "the live awaiting attempt must be found".to_string())?;
    assert_eq!(found.attempt_id, id.as_str());
    // Negative control: another seam has no live attempt.
    let other = durable_attempt_for_seam(&root, "seam:other").map_err(|failure| failure.detail)?;
    assert!(other.is_none(), "another seam must not match");
    Ok(())
}

/// #15244: an unreadable HEAD/store is a typed failure, never "no attempt".
#[test]
fn durable_attempt_for_seam_fails_closed_on_an_unreadable_store() -> Result<(), String> {
    let root = fixture_root("dup-unreadable")?;
    // A Git checkout with no commit: HEAD cannot be read.
    git(&root, &["init"])?;
    let failure = match durable_attempt_for_seam(&root, "seam:freshness") {
        Err(failure) => failure,
        Ok(found) => {
            return Err(format!(
                "an unreadable store must fail closed: {}",
                found.is_some()
            ));
        }
    };
    assert_eq!(failure.code, super::super::workspace::CODE_ANALYSIS_FAILED);
    assert!(failure.detail.contains("no session attempt was created"));
    Ok(())
}

/// #15244: HEAD is readable but the store is a file where its directory
/// belongs, so the inventory fails: a typed failure, not "no attempt".
#[test]
fn durable_attempt_for_seam_fails_closed_when_the_store_is_not_a_directory() -> Result<(), String> {
    let root = fixture_root("dup-store-file")?;
    git(&root, &["init"])?;
    git(
        &root,
        &["config", "user.email", "ripr-test@example.invalid"],
    )?;
    git(&root, &["config", "user.name", "RIPR Test"])?;
    write(&root.join("README.md"), "store in the way\n")?;
    git(&root, &["add", "."])?;
    git(&root, &["commit", "--no-gpg-sign", "-m", "base"])?;
    // Positive control: with no store at all the same call reads cleanly.
    let clean = durable_attempt_for_seam(&root, "seam:freshness").map_err(|f| f.detail)?;
    assert!(clean.is_none(), "an absent store holds no live attempt");
    std::fs::create_dir_all(root.join("target/ripr")).map_err(|error| error.to_string())?;
    write(
        &root.join("target/ripr/repair-attempts"),
        "a file, not a store\n",
    )?;
    let failure = match durable_attempt_for_seam(&root, "seam:freshness") {
        Err(failure) => failure,
        Ok(found) => {
            return Err(format!(
                "a blocked store must fail closed: {}",
                found.is_some()
            ));
        }
    };
    assert_eq!(failure.code, super::super::workspace::CODE_ANALYSIS_FAILED);
    assert!(failure.detail.contains("no session attempt was created"));
    Ok(())
}

/// #15244: only a live awaiting attempt at the current HEAD blocks prepare.
/// A moved HEAD and a finished attempt for the same seam do not.
#[test]
fn durable_attempt_for_seam_ignores_a_moved_head_and_a_finished_attempt() -> Result<(), String> {
    let (moved, moved_id) = prepared("dup-head-moved")?;
    assert_eq!(
        durable_attempt_for_seam(&moved, "seam:freshness")
            .map_err(|f| f.detail)?
            .map(|found| found.attempt_id),
        Some(moved_id.as_str().to_string()),
        "control: the awaiting attempt blocks at its own HEAD"
    );
    write(&moved.join("README.md"), "moved head\n")?;
    git(&moved, &["add", "README.md"])?;
    git(&moved, &["commit", "--no-gpg-sign", "-m", "move head"])?;
    assert!(
        durable_attempt_for_seam(&moved, "seam:freshness")
            .map_err(|f| f.detail)?
            .is_none(),
        "an attempt prepared at an older HEAD must not block"
    );

    let (finished, finished_id) = prepared("dup-finished")?;
    finish_without_receipt(&finished, &finished_id)?;
    assert!(
        durable_attempt_for_seam(&finished, "seam:freshness")
            .map_err(|f| f.detail)?
            .is_none(),
        "a finished attempt is not awaiting its edit and must not block"
    );
    Ok(())
}

/// #15244: a manifest the inventory cannot read could be a live attempt for
/// any seam, so the checked read MCP prepare uses refuses with its diagnostic
/// instead of reading "no attempt". The CLI's lenient selection is unchanged:
/// it still resumes the readable live attempt beside it.
#[test]
fn durable_attempt_for_seam_fails_closed_on_a_corrupt_manifest() -> Result<(), String> {
    let (root, id) = prepared("dup-corrupt")?;
    // Control: the readable store alone yields the live attempt.
    assert_eq!(
        durable_attempt_for_seam(&root, "seam:freshness")
            .map_err(|f| f.detail)?
            .map(|found| found.attempt_id),
        Some(id.as_str().to_string()),
    );
    let corrupt = root.join("target/ripr/repair-attempts/corrupt-attempt");
    std::fs::create_dir_all(&corrupt).map_err(|error| error.to_string())?;
    write(&corrupt.join("attempt.json"), "{ not a manifest")?;
    // Stimulus precondition: the store stays readable and the inventory
    // records exactly this directory as an unreadable entry.
    let entries = crate::app::repair_attempt::inventory_repair_attempts(&root)?;
    let invalid: Vec<&str> = entries
        .iter()
        .filter_map(|entry| match entry {
            crate::app::repair_attempt::RepairAttemptInventoryEntry::Invalid {
                directory, ..
            } => Some(directory.as_str()),
            crate::app::repair_attempt::RepairAttemptInventoryEntry::Valid(_) => None,
        })
        .collect();
    assert_eq!(invalid, ["corrupt-attempt"]);
    // Its seam cannot be told, so every seam refuses, the live one included.
    for seam in ["seam:freshness", "seam:other"] {
        let failure = match durable_attempt_for_seam(&root, seam) {
            Err(failure) => failure,
            Ok(found) => {
                return Err(format!(
                    "a corrupt manifest must fail closed for {seam}: {}",
                    found.is_some()
                ));
            }
        };
        assert_eq!(failure.code, super::super::workspace::CODE_ANALYSIS_FAILED);
        assert!(failure.detail.contains("no session attempt was created"));
        assert!(
            failure.detail.contains("corrupt-attempt"),
            "the refusal must name the unreadable manifest: {}",
            failure.detail
        );
    }
    // The CLI keeps its lenient selection.
    assert_eq!(
        crate::app::task_first::reusable_awaiting_attempt(&root, "seam:freshness")
            .map(|found| found.attempt_id),
        Some(id.as_str().to_string()),
    );
    Ok(())
}
