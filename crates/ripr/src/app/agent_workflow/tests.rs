#![cfg(not(ripr_lib_test_skip = "app"))]
use super::*;

/// FIX (round-3 review): a typed regeneration spec is attached only when
/// it passes its own validation - root-relative writes, no `..`
/// traversal; escaping outputs keep the step legacy-string-only.
#[test]
fn regeneration_specs_require_valid_root_relative_writes() {
    let good = regeneration_spec_if_root_relative(
        AgentArtifactRoute::Packet,
        ".",
        "seam-a",
        "target/ripr/workflow/agent-packet.json",
    );
    assert!(
        good.is_some(),
        "a root-relative write must keep the typed spec"
    );
    assert!(good.as_ref().is_some_and(|spec| spec.validate().is_ok()));

    let escaping = regeneration_spec_if_root_relative(
        AgentArtifactRoute::Packet,
        ".",
        "seam-a",
        "../outside/agent-packet.json",
    );
    assert!(
        escaping.is_none(),
        "a `..`-traversing write must fall back to legacy-string-only"
    );
}

use std::time::{SystemTime, UNIX_EPOCH};

fn unique_workflow_test_dir(label: &str) -> std::path::PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "ripr-agent-workflow-{label}-{}-{stamp}",
        std::process::id()
    ))
}

fn brief_json() -> &'static str {
    r#"{
  "top_seams": [
    {
      "seam_id": "67fc764ba37d77bd",
      "seam_kind": "predicate_boundary",
      "file": "src/pricing.rs",
      "line": 88,
      "grip_class": "weakly_gripped",
      "why_now": {"evidence": "changed owner function"},
      "missing_discriminators": [{"value": "amount == discount_threshold"}],
      "assertion_shape": {"example": "assert_eq!(...)"},
      "recommended_test": {
        "file": "tests/pricing.rs",
        "name": "discount_threshold_equality_boundary_is_asserted"
      },
      "nearest_strong_test_to_imitate": {
        "name": "applies_discount_above_threshold"
      }
    }
  ]
}"#
}

