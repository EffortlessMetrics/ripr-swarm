#![cfg(all(not(ripr_lib_test_skip = "mcp"), feature = "lang-rust"))]

use crate::app::agent_brief::AgentBriefPolicy;
use crate::app::test_stub::{
    StubRouteDecision, check_stub_routes, stub_route_decision_for_finding, stub_route_location,
    stub_route_mcp_projection,
};
use crate::app::{CheckInput, FindingNavigation};
use crate::config::RiprConfig;
use crate::domain::{ExposureClass, ProbeFamily};
use crate::mcp::gaps::GapItem;
use crate::mcp::repair_admission::{SEAM_AMBIGUOUS, SEAM_NOT_FOUND, SeamAdmission};
use crate::mcp::repair_card::gather_seam_inventory;
use crate::mcp::workspace::{RefreshSource, Snapshot, WorkspaceSession};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn write_git_diff(root: &Path, diff_path: &Path) -> Result<(), String> {
    let output = std::process::Command::new("git")
        .args(["diff", "HEAD", "--", "src/lib.rs"])
        .current_dir(root)
        .output()
        .map_err(|error| format!("git diff failed: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "git diff exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    std::fs::write(diff_path, &output.stdout).map_err(|error| error.to_string())?;
    Ok(())
}

fn init_git_repo(root: &Path) -> Result<(), String> {
    crate::testing::fixture_git::fixture_git_ok(
        root,
        &["-c", "init.defaultBranch=main", "init", "-q"],
    )?;
    crate::testing::fixture_git::fixture_git_ok(
        root,
        &["config", "user.email", "ripr-test@example.invalid"],
    )?;
    crate::testing::fixture_git::fixture_git_ok(root, &["config", "user.name", "RIPR Test"])?;
    crate::testing::fixture_git::fixture_git_ok(root, &["add", "."])?;
    crate::testing::fixture_git::fixture_git_ok(root, &["commit", "--no-gpg-sign", "-m", "init"])?;
    Ok(())
}

fn scratch_crate(label: &str, source: &str) -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-mcp-was-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        format!("[package]\nname = \"{label}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), source).map_err(|error| error.to_string())?;
    Ok(root)
}

fn check_stub_command(decision: &StubRouteDecision) -> Option<String> {
    let navigation = FindingNavigation::legacy();
    match decision {
        StubRouteDecision::Stub {
            file,
            line,
            kind,
            was,
            ..
        } => Some(navigation.stub_command(file, *line, kind, was.as_deref())),
        StubRouteDecision::SeamStub { seam_id, was } => {
            Some(navigation.stub_seam_command(seam_id, was.as_deref()))
        }
        _ => None,
    }
}

fn mcp_refusal_command(
    finding: &crate::domain::Finding,
    root: &Path,
    changed: Option<&crate::analysis_outcome::ChangedLineIndex>,
) -> Option<String> {
    let location = stub_route_location(finding, root)?;
    let (choice, was) = stub_route_mcp_projection(root, finding, changed);
    let (route, seam_id) = match choice {
        crate::app::test_stub::StubRouteSeamChoice::Location => (Some(location), None),
        crate::app::test_stub::StubRouteSeamChoice::SeamId(id) => (Some(location), Some(id)),
        crate::app::test_stub::StubRouteSeamChoice::Unrunnable => return None,
    };
    FindingNavigation::legacy().agent_stub_refusal_command(
        route.as_ref(),
        seam_id.as_deref(),
        was.as_deref(),
    )
}

fn threshold_change_fixture(
    label: &str,
    old: &str,
    new: &str,
) -> Result<
    (
        PathBuf,
        crate::app::CheckOutput,
        crate::domain::Finding,
        Option<crate::analysis_outcome::ChangedLineIndex>,
    ),
    String,
> {
    let root = scratch_crate(label, old)?;
    init_git_repo(&root)?;
    std::fs::write(root.join("src/lib.rs"), new).map_err(|error| error.to_string())?;
    let diff = root.join("change.patch");
    write_git_diff(&root, &diff)?;
    let output = crate::app::check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(diff),
        ..Default::default()
    })?;
    let changed = output
        .analysis_outcome
        .as_ref()
        .and_then(|outcome| outcome.changed_lines.as_ref())
        .cloned();
    let finding = output
        .findings
        .iter()
        .find(|finding| {
            finding.probe.family == ProbeFamily::Predicate
                && finding.class != ExposureClass::Exposed
        })
        .ok_or_else(|| {
            format!(
                "expected one non-exposed predicate finding: {:?}",
                output.findings
            )
        })?
        .clone();
    Ok((root, output, finding, changed))
}

fn run_threshold_change(label: &str, old: &str, new: &str, expect_was: bool) -> Result<(), String> {
    let (root, output, finding, changed) = threshold_change_fixture(label, old, new)?;
    let changed = changed.as_ref();
    let decision = stub_route_decision_for_finding(&root, &finding, changed)
        .ok_or_else(|| format!("expected a stub route decision for {label}"))?;
    let check_command = check_stub_command(&decision)
        .ok_or_else(|| format!("route must name a stub command: {decision:?}"))?;
    let config = RiprConfig::default();
    let routes = check_stub_routes(&root, &config, &output, &mut None);
    if let Some(route) = routes.iter().find(|route| route.finding_id == finding.id) {
        let triage_command = check_stub_command(&route.decision).ok_or_else(|| {
            format!(
                "triage route must name a stub command: {:?}",
                route.decision
            )
        })?;
        if triage_command != check_command {
            return Err(format!(
                "triage and resolver commands diverged for {label}\ntriage: {triage_command}\nresolver: {check_command}"
            ));
        }
    }
    let mcp_command = mcp_refusal_command(&finding, &root, changed)
        .ok_or_else(|| "MCP must name the same stub command".to_string())?;
    if check_command != mcp_command {
        return Err(format!(
            "check and MCP commands diverged for {label}\ncheck: {check_command}\nmcp: {mcp_command}"
        ));
    }
    if expect_was {
        if !check_command.contains("--was") {
            return Err(format!("expected --was on command: {check_command}"));
        }
    } else if check_command.contains("--was") {
        return Err(format!("did not expect --was on command: {check_command}"));
    }
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())
}

fn assert_prepare_repair_stub_was(
    root: &Path,
    output: &crate::app::CheckOutput,
    finding: &crate::domain::Finding,
    expected_command: &str,
) -> Result<(), String> {
    let config = RiprConfig::default();
    let policy = AgentBriefPolicy::from_config(&config);
    let inventory =
        gather_seam_inventory(root, &config, &output.findings).map_err(|failure| failure.detail)?;
    let admission = SeamAdmission::evaluate(
        &output.findings,
        &inventory.candidate_seams,
        policy,
        &inventory.completeness,
        root,
    );
    let exposes_stub = admission.verdict(&finding.id).is_some_and(|verdict| {
        matches!(
            verdict,
            crate::mcp::repair_admission::SeamVerdict::Refused { code, .. }
                if code == SEAM_NOT_FOUND || code == SEAM_AMBIGUOUS
        )
    });
    let admission = if exposes_stub {
        admission
    } else {
        // `ripr_prepare_repair` names `stub_route` only for `seam_not_found`
        // and `seam_ambiguous` (#11622). A repo with seams classified may
        // instead refuse as `seam_gate_refused`; an empty inventory retries
        // under the same resolver rules the refresh uses when no seam binds.
        SeamAdmission::evaluate(
            &output.findings,
            &[],
            policy,
            &crate::mcp::repair_admission::InventoryCompleteness::Complete,
            root,
        )
    };
    let snapshot = Snapshot::from_output_admitted(
        output,
        Some("root:sha256:stub-was-e2e"),
        &admission,
        RefreshSource::Committed,
    )
    .map_err(|failure| failure.detail)?;
    let item = snapshot
        .items
        .iter()
        .find(|item| item.finding_id == finding.id)
        .ok_or_else(|| "snapshot must serve the predicate finding".to_string())?;
    if item.stub_route_was.is_none() {
        return Err(format!(
            "snapshot item must carry stub_route_was (ineligibility={:?})",
            item.repair_readiness.ineligibility
        ));
    }
    let canonical_id = item.canonical_id.clone();
    let mut session = WorkspaceSession {
        in_flight: false,
        last_good: Some(Arc::new(snapshot)),
        ..WorkspaceSession::default()
    };
    let document = session
        .prepare_repair(&canonical_id, None, Some("root:sha256:stub-was-e2e"), None)
        .map_err(|failure| failure.detail)?;
    if document
        .pointer("/next/kind")
        .and_then(serde_json::Value::as_str)
        != Some("write_test_by_hand")
    {
        return Err(format!(
            "moved-threshold refusal must route write_test_by_hand: {document}"
        ));
    }
    let command = document
        .pointer("/next/stub_route/command")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("prepare_repair must expose stub_route.command: {document}"))?;
    if command != expected_command {
        return Err(format!(
            "prepare_repair stub_route.command diverged\nexpected: {expected_command}\ngot: {command}"
        ));
    }
    Ok(())
}