#[test]
fn workflow_manifest_extracts_seam_and_commands() -> Result<(), String> {
    let root = unique_workflow_test_dir("manifest");
    let out_dir = root.join("target/ripr/workflow");
    std::fs::create_dir_all(&out_dir).map_err(|err| format!("create out dir: {err}"))?;
    std::fs::write(out_dir.join("agent-brief.json"), brief_json())
        .map_err(|err| format!("write brief: {err}"))?;

    let manifest = build_agent_workflow_manifest(
        &root,
        Path::new("."),
        &Mode::Draft,
        Path::new("target/ripr/workflow"),
        "67fc764ba37d77bd",
        brief_json(),
    )?;

    assert_eq!(manifest.seam.file.as_deref(), Some("src/pricing.rs"));
    assert_eq!(
        manifest.seam.missing_discriminator.as_deref(),
        Some("amount == discount_threshold")
    );
    let command_rows = manifest
        .commands
        .iter()
        .map(|command| {
            (
                command.step.as_str(),
                command.artifact.as_str(),
                command.purpose.as_str(),
                command.command.clone(),
            )
        })
        .collect::<Vec<_>>();
    // Issue #3872: redirect targets anchor at the resolved --root, so the
    // expected commands build from the same builders the manifest uses
    // (the anchor math itself is pinned in loop_commands tests).
    let seam_id = "67fc764ba37d77bd";
    assert_eq!(
        command_rows,
        vec![
            (
                "workflow_manifest",
                WORKFLOW_MANIFEST_ARTIFACT,
                "Regenerate this source-edit-free workflow manifest.",
                agent_start_command(&bound_root("."), seam_id, "target/ripr/workflow"),
            ),
            (
                "before_snapshot",
                "target/ripr/workflow/before.repo-exposure.json",
                "Capture static seam evidence before editing tests.",
                check_repo_exposure_command(
                    &bound_root("."),
                    "draft",
                    "target/ripr/workflow/before.repo-exposure.json"
                ),
            ),
            (
                "agent_seam_packets",
                "target/ripr/workflow/agent-seam-packets.json",
                "Render the full agent seam packet set for reference.",
                agent_seam_packets_command(
                    &bound_root("."),
                    "draft",
                    "target/ripr/workflow/agent-seam-packets.json"
                ),
            ),
            (
                "agent_packet",
                "target/ripr/workflow/agent-packet.json",
                "Expand the selected seam into a bounded agent packet.",
                agent_packet_command(
                    &bound_root("."),
                    seam_id,
                    "target/ripr/workflow/agent-packet.json"
                ),
            ),
            (
                "agent_brief",
                "target/ripr/workflow/agent-brief.json",
                "Refresh this seam's working-set brief.",
                agent_brief_command(
                    &bound_root("."),
                    seam_id,
                    "target/ripr/workflow/agent-brief.json"
                ),
            ),
            (
                "after_snapshot",
                "target/ripr/workflow/after.repo-exposure.json",
                "Capture static seam evidence after adding one focused test.",
                check_repo_exposure_command(
                    &bound_root("."),
                    "draft",
                    "target/ripr/workflow/after.repo-exposure.json"
                ),
            ),
            (
                "analysis_outcome",
                "target/ripr/workflow/analysis-outcome.json",
                "Capture the producer-backed diff completeness outcome after the focused test change.",
                check_analysis_outcome_command(
                    &bound_root("."),
                    "draft",
                    "target/ripr/workflow/analysis-outcome.json"
                ),
            ),
            (
                "agent_verify",
                "target/ripr/workflow/agent-verify.json",
                "Compare before and after static evidence for the agent loop.",
                agent_verify_command(
                    &bound_root("."),
                    "target/ripr/workflow/before.repo-exposure.json",
                    "target/ripr/workflow/after.repo-exposure.json",
                    Some("target/ripr/workflow/agent-verify.json"),
                ),
            ),
            (
                "agent_receipt",
                WORKFLOW_AGENT_RECEIPT_ARTIFACT,
                "Write a review handoff receipt for the selected seam.",
                agent_receipt_command(
                    &bound_root("."),
                    "target/ripr/workflow/agent-verify.json",
                    seam_id,
                    Some("target/ripr/reports/agent-receipt.json"),
                ),
            ),
        ]
    );
    assert!(manifest.artifacts.iter().any(|artifact| {
        artifact.name == "agent_brief" && artifact.state == AgentWorkflowArtifactState::Present
    }));
    assert!(
        manifest
            .missing_inputs
            .iter()
            .any(|command| { command.step == "before_snapshot" })
    );

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn workflow_manifest_errors_when_brief_does_not_return_seam() -> Result<(), String> {
    let result = build_agent_workflow_manifest(
        Path::new("."),
        Path::new("."),
        &Mode::Draft,
        Path::new("target/ripr/workflow"),
        "missing",
        brief_json(),
    );
    let err = match result {
        Ok(_) => return Err("workflow manifest should reject missing seam".to_string()),
        Err(err) => err,
    };

    assert!(err.contains("was not returned by agent brief"));
    Ok(())
}

/// The artifact `required` flags must claim no more than the active loop
/// mode enforces (docs/LEARNINGS.md, 2026-07-25 false-confidence gates),
/// with the same superseded-artifact rule `ripr agent status` reports: no
/// repair attempt means the legacy artifact loop requires every workflow
/// artifact; a trusted attempt present means the attempt authority
/// supersedes the repository-global projections (docs/REPAIR_ATTEMPT.md,
/// "Durable location" and "Compatibility outputs"), so the manifest must
/// not claim the legacy loop enforces them.
#[test]
fn agent_workflow_artifact_required_flags_follow_the_enforced_loop_mode() -> Result<(), String> {
    let root = unique_workflow_test_dir("required-flags");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let seam_id = "67fc764ba37d77bd";

    // No repair attempt: the legacy loop is active and requires every
    // workflow artifact, and the manifest JSON must carry that flag.
    let manifest = build_agent_workflow_manifest(
        &root,
        &root,
        &Mode::Draft,
        Path::new("target/ripr/workflow"),
        seam_id,
        brief_json(),
    )?;
    assert!(
        manifest.artifacts.iter().all(|artifact| artifact.required),
        "legacy loop must require every workflow artifact"
    );

    // A trusted repair attempt: the superseded projections are not
    // required; only the workflow-only `agent_seam_packets` stays
    // required because the attempt authority does not supersede it.
    run_git(&root, &["init"])?;
    run_git(
        &root,
        &["config", "user.email", "ripr-test@example.invalid"],
    )?;
    run_git(&root, &["config", "user.name", "RIPR Test"])?;
    write_file(&root.join("README.md"), "# test\n")?;
    run_git(&root, &["add", "."])?;
    run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
    prepare_attempt_fixture(&root, seam_id)?;

    let manifest = build_agent_workflow_manifest(
        &root,
        &root,
        &Mode::Draft,
        Path::new("target/ripr/workflow"),
        seam_id,
        brief_json(),
    )?;
    for artifact in &manifest.artifacts {
        assert_eq!(
            artifact.required,
            artifact_required_by_active_loop(&artifact.name, true),
            "repair loop classification for `{}` must match the status rule",
            artifact.name
        );
    }
    let seam_packets = manifest
        .artifacts
        .iter()
        .find(|artifact| artifact.name == "agent_seam_packets")
        .ok_or_else(|| "manifest must report agent_seam_packets".to_string())?;
    assert!(
        seam_packets.required,
        "agent_seam_packets is not superseded by the repair-attempt authority"
    );
    assert!(
        manifest
            .artifacts
            .iter()
            .filter(|artifact| !artifact.required)
            .count()
            == crate::app::agent_status::REPAIR_ATTEMPT_SUPERSEDED_ARTIFACTS.len(),
        "exactly the superseded projections may be marked not required"
    );

    // The machine-readable contract renders the producer's flags.
    let rendered = crate::output::agent_workflow::render_agent_workflow_json(&manifest)?;
    let value: Value =
        serde_json::from_str(&rendered).map_err(|err| format!("parse workflow JSON: {err}"))?;
    for artifact in value["artifacts"]
        .as_array()
        .ok_or_else(|| "workflow JSON must carry an artifacts array".to_string())?
    {
        let name = artifact["name"]
            .as_str()
            .ok_or_else(|| "artifact must carry a name".to_string())?;
        assert_eq!(
            artifact["required"],
            crate::app::agent_status::artifact_required_by_active_loop(name, true),
            "rendered flag for `{name}` must follow the enforced loop mode"
        );
    }

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// Every workflow artifact must carry an explicit classification for the
/// repair-attempt loop mode, so a newly added artifact cannot silently
/// inherit an all-`true` or all-`false` claim.
#[test]
fn agent_workflow_every_artifact_has_a_loop_mode_classification() {
    let paths = AgentWorkflowPaths::new(Path::new("target/ripr/workflow"));
    let artifacts = workflow_artifacts(Path::new("."), &paths, true);
    let mut not_required = artifacts
        .iter()
        .filter(|artifact| !artifact.required)
        .map(|artifact| artifact.name.as_str())
        .collect::<Vec<_>>();
    not_required.sort_unstable();
    let mut expected = crate::app::agent_status::REPAIR_ATTEMPT_SUPERSEDED_ARTIFACTS.to_vec();
    expected.sort_unstable();
    assert_eq!(
        not_required, expected,
        "each workflow artifact needs an explicit active-loop classification"
    );
}

fn run_git(root: &Path, args: &[&str]) -> Result<(), String> {
    crate::testing::fixture_git::fixture_git_ok(root, args)
}

fn write_file(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent).map_err(|err| format!("create parent: {err}"))?;
    }
    std::fs::write(path, text).map_err(|err| format!("write {}: {err}", path.display()))
}