/// #22115: MCP copies the same `--was` the check renderer prints and the
/// `ripr_prepare_repair` refusal document exposes the same stub command.
#[test]
fn check_and_mcp_stub_commands_match_for_a_moved_threshold() -> Result<(), String> {
    let body = "pub fn gate(value: u32) -> bool {\n    10 <= value\n}\n";
    let updated = "pub fn gate(value: u32) -> bool {\n    11 <= value\n}\n";
    let (root, output, finding, changed) =
        threshold_change_fixture("moved-threshold", body, updated)?;
    let changed_ref = changed.as_ref();
    let decision = stub_route_decision_for_finding(&root, &finding, changed_ref)
        .ok_or_else(|| "expected a stub route decision for moved-threshold".to_string())?;
    let check_command = check_stub_command(&decision)
        .ok_or_else(|| format!("route must name a stub command: {decision:?}"))?;
    let config = RiprConfig::default();
    let routes = check_stub_routes(&root, &config, &output, &mut None);
    if let Some(route) = routes.iter().find(|route| route.finding_id == finding.id) {
        let triage_command = check_stub_command(&route.decision).ok_or_else(|| {
            format!(
                "triage route must name a stub command: {:?}",
                route.decision
            )
        })?;
        if triage_command != check_command {
            return Err(format!(
                "triage and resolver commands diverged\ntriage: {triage_command}\nresolver: {check_command}"
            ));
        }
    }
    let mcp_command = mcp_refusal_command(&finding, &root, changed_ref)
        .ok_or_else(|| "MCP must name the same stub command".to_string())?;
    if check_command != mcp_command {
        return Err(format!(
            "check and MCP commands diverged\ncheck: {check_command}\nmcp: {mcp_command}"
        ));
    }
    if !check_command.contains("--was") {
        return Err(format!("expected --was on command: {check_command}"));
    }
    assert_prepare_repair_stub_was(&root, &output, &finding, &mcp_command)?;
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())
}

#[test]
fn operator_only_edits_carry_no_was_on_either_surface() -> Result<(), String> {
    let body = "pub fn gate(value: u32) -> bool {\n    value > 10\n}\n";
    let updated = "pub fn gate(value: u32) -> bool {\n    value >= 10\n}\n";
    run_threshold_change("operator-only", body, updated, false)
}

#[test]
fn inserted_guard_names_false_was_with_shell_quoting() -> Result<(), String> {
    let plain = "pub fn gate(value: i32) -> i32 {\n    value * 2\n}\n";
    let guarded = "pub fn gate(value: i32) -> i32 {\n    if value < 0 {\n        return 0;\n    }\n    value * 2\n}\n";
    let root = scratch_crate("inserted-guard", plain)?;
    let diff = root.join("change.patch");
    let diff_text = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,6 @@\n pub fn gate(value: i32) -> i32 {\n+    if value < 0 {\n+        return 0;\n+    }\n     value * 2\n }\n";
    std::fs::write(&diff, diff_text).map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), guarded).map_err(|error| error.to_string())?;
    let output = crate::app::check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(diff),
        ..Default::default()
    })?;
    let changed = output
        .analysis_outcome
        .as_ref()
        .and_then(|outcome| outcome.changed_lines.as_ref());
    let finding = output
        .findings
        .iter()
        .find(|finding| finding.probe.family == ProbeFamily::Predicate)
        .ok_or_else(|| format!("expected a predicate finding: {:?}", output.findings))?;
    let decision = stub_route_decision_for_finding(&root, finding, changed)
        .ok_or("expected a stub route for the inserted guard")?;
    let check_command = check_stub_command(&decision).ok_or("guard must name a stub command")?;
    let mcp_command = mcp_refusal_command(finding, &root, changed).ok_or("MCP command missing")?;
    if check_command != mcp_command {
        return Err(format!(
            "check and MCP diverged on inserted guard\ncheck: {check_command}\nmcp: {mcp_command}"
        ));
    }
    if !check_command.contains("--was false") {
        return Err(format!("expected --was false: {check_command}"));
    }
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn condition_with_embedded_quote_quotes_was_on_both_surfaces() -> Result<(), String> {
    let old = "pub fn gate(label: &str) -> bool {\n    label == \"alpha\"\n}\n";
    let new = "pub fn gate(label: &str) -> bool {\n    label == \"beta\"\n}\n";
    run_threshold_change("quoted-condition", old, new, true)
}

#[test]
fn non_rust_findings_do_not_gain_a_rust_stub_was() -> Result<(), String> {
    let mut finding = crate::mcp::gaps::test_finding()?;
    finding.probe.location.file = PathBuf::from("src/widget.py");
    finding.language = Some(crate::domain::LanguageId::Python);
    let item = GapItem::from_finding_admitted(
        &finding,
        Path::new("."),
        &SeamAdmission::unevaluated(),
        None,
    )?;
    if item.stub_route_was.is_some() {
        return Err("non-Rust items must not carry stub_route_was".into());
    }
    Ok(())
}