/// Publishes one real repair attempt the way the before phase does, so
/// the manifest reads a trusted attempt directory rather than a synthetic
/// one. Mirrors `agent_status`'s fixture: both surfaces must agree on
/// what the active loop mode is.
fn prepare_attempt_fixture(root: &Path, seam_id: &str) -> Result<(), String> {
    use crate::app::repair_attempt::{
        BeforeArtifactSource, BeginRepairAttemptOptions, begin_repair_attempt_with,
        edit_cage_policy_from_packet, write_edit_cage_baseline,
    };
    let workflow = root.join("target/ripr/workflow");
    std::fs::create_dir_all(&workflow)
        .map_err(|err| format!("create {}: {err}", workflow.display()))?;
    let before = workflow.join("before-workflow-honesty.json");
    let packet = workflow.join("packet-workflow-honesty.json");
    let baseline = workflow.join("baseline-workflow-honesty.json");
    write_file(&before, "{}")?;
    let packet_text = serde_json::json!({
        "seam_id": seam_id,
        "allowed_edit_surface": ["tests/target.rs"],
        "forbidden_files": []
    })
    .to_string();
    write_file(&packet, &packet_text)?;
    let policy = edit_cage_policy_from_packet(&packet_text, seam_id)?;
    write_edit_cage_baseline(root, &baseline, &policy)?;
    begin_repair_attempt_with(BeginRepairAttemptOptions {
        root,
        root_argument: root,
        seam_id,
        sources: &[
            BeforeArtifactSource {
                role: "before_snapshot",
                path: &before,
            },
            BeforeArtifactSource {
                role: "agent_packet",
                path: &packet,
            },
            BeforeArtifactSource {
                role: "edit_cage_baseline",
                path: &baseline,
            },
        ],
        expected_repository_head: None,
        next_command_suffix: None,
        store: None,
    })?;
    Ok(())
}

/// #21103: the brief's typed relation decides whether the named test is only
/// a form to copy; a brief without one claims nothing.
#[test]
fn the_manifest_reads_whether_the_named_test_calls_the_changed_function() -> Result<(), String> {
    for (relation, form_only) in [
        ("", false),
        (r#", "relation_reason": "direct_owner_call""#, false),
        (r#", "relation_reason": "helper_owner_call""#, false),
        (r#", "relation_reason": "assertion_target_affinity""#, true),
        (r#", "relation_reason": "same_test_file""#, true),
    ] {
        let name = r#""name": "applies_discount_above_threshold""#;
        let brief = brief_json().replace(name, &format!("{name}{relation}"));
        let root = unique_workflow_test_dir("imitate");
        let manifest = build_agent_workflow_manifest(
            &root,
            Path::new("."),
            &Mode::Draft,
            Path::new("target/ripr/workflow"),
            "67fc764ba37d77bd",
            &brief,
        )?;
        assert_eq!(manifest.seam.imitate_form_only, form_only, "{relation}");
        assert_eq!(
            manifest.seam.related_test_to_imitate.as_deref(),
            Some("applies_discount_above_threshold")
        );
    }
    Ok(())
}
