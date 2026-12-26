#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use serde_json::Value;
use std::path::{Path, PathBuf};

#[test]
fn report_packet_index_reports_missing_front_panel() -> Result<(), String> {
    let root = temp_root("missing-front-panel")?;
    write(
        &root.join("target/ripr/reports/first-useful-action.md"),
        "Status: pass\n",
    )?;
    write(&root.join("target/ripr/review/comments.md"), "comments\n")?;
    write(
        &root.join("target/ripr/reports/test-oracle-assistant-proof.md"),
        "Status: pass\n",
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));

    assert_eq!(report.status, "warn");
    assert_eq!(report.summary.start_here, None);
    assert_eq!(report.summary.missing_expected, 1);
    assert!(
        render_report_packet_index_markdown(&report)
            .contains("PR review front panel: not_generated")
    );
    Ok(())
}

#[test]
fn report_packet_index_does_not_treat_json_sibling_as_markdown_artifact() -> Result<(), String> {
    let root = temp_root("json-only-front-panel")?;
    write(
        &root.join("target/ripr/reports/first-useful-action.md"),
        "Status: pass\n",
    )?;
    write(
        &root.join("target/ripr/reports/pr-review-front-panel.json"),
        r#"{"status":"pass"}"#,
    )?;

    let report = build_report_packet_index_report(input_for_root(&root));

    assert_eq!(report.status, "warn");
    assert_eq!(report.summary.start_here, None);
    assert_eq!(report.summary.missing_expected, 2);
    assert!(report.missing_expected.iter().any(|missing| {
        missing.id == "pr_review_front_panel" && missing.reason == "not_generated"
    }));
    assert!(report.groups.iter().any(|group| {
        group.entries.iter().any(|entry| {
            entry.id == "pr_review_front_panel" && !entry.available && entry.status == "missing"
        })
    }));
    Ok(())
}

#[test]
fn report_packet_index_preserves_blocked_gate_authority() -> Result<(), String> {
    let root = temp_root("blocked-gate")?;
    write(
        &root.join("target/ripr/reports/pr-review-front-panel.md"),
        "Status: blocked\n",
    )?;
    write(
        &root.join("target/ripr/reports/pr-review-front-panel.json"),
        r#"{"status":"blocked"}"#,
    )?;
    write(
        &root.join("target/ripr/reports/gate-decision.md"),
        "Status: blocked\n",
    )?;
    write(
        &root.join("target/ripr/reports/gate-decision.json"),
        r#"{"decision":"blocked"}"#,
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));

    assert_eq!(report.status, "fail");
    assert_eq!(
        report.summary.gate_authority.as_deref(),
        Some("target/ripr/reports/gate-decision.md")
    );
    assert!(render_report_packet_index_json(&report)?.contains("\"authority\": true"));
    Ok(())
}

#[test]
fn report_packet_index_groups_coverage_grip_as_calibration() -> Result<(), String> {
    let root = temp_root("calibration-artifacts")?;
    write(
        &root.join("target/ripr/reports/pr-review-front-panel.md"),
        "Status: pass\n",
    )?;
    write(
        &root.join("target/ripr/reports/bun-ub-calibration.md"),
        "Status: pass\n",
    )?;
    write(
        &root.join("target/ripr/reports/bun-ub-preview-summary.md"),
        "Status: pass\n",
    )?;
    write(
        &root.join("target/ripr/reports/coverage-grip-frontier.md"),
        "Status: pass\n",
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));
    let rendered: Value = serde_json::from_str(&render_report_packet_index_json(&report)?)
        .map_err(|err| format!("parse rendered index JSON failed: {err}"))?;
    let groups = rendered
        .get("groups")
        .and_then(Value::as_array)
        .ok_or_else(|| "groups missing".to_string())?;
    let calibration = groups
        .iter()
        .find(|group| group.get("group").and_then(Value::as_str) == Some("calibration"));
    let calibration = calibration.ok_or_else(|| "missing calibration group".to_string())?;
    let entries = calibration
        .get("entries")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing calibration entries".to_string())?;
    for expected in [
        "bun_ub_calibration",
        "bun_ub_preview_summary",
        "coverage_grip_frontier",
    ] {
        assert!(
            entries
                .iter()
                .any(|entry| { entry.get("id").and_then(Value::as_str) == Some(expected) }),
            "missing calibration entry {expected}"
        );
    }
    Ok(())
}

fn input_for_root(root: &Path) -> ReportPacketIndexInput {
    ReportPacketIndexInput {
        root: ".".to_string(),
        generated_at: "2026-05-10T12:00:00Z".to_string(),
        reports_dir: root.join("target/ripr/reports"),
        review_dir: root.join("target/ripr/review"),
        receipts_dir: root.join("target/ripr/receipts"),
        workflow_dir: root.join("target/ripr/workflow"),
        agent_dir: root.join("target/ripr/agent"),
        pilot_dir: root.join("target/ripr/pilot"),
        ci_dir: root.join("target/ci"),
    }
}

fn temp_root(name: &str) -> Result<PathBuf, String> {
    let suffix = crate::testing::unique_temp_suffix();
    let root = std::env::temp_dir().join(format!("ripr-report-packet-index-{name}-{suffix}"));
    std::fs::create_dir_all(&root).map_err(|err| {
        format!(
            "create temp report-packet index root {} failed: {err}",
            root.display()
        )
    })?;
    Ok(root)
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("create {} failed: {err}", parent.display()))?;
    }
    std::fs::write(path, text).map_err(|err| format!("write {} failed: {err}", path.display()))
}

// ── gate_status variants ─────────────────────────────────────────────────

#[test]
fn gate_status_blocked_returns_blocked() -> Result<(), String> {
    assert_eq!(gate_status("blocked"), "blocked");
    Ok(())
}

#[test]
fn gate_status_config_error_and_fail_and_failure_return_fail() -> Result<(), String> {
    assert_eq!(gate_status("config_error"), "fail");
    assert_eq!(gate_status("fail"), "fail");
    assert_eq!(gate_status("failure"), "fail");
    Ok(())
}

#[test]
fn gate_status_acknowledged_suppressed_warn_incomplete() -> Result<(), String> {
    assert_eq!(gate_status("acknowledged"), "acknowledged");
    assert_eq!(gate_status("suppressed"), "suppressed");
    assert_eq!(gate_status("warn"), "warn");
    assert_eq!(gate_status("incomplete"), "incomplete");
    Ok(())
}

#[test]
fn gate_status_pass_returns_pass() -> Result<(), String> {
    assert_eq!(gate_status("pass"), "pass");
    Ok(())
}

#[test]
fn gate_status_advisory_returns_warn() -> Result<(), String> {
    assert_eq!(gate_status("advisory"), "warn");
    Ok(())
}

#[test]
fn gate_status_unknown_fails_closed_to_incomplete() -> Result<(), String> {
    assert_eq!(gate_status("anything_else"), "incomplete");
    Ok(())
}

// ── front_panel_status variants ──────────────────────────────────────────

#[test]
fn front_panel_status_blocked_returns_blocked() -> Result<(), String> {
    assert_eq!(front_panel_status("blocked"), "blocked");
    Ok(())
}

#[test]
fn front_panel_status_fail_and_config_error_return_fail() -> Result<(), String> {
    assert_eq!(front_panel_status("fail"), "fail");
    assert_eq!(front_panel_status("config_error"), "fail");
    Ok(())
}

#[test]
fn front_panel_status_warn_and_incomplete() -> Result<(), String> {
    assert_eq!(front_panel_status("warn"), "warn");
    assert_eq!(front_panel_status("incomplete"), "incomplete");
    Ok(())
}

#[test]
fn front_panel_status_pass_returns_available() -> Result<(), String> {
    assert_eq!(front_panel_status("pass"), "available");
    Ok(())
}

#[test]
fn front_panel_status_advisory_returns_warn() -> Result<(), String> {
    assert_eq!(front_panel_status("advisory"), "warn");
    Ok(())
}

#[test]
fn front_panel_status_acknowledged_returns_acknowledged() -> Result<(), String> {
    assert_eq!(front_panel_status("acknowledged"), "acknowledged");
    Ok(())
}

#[test]
fn front_panel_status_unknown_fails_closed_to_incomplete() -> Result<(), String> {
    assert_eq!(front_panel_status("ok"), "incomplete");
    Ok(())
}

// ── read_json_status: decision vs status field ───────────────────────────

#[test]
fn read_json_status_reads_decision_field_first() -> Result<(), String> {
    let root = temp_root("json-decision")?;
    let path = root.join("target/ripr/reports/gate-decision.json");
    write(&path, r#"{"decision":"blocked"}"#)?;
    let spec = ArtifactSpec {
        id: "gate_decision",
        label: "Gate decision",
        group: "policy_gates",
        kind: "markdown",
        path: root.join("target/ripr/reports/gate-decision.md"),
        json_path: Some(path),
        required: false,
        authority: true,
        description: "desc",
        default_status: "pass",
        next_command: None,
    };
    let status = read_json_status(&spec);
    let Some(s) = status else {
        return Err("expected Some status from read_json_status".to_string());
    };
    assert_eq!(s, "blocked");
    Ok(())
}

#[test]
fn read_json_status_falls_back_to_status_field() -> Result<(), String> {
    let root = temp_root("json-status-field")?;
    let path = root.join("target/ripr/reports/front-panel.json");
    write(&path, r#"{"status":"warn"}"#)?;
    let spec = ArtifactSpec {
        id: "pr_review_front_panel",
        label: "PR review front panel",
        group: "start_here",
        kind: "markdown",
        path: root.join("target/ripr/reports/pr-review-front-panel.md"),
        json_path: Some(path),
        required: true,
        authority: false,
        description: "desc",
        default_status: "available",
        next_command: None,
    };
    let status = read_json_status(&spec);
    let Some(s) = status else {
        return Err("expected Some status from status field".to_string());
    };
    assert_eq!(s, "warn");
    Ok(())
}

#[test]
fn read_json_status_returns_none_for_missing_file() -> Result<(), String> {
    let root = temp_root("json-missing")?;
    let spec = ArtifactSpec {
        id: "gate_decision",
        label: "Gate decision",
        group: "policy_gates",
        kind: "markdown",
        path: root.join("target/ripr/reports/gate-decision.md"),
        json_path: Some(root.join("target/ripr/reports/nonexistent.json")),
        required: false,
        authority: true,
        description: "desc",
        default_status: "pass",
        next_command: None,
    };
    assert_eq!(read_json_status(&spec), None);
    Ok(())
}

#[test]
fn read_json_status_returns_none_when_no_json_path() -> Result<(), String> {
    let root = temp_root("json-no-path")?;
    let spec = ArtifactSpec {
        id: "pr_summary",
        label: "PR summary",
        group: "validation_receipts",
        kind: "markdown",
        path: root.join("target/ripr/reports/pr-summary.md"),
        json_path: None,
        required: false,
        authority: false,
        description: "desc",
        default_status: "available",
        next_command: None,
    };
    assert_eq!(read_json_status(&spec), None);
    Ok(())
}

// ── read_markdown_status ────────────────────────────────────────────────

#[test]
fn read_markdown_status_parses_status_line() -> Result<(), String> {
    let root = temp_root("md-status")?;
    let path = root.join("target/ripr/reports/check-pr.md");
    write(&path, "# Check PR\n\nStatus: pass\n\nSome other text\n")?;
    let status = read_markdown_status(&path);
    let Some(s) = status else {
        return Err("expected Some status from markdown".to_string());
    };
    assert_eq!(s, "pass");
    Ok(())
}

#[test]
fn read_markdown_status_maps_fail_through_gate_status() -> Result<(), String> {
    let root = temp_root("md-status-fail")?;
    let path = root.join("target/ripr/reports/check-pr.md");
    write(&path, "Status: fail\n")?;
    let status = read_markdown_status(&path);
    let Some(s) = status else {
        return Err("expected Some from fail markdown".to_string());
    };
    assert_eq!(s, "fail");
    Ok(())
}

#[test]
fn read_markdown_status_returns_none_for_missing_file() -> Result<(), String> {
    let root = temp_root("md-missing")?;
    let path = root.join("target/ripr/reports/nonexistent.md");
    assert_eq!(read_markdown_status(&path), None);
    Ok(())
}

#[test]
fn read_markdown_status_returns_none_when_no_status_line() -> Result<(), String> {
    let root = temp_root("md-no-status")?;
    let path = root.join("target/ripr/reports/check-pr.md");
    write(&path, "# Check PR\n\nNo status line here.\n")?;
    assert_eq!(read_markdown_status(&path), None);
    Ok(())
}

// ── status_for_spec check_pr path ────────────────────────────────────────

#[test]
fn status_for_spec_check_pr_reads_markdown() -> Result<(), String> {
    let root = temp_root("check-pr-status")?;
    let md_path = root.join("target/ripr/reports/check-pr.md");
    write(&md_path, "Status: pass\n")?;
    let spec = ArtifactSpec {
        id: "check_pr",
        label: "Check PR",
        group: "validation_receipts",
        kind: "markdown",
        path: md_path,
        json_path: None,
        required: false,
        authority: false,
        description: "desc",
        default_status: "pass",
        next_command: Some("cargo xtask check-pr".to_string()),
    };
    assert_eq!(status_for_spec(&spec), "pass");
    Ok(())
}

#[test]
fn status_for_spec_check_pr_falls_back_to_default() -> Result<(), String> {
    let root = temp_root("check-pr-default")?;
    let spec = ArtifactSpec {
        id: "check_pr",
        label: "Check PR",
        group: "validation_receipts",
        kind: "markdown",
        path: root.join("nonexistent.md"),
        json_path: None,
        required: false,
        authority: false,
        description: "desc",
        default_status: "pass",
        next_command: None,
    };
    assert_eq!(status_for_spec(&spec), "pass");
    Ok(())
}

#[test]
fn status_for_spec_gate_decision_falls_back_to_default() -> Result<(), String> {
    let root = temp_root("gate-default")?;
    // Mirrors the production gate_decision spec: the default is
    // "incomplete" so a missing/unreadable sidecar fails closed instead
    // of claiming a pass.
    let spec = ArtifactSpec {
        id: "gate_decision",
        label: "Gate decision",
        group: "policy_gates",
        kind: "markdown",
        path: root.join("nonexistent.md"),
        json_path: Some(root.join("nonexistent.json")),
        required: false,
        authority: true,
        description: "desc",
        default_status: "incomplete",
        next_command: None,
    };
    assert_eq!(status_for_spec(&spec), "incomplete");
    Ok(())
}

#[test]
fn status_for_spec_other_id_returns_default_status() -> Result<(), String> {
    let root = temp_root("spec-default")?;
    let spec = ArtifactSpec {
        id: "sarif",
        label: "SARIF output",
        group: "sarif_badges",
        kind: "json",
        path: root.join("ripr.sarif.json"),
        json_path: Some(root.join("ripr.sarif.json")),
        required: false,
        authority: false,
        description: "desc",
        default_status: "available",
        next_command: None,
    };
    assert_eq!(status_for_spec(&spec), "available");
    Ok(())
}

// ── grouping authority and the Start here block ──────────────────────────

/// Every artifact declares its group on its own [`ArtifactSpec`], and that
/// declaration is the only grouping authority.
///
/// A second id-to-group table used to decide this, and it had no arm for
/// `first_pr_start_here`, so the canonical first-screen packet fell through
/// to `local_context` against `docs/OUTPUT_SCHEMA.md`. This asserts the
/// declared group reaches the rendered report, not that a lookup table
/// agrees with a copy of itself.
#[test]
fn declared_group_decides_where_an_artifact_is_filed() -> Result<(), String> {
    let root = temp_root("declared-group")?;
    let input = input_for_root(&root);
    let specs = artifact_specs(&input);

    // `GROUP_ORDER` itself, not a copy of it: `group_entries` renders those
    // groups and nothing else, so a declared group missing from that list
    // would drop its artifacts from the index and from `summary.entries`.
    for spec in &specs {
        if !GROUP_ORDER.contains(&spec.group) {
            let _ = std::fs::remove_dir_all(&root);
            return Err(format!(
                "artifact {:?} declares group {:?}, which no group section renders",
                spec.id, spec.group
            ));
        }
    }

    let mut failures: Vec<String> = Vec::new();
    match specs.iter().find(|spec| spec.id == "first_pr_start_here") {
        Some(spec) if spec.group == START_HERE_GROUP => {}
        Some(spec) => failures.push(format!(
            "first_pr_start_here declares group {:?}, want {START_HERE_GROUP:?}",
            spec.group
        )),
        None => failures.push("first_pr_start_here is not an indexed artifact".to_string()),
    }

    // The declaration has to reach the rendered report, not just sit on the
    // spec, so generate the packet and read back where the entry was filed.
    write(&input.reports_dir.join("start-here.md"), "# start here\n")?;
    write(&input.reports_dir.join("start-here.json"), "{}\n")?;
    let report = build_report_packet_index_report(input_for_root(&root));
    let filed_under = report
        .groups
        .iter()
        .find(|group| {
            group
                .entries
                .iter()
                .any(|entry| entry.id == "first_pr_start_here")
        })
        .map(|group| group.group.clone());
    if filed_under.as_deref() != Some(START_HERE_GROUP) {
        failures.push(format!(
            "generated index files first_pr_start_here under {filed_under:?}, want {START_HERE_GROUP:?}"
        ));
    }

    let _ = std::fs::remove_dir_all(&root);
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

/// The rendered Markdown carries exactly one `Start here:` heading, and it
/// names each first-screen artifact with that artifact's own label.
///
/// Both halves matter. The heading used to appear twice, once from the
/// hoisted block and once from the group section, naming different files.
/// The hoisted line also hardcoded `PR review front panel` whatever path it
/// printed, so with a first-PR packet present it labelled `start-here.md`
/// as the front panel.
#[test]
fn markdown_has_one_start_here_block_naming_each_first_screen() -> Result<(), String> {
    let root = temp_root("one-start-here")?;
    let input = input_for_root(&root);
    write(&input.reports_dir.join("start-here.md"), "# start here\n")?;
    write(&input.reports_dir.join("start-here.json"), "{}\n")?;
    write(
        &input.reports_dir.join("pr-review-front-panel.md"),
        "# front panel\n",
    )?;
    write(
        &input.reports_dir.join("pr-review-front-panel.json"),
        "{}\n",
    )?;

    let report = build_report_packet_index_report(input);
    let markdown = render_report_packet_index_markdown(&report);
    let _ = std::fs::remove_dir_all(&root);

    let mut failures: Vec<String> = Vec::new();
    let headings = markdown
        .lines()
        .filter(|line| line.trim_end() == "Start here:")
        .count();
    if headings != 1 {
        failures.push(format!("{headings} `Start here:` headings, want 1"));
    }
    for expected in [
        "- First PR start here: target/ripr/reports/start-here.md",
        "- PR review front panel: target/ripr/reports/pr-review-front-panel.md",
    ] {
        if !markdown.contains(expected) {
            failures.push(format!("missing line {expected:?}"));
        }
    }
    if markdown.contains("- PR review front panel: target/ripr/reports/start-here.md") {
        failures.push("start-here.md is still labelled as the PR review front panel".to_string());
    }
    if markdown.contains("Local context:") {
        failures.push("a first-screen artifact is still filed under Local context".to_string());
    }

    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

/// A hoisted first-screen artifact keeps the `missing` state and the
/// regeneration command it would have carried inside its group, so
/// suppressing the group section loses nothing.
///
/// The front panel is pushed as a missing expected surface once any review
/// story artifact exists, so this is the reachable missing case; the
/// first-PR packet is never pushed as missing and has no entry when absent.
#[test]
fn a_hoisted_first_screen_keeps_its_regeneration_command() -> Result<(), String> {
    let root = temp_root("hoisted-missing")?;
    let input = input_for_root(&root);
    write(&input.reports_dir.join("start-here.md"), "# start here\n")?;
    write(&input.reports_dir.join("start-here.json"), "{}\n")?;
    write(&input.review_dir.join("comments.md"), "# comments\n")?;
    write(&input.review_dir.join("comments.json"), "{}\n")?;

    let report = build_report_packet_index_report(input);
    let markdown = render_report_packet_index_markdown(&report);
    let _ = std::fs::remove_dir_all(&root);

    let mut failures: Vec<String> = Vec::new();
    let headings = markdown
        .lines()
        .filter(|line| line.trim_end() == "Start here:")
        .count();
    if headings != 1 {
        failures.push(format!("{headings} `Start here:` headings, want 1"));
    }
    if !markdown.contains("- PR review front panel: missing") {
        failures.push("the missing front panel is not reported".to_string());
    }
    if !markdown.contains("  - next: `ripr pr-review front-panel") {
        failures.push("the missing front panel lost its next command".to_string());
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

/// When nothing was hoisted, the first-screen group still renders, so a
/// missing artifact's regeneration command stays in the listing.
#[test]
fn the_first_screen_group_survives_when_nothing_is_hoisted() -> Result<(), String> {
    let root = temp_root("nothing-hoisted")?;
    let input = input_for_root(&root);
    write(&input.review_dir.join("comments.md"), "# comments\n")?;
    write(&input.review_dir.join("comments.json"), "{}\n")?;

    let report = build_report_packet_index_report(input);
    let markdown = render_report_packet_index_markdown(&report);
    let _ = std::fs::remove_dir_all(&root);

    let mut failures: Vec<String> = Vec::new();
    if report.summary.start_here.is_some() {
        failures.push("this case was meant to hoist nothing".to_string());
    }
    if !markdown.contains("Start here:\n- PR review front panel: missing") {
        failures.push("the first-screen group did not render".to_string());
    }
    if !markdown.contains("  - next: `ripr pr-review front-panel") {
        failures.push("the missing front panel lost its next command".to_string());
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

// ── group_label and group_summary: all variants ──────────────────────────

#[test]
fn group_label_covers_all_known_groups() -> Result<(), String> {
    let cases: &[(&str, &str)] = &[
        ("start_here", "Start here"),
        ("pr_review_story", "PR review story"),
        ("repair_agent_handoff", "Repair and agent handoff"),
        ("evidence_movement", "Evidence movement"),
        ("policy_gates", "Policy and gates"),
        ("calibration", "Calibration"),
        ("validation_receipts", "Validation receipts"),
        ("sarif_badges", "SARIF and badges"),
        ("local_context", "Local context"),
        ("unknown", "Local context"),
    ];
    for (group, expected) in cases {
        let actual = group_label(group);
        if actual != *expected {
            return Err(format!(
                "group_label({group:?}) = {actual:?}, want {expected:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn group_summary_covers_all_known_groups() -> Result<(), String> {
    let cases: &[(&str, &str)] = &[
        ("start_here", "Reviewer-first PR story."),
        ("pr_review_story", "Guidance and first useful action."),
        ("repair_agent_handoff", "Proof, health, and repair routing."),
        ("evidence_movement", "Debt delta and PR movement."),
        ("policy_gates", "Configured pass/fail authority."),
        ("calibration", "Recommendation and coverage/grip context."),
        (
            "validation_receipts",
            "Receipts and local readiness reports.",
        ),
        ("sarif_badges", "Code scanning and badge surfaces."),
        ("local_context", "Repo-local context."),
        ("unknown", "Repo-local context."),
    ];
    for (group, expected) in cases {
        let actual = group_summary(group);
        if actual != *expected {
            return Err(format!(
                "group_summary({group:?}) = {actual:?}, want {expected:?}"
            ));
        }
    }
    Ok(())
}

// ── display_path: target/ci/ marker ─────────────────────────────────────

#[test]
fn display_path_strips_ci_prefix() -> Result<(), String> {
    let path = PathBuf::from("/some/absolute/path/target/ci/reports/foo.json");
    assert_eq!(display_path(&path), "target/ci/reports/foo.json");
    Ok(())
}

#[test]
fn display_path_strips_ripr_prefix() -> Result<(), String> {
    let path = PathBuf::from("/project/target/ripr/reports/index.json");
    assert_eq!(display_path(&path), "target/ripr/reports/index.json");
    Ok(())
}

#[test]
fn display_path_returns_normalized_when_no_marker() -> Result<(), String> {
    let path = PathBuf::from("/absolute/other/path/foo.json");
    assert_eq!(display_path(&path), "/absolute/other/path/foo.json");
    Ok(())
}

// ── entry_from_spec: available vs not-available (next_command) ───────────

#[test]
fn entry_from_spec_available_clears_next_command() -> Result<(), String> {
    let root = temp_root("entry-available")?;
    let spec = ArtifactSpec {
        id: "agent_receipt",
        label: "Agent receipt",
        group: "validation_receipts",
        kind: "json",
        path: root.join("agent-receipt.json"),
        json_path: Some(root.join("agent-receipt.json")),
        required: false,
        authority: false,
        description: "desc",
        default_status: "available",
        next_command: Some("ripr agent receipt --out agent-receipt.json".to_string()),
    };
    let entry = entry_from_spec(&spec, true, "available".to_string());
    assert_eq!(entry.next_command, None);
    assert!(entry.available);
    Ok(())
}

#[test]
fn entry_from_spec_not_available_preserves_next_command() -> Result<(), String> {
    let root = temp_root("entry-missing")?;
    let spec = ArtifactSpec {
        id: "agent_receipt",
        label: "Agent receipt",
        group: "validation_receipts",
        kind: "json",
        path: root.join("agent-receipt.json"),
        json_path: Some(root.join("agent-receipt.json")),
        required: false,
        authority: false,
        description: "desc",
        default_status: "available",
        next_command: Some("ripr agent receipt --out agent-receipt.json".to_string()),
    };
    let entry = entry_from_spec(&spec, false, "missing".to_string());
    let Some(cmd) = &entry.next_command else {
        return Err("expected next_command to be Some when not available".to_string());
    };
    assert_eq!(cmd, "ripr agent receipt --out agent-receipt.json");
    assert!(!entry.available);
    Ok(())
}

/// #4000: an index built for `--root "my repo"` named the repository in
/// its `root` field but printed `--root .` in every regeneration command,
/// so a pasted command analyzed the current directory instead.
#[test]
fn regeneration_commands_name_the_indexed_root() -> Result<(), String> {
    let root = temp_root("named-root")?;
    write(&root.join("target/ripr/review/comments.md"), "content\n")?;
    let mut input = input_for_root(&root);
    input.root = "my repo".to_string();
    let review_dir = input.review_dir.clone();
    let report = build_report_packet_index_report(input);
    let commands = report
        .missing_expected
        .iter()
        .filter_map(|missing| missing.next_command.clone())
        .collect::<Vec<_>>();
    let repo = format!("--root {}", shell_arg(&bound_root("my repo")));
    let guidance = shell_arg(&root_path_display(&bound_root_path(
        &review_dir.join("comments.json"),
    )));
    for prefix in ["ripr pr-review front-panel ", "ripr assistant-loop proof "] {
        let Some(command) = commands.iter().find(|command| command.starts_with(prefix)) else {
            return Err(format!("no `{prefix}` regeneration command: {commands:?}"));
        };
        assert!(
            command.starts_with(&format!("{prefix}{repo} ")),
            "must regenerate at the indexed root: {command}"
        );
        // The artifact paths name the directories the index read,
        // whatever `--root` they are resolved against.
        assert!(
            command.contains(&format!("--pr-guidance {guidance} ")),
            "artifact paths must name the indexed directory: {command}"
        );
        assert!(
            !command.contains("--root .") && !command.contains(" target/"),
            "no relative root or artifact path may remain: {command}"
        );
    }
    Ok(())
}

/// #4000: a bound root may hold a backtick, which `shell_arg` keeps
/// inside its quotes. The Markdown line must still carry the whole
/// command in one code span, or copying it drops part of the root.
#[test]
fn markdown_next_command_keeps_a_backtick_root_in_one_code_span() -> Result<(), String> {
    let root = temp_root("backtick-root")?;
    write(&root.join("target/ripr/review/comments.md"), "content\n")?;
    let mut input = input_for_root(&root);
    input.root = "my`repo".to_string();
    let report = build_report_packet_index_report(input);
    let markdown = render_report_packet_index_markdown(&report);
    let mut checked = 0;
    for missing in &report.missing_expected {
        let Some(command) = &missing.next_command else {
            continue;
        };
        assert!(
            command.contains('`'),
            "root must reach the command: {command}"
        );
        let Some(span) = markdown.lines().find_map(|line| {
            let (_, span) = line.split_once(": ")?;
            (crate::output::markdown::code_span_content(span).as_deref() == Some(command))
                .then_some(span)
        }) else {
            return Err(format!(
                "no line holds `{command}` as one code span:\n{markdown}"
            ));
        };
        assert!(
            span.starts_with("``"),
            "fence must outrun the root's backtick: {span}"
        );
        checked += 1;
    }
    assert!(checked > 0, "fixture must yield regeneration commands");
    Ok(())
}

/// #4000: `ripr first-pr` resolves its inputs and `--output-dir` against
/// `--root`, and an explicit `--reports-dir` must be named, not the
/// default `target/ripr/reports`.
#[test]
fn regeneration_commands_follow_the_indexed_directories() {
    let template = "ripr first-pr --root . --gap-ledger target/ripr/reports/g.json --output-dir target/ripr/reports";
    let defaults = ReportPacketIndexInput {
        root: ".".to_string(),
        generated_at: String::new(),
        reports_dir: PathBuf::from("target/ripr/reports"),
        review_dir: PathBuf::from("target/ripr/review"),
        receipts_dir: PathBuf::from("target/ripr/receipts"),
        workflow_dir: PathBuf::from("target/ripr/workflow"),
        agent_dir: PathBuf::from("target/ripr/agent"),
        pilot_dir: PathBuf::from("target/ripr/pilot"),
        ci_dir: PathBuf::from("target/ci"),
    };
    // The default packet keeps its portable templates byte-identical.
    assert_eq!(command_at_root(template, &defaults), template);
    assert_eq!(
        command_at_root("ripr agent status --root .", &defaults),
        "ripr agent status --root ."
    );

    let sub = ReportPacketIndexInput {
        root: "sub".to_string(),
        ..defaults.clone()
    };
    let out_dir = root_path_display(&bound_root_path(Path::new("target/ripr/reports")));
    assert!(Path::new(&out_dir).is_absolute(), "{out_dir}");
    let bound = command_at_root(template, &sub);
    assert!(
        bound.starts_with(&format!(
            "ripr first-pr --root {} ",
            shell_arg(&bound_root("sub"))
        )) && bound.ends_with(&format!("--output-dir {}", shell_arg(&out_dir))),
        "{bound}"
    );

    let explicit = ReportPacketIndexInput {
        reports_dir: PathBuf::from("/packet/reports"),
        ..defaults.clone()
    };
    assert_eq!(
        command_at_root(template, &explicit),
        "ripr first-pr --root . --gap-ledger /packet/reports/g.json --output-dir /packet/reports"
    );
    // A `--root` that merely starts with `.` is not the placeholder, and a
    // path that only shares a prefix is not an artifact directory.
    assert_eq!(
        command_at_root("ripr x --root ./sub --out target/ripr/reportsx", &sub),
        "ripr x --root ./sub --out target/ripr/reportsx"
    );
}

// ── missing_expected_surfaces: various combos ────────────────────────────

#[test]
fn missing_expected_no_review_story_means_no_missing() -> Result<(), String> {
    let root = temp_root("missing-no-review")?;
    // Only sarif/badge artifacts present — no review story artifacts
    write(&root.join("target/ripr/reports/ripr.sarif.json"), "{}")?;
    let report = build_report_packet_index_report(input_for_root(&root));
    assert_eq!(report.summary.missing_expected, 0);
    Ok(())
}

#[test]
fn missing_expected_first_useful_action_triggers_assistant_proof_missing() -> Result<(), String> {
    let root = temp_root("missing-assistant-proof")?;
    // first_useful_action present but no assistant_proof
    write(
        &root.join("target/ripr/reports/first-useful-action.md"),
        "content\n",
    )?;
    let input = input_for_root(&root);
    // The command names the directories this index read (#4000).
    let proof_command = command_at_root(ASSISTANT_PROOF_COMMAND, &input);
    let report = build_report_packet_index_report(input);
    let has_assistant_proof_missing = report
        .missing_expected
        .iter()
        .any(|m| m.id == "assistant_proof");
    assert!(
        has_assistant_proof_missing,
        "expected assistant_proof in missing_expected"
    );

    // #3906 (F60-2b): the printed regeneration command carries the
    // explicit inputs the proof requires (a bare `--out` form exits 2),
    // and says it waits on the repair's receipt.
    let markdown = render_report_packet_index_markdown(&report);
    let labelled = format!(
        "  - next, after the repair's after phase writes the agent receipt: `{proof_command}`\n"
    );
    assert_eq!(markdown.matches(labelled.as_str()).count(), 2, "{markdown}");
    assert!(
        !markdown.contains("  - next: `ripr assistant-loop proof"),
        "{markdown}"
    );
    for input in [
        "--pr-guidance ",
        "--agent-packet ",
        "--before ",
        "--after ",
        "--receipt ",
    ] {
        assert!(ASSISTANT_PROOF_COMMAND.contains(input), "{input}");
    }
    Ok(())
}

#[test]
fn missing_expected_assistant_proof_and_health_trigger_agent_receipt_and_check_pr()
-> Result<(), String> {
    let root = temp_root("missing-agent-receipt")?;
    // assistant_proof + assistant_loop_health present but no agent_receipt or check_pr
    write(
        &root.join("target/ripr/reports/test-oracle-assistant-proof.md"),
        "content\n",
    )?;
    write(
        &root.join("target/ripr/reports/assistant-loop-health.md"),
        "content\n",
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));
    let has_agent_receipt = report
        .missing_expected
        .iter()
        .any(|m| m.id == "agent_receipt");
    let has_check_pr = report.missing_expected.iter().any(|m| m.id == "check_pr");
    assert!(
        has_agent_receipt,
        "expected agent_receipt in missing_expected"
    );
    assert!(has_check_pr, "expected check_pr in missing_expected");
    Ok(())
}

#[test]
fn missing_expected_with_agent_receipt_suppresses_agent_receipt_missing() -> Result<(), String> {
    let root = temp_root("agent-receipt-present")?;
    write(
        &root.join("target/ripr/reports/test-oracle-assistant-proof.md"),
        "content\n",
    )?;
    write(
        &root.join("target/ripr/reports/assistant-loop-health.md"),
        "content\n",
    )?;
    write(
        &root.join("target/ripr/reports/agent-receipt.json"),
        r#"{"status":"available"}"#,
    )?;
    write(
        &root.join("target/ripr/reports/check-pr.md"),
        "Status: pass\n",
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));
    let has_agent_receipt = report
        .missing_expected
        .iter()
        .any(|m| m.id == "agent_receipt");
    assert!(
        !has_agent_receipt,
        "agent_receipt should not appear in missing when present"
    );
    Ok(())
}

// ── build_report overall status variants ─────────────────────────────────

#[test]
fn build_report_status_incomplete_when_no_artifacts() -> Result<(), String> {
    let root = temp_root("status-incomplete")?;
    let report = build_report_packet_index_report(input_for_root(&root));
    assert_eq!(report.status, "incomplete");
    Ok(())
}

#[test]
fn build_report_status_pass_when_all_available_no_issues() -> Result<(), String> {
    let root = temp_root("status-pass")?;
    write(
        &root.join("target/ripr/reports/pr-review-front-panel.md"),
        "content\n",
    )?;
    write(
        &root.join("target/ripr/reports/pr-review-front-panel.json"),
        r#"{"status":"pass"}"#,
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));
    assert_eq!(report.status, "pass");
    Ok(())
}

#[test]
fn stale_first_action_remains_available_and_warns_without_owning_the_gate() -> Result<(), String> {
    let root = temp_root("stale-first-action")?;
    let reports = root.join("target/ripr/reports");
    for name in [
        "pr-review-front-panel",
        "first-useful-action",
        "test-oracle-assistant-proof",
    ] {
        write(&reports.join(format!("{name}.md")), "Report\n")?;
    }
    write(
        &reports.join("pr-review-front-panel.json"),
        r#"{"status":"pass"}"#,
    )?;
    let first_action = reports.join("first-useful-action.json");
    for (input, expected_entry, expected_packet) in [
        (None, "available", "pass"),
        (Some("incomplete JSON"), "available", "pass"),
        (
            Some(r#"{"status":"actionable","decision":"stale"}"#),
            "available",
            "pass",
        ),
        (
            Some(r#"{"status":"stale","decision":"pass"}"#),
            "stale",
            "warn",
        ),
    ] {
        if let Some(input) = input {
            write(&first_action, input)?;
        }
        let report = build_report_packet_index_report(input_for_root(&root));
        let entry = report
            .groups
            .iter()
            .flat_map(|group| &group.entries)
            .find(|entry| entry.id == "first_useful_action")
            .ok_or("first action missing from packet")?;
        let markdown = render_report_packet_index_markdown(&report);
        if entry.status != expected_entry
            || !entry.available
            || entry.authority
            || report.status != expected_packet
            || report.summary.gate_authority.is_some()
            || markdown.contains("First useful action: stale (") != (expected_entry == "stale")
        {
            return Err(format!(
                "unexpected first-action projection: {} / {}\n{markdown}",
                entry.status, report.status
            ));
        }
    }
    write(&reports.join("gate-decision.md"), "Gate decision\n")?;
    write(
        &reports.join("gate-decision.json"),
        r#"{"decision":"blocked"}"#,
    )?;
    let blocked = build_report_packet_index_report(input_for_root(&root));
    if blocked.status != "fail" || blocked.summary.gate_authority.is_none() {
        return Err("a stale first action masked the blocked gate".to_string());
    }
    Ok(())
}

#[test]
fn build_report_status_fail_when_gate_is_failed() -> Result<(), String> {
    let root = temp_root("status-fail")?;
    write(
        &root.join("target/ripr/reports/gate-decision.md"),
        "content\n",
    )?;
    write(
        &root.join("target/ripr/reports/gate-decision.json"),
        r#"{"decision":"fail"}"#,
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));
    assert_eq!(report.status, "fail");
    Ok(())
}

#[test]
fn build_report_warns_when_artifact_has_warn_status() -> Result<(), String> {
    let root = temp_root("status-warn-entry")?;
    write(
        &root.join("target/ripr/reports/pr-review-front-panel.md"),
        "content\n",
    )?;
    write(
        &root.join("target/ripr/reports/pr-review-front-panel.json"),
        r#"{"status":"warn"}"#,
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));
    assert_eq!(report.status, "warn");
    Ok(())
}

// ── markdown rendering: start_here with gate_authority ───────────────────

#[test]
fn markdown_renders_start_here_with_gate_authority() -> Result<(), String> {
    let root = temp_root("md-start-gate")?;
    write(
        &root.join("target/ripr/reports/pr-review-front-panel.md"),
        "content\n",
    )?;
    write(
        &root.join("target/ripr/reports/pr-review-front-panel.json"),
        r#"{"status":"pass"}"#,
    )?;
    write(
        &root.join("target/ripr/reports/gate-decision.md"),
        "content\n",
    )?;
    write(
        &root.join("target/ripr/reports/gate-decision.json"),
        r#"{"decision":"pass"}"#,
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));
    let md = render_report_packet_index_markdown(&report);
    assert!(
        md.contains("Gate authority:"),
        "expected gate authority line in markdown: {md}"
    );
    assert!(
        md.contains("Start here:"),
        "expected start here in markdown: {md}"
    );
    Ok(())
}

#[test]
fn markdown_renders_authority_note_for_gate_entry() -> Result<(), String> {
    let root = temp_root("md-authority-note")?;
    write(
        &root.join("target/ripr/reports/gate-decision.md"),
        "content\n",
    )?;
    write(
        &root.join("target/ripr/reports/gate-decision.json"),
        r#"{"decision":"pass"}"#,
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));
    let md = render_report_packet_index_markdown(&report);
    assert!(
        md.contains("authority: gate decision controls"),
        "expected authority note in markdown: {md}"
    );
    Ok(())
}

#[test]
fn markdown_renders_next_command_for_missing_entry() -> Result<(), String> {
    let root = temp_root("md-next-cmd")?;
    // Make front_useful_action present but not pr_review_front_panel (triggers warning)
    write(
        &root.join("target/ripr/reports/first-useful-action.md"),
        "content\n",
    )?;
    write(
        &root.join("target/ripr/reports/review/comments.md"),
        "comments\n",
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));
    let md = render_report_packet_index_markdown(&report);
    // The missing entry for pr_review_front_panel should show a next: command
    assert!(
        md.contains("next: `ripr pr-review"),
        "expected next command hint in markdown: {md}"
    );
    Ok(())
}

#[test]
fn markdown_renders_missing_expected_section() -> Result<(), String> {
    let root = temp_root("md-missing-expected")?;
    write(
        &root.join("target/ripr/reports/first-useful-action.md"),
        "content\n",
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));
    let md = render_report_packet_index_markdown(&report);
    assert!(
        md.contains("Missing expected:"),
        "expected Missing expected section in markdown: {md}"
    );
    Ok(())
}

// ── JSON render includes schema metadata ─────────────────────────────────

#[test]
fn json_render_includes_schema_version_and_kind() -> Result<(), String> {
    let root = temp_root("json-schema")?;
    write(
        &root.join("target/ripr/reports/pr-review-front-panel.md"),
        "content\n",
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));
    let json = render_report_packet_index_json(&report)?;
    let value: Value =
        serde_json::from_str(&json).map_err(|err| format!("parse json failed: {err}"))?;
    let schema_version = value
        .get("schema_version")
        .and_then(Value::as_str)
        .ok_or_else(|| "schema_version missing".to_string())?;
    assert_eq!(schema_version, "0.1");
    let kind = value
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| "kind missing".to_string())?;
    assert_eq!(kind, "report_packet_index");
    Ok(())
}

// ── artifact_available: primary artifact only ────────────────────────────

#[test]
fn artifact_available_ignores_json_sibling_for_markdown_spec() -> Result<(), String> {
    let root = temp_root("avail-json-sibling")?;
    let json_path = root.join("target/ripr/reports/front-panel.json");
    write(&json_path, r#"{"status":"pass"}"#)?;
    let spec = ArtifactSpec {
        id: "pr_review_front_panel",
        label: "PR review front panel",
        group: "start_here",
        kind: "markdown",
        path: root.join("target/ripr/reports/nonexistent.md"),
        json_path: Some(json_path),
        required: true,
        authority: false,
        description: "desc",
        default_status: "available",
        next_command: None,
    };
    assert!(!artifact_available(&spec));
    Ok(())
}

#[test]
fn artifact_available_false_when_neither_path_exists() -> Result<(), String> {
    let root = temp_root("avail-none")?;
    let spec = ArtifactSpec {
        id: "pr_review_front_panel",
        label: "PR review front panel",
        group: "start_here",
        kind: "markdown",
        path: root.join("nonexistent.md"),
        json_path: Some(root.join("nonexistent.json")),
        required: true,
        authority: false,
        description: "desc",
        default_status: "available",
        next_command: None,
    };
    assert!(!artifact_available(&spec));
    Ok(())
}

// ── warnings list populated from missing_expected ─────────────────────────

#[test]
fn warnings_list_populated_for_missing_front_panel() -> Result<(), String> {
    let root = temp_root("warnings")?;
    write(
        &root.join("target/ripr/reports/first-useful-action.md"),
        "content\n",
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));
    assert!(
        !report.warnings.is_empty(),
        "expected warnings to be non-empty"
    );
    let has_missing_kind = report.warnings.iter().any(|w| w.kind == "missing_expected");
    assert!(has_missing_kind, "expected missing_expected warning kind");
    Ok(())
}

// ── gate_decision: acknowledged and suppressed in full pipeline ──────────

#[test]
fn gate_decision_acknowledged_keeps_sparse_packet_warn_status() -> Result<(), String> {
    let root = temp_root("gate-acknowledged")?;
    write(
        &root.join("target/ripr/reports/gate-decision.md"),
        "content\n",
    )?;
    write(
        &root.join("target/ripr/reports/gate-decision.json"),
        r#"{"decision":"acknowledged"}"#,
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));
    assert_eq!(report.status, "warn");
    let gate_entry = report
        .groups
        .iter()
        .flat_map(|g| g.entries.iter())
        .find(|e| e.id == "gate_decision");
    let Some(entry) = gate_entry else {
        return Err("expected gate_decision entry".to_string());
    };
    assert_eq!(entry.status, "acknowledged");
    Ok(())
}

#[test]
fn gate_decision_suppressed_keeps_sparse_packet_warn_status() -> Result<(), String> {
    let root = temp_root("gate-suppressed")?;
    write(
        &root.join("target/ripr/reports/gate-decision.md"),
        "content\n",
    )?;
    write(
        &root.join("target/ripr/reports/gate-decision.json"),
        r#"{"decision":"suppressed"}"#,
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));
    assert_eq!(report.status, "warn");
    let gate_entry = report
        .groups
        .iter()
        .flat_map(|g| g.entries.iter())
        .find(|e| e.id == "gate_decision");
    let Some(entry) = gate_entry else {
        return Err("expected gate_decision entry".to_string());
    };
    assert_eq!(entry.status, "suppressed");
    Ok(())
}

#[test]
fn gate_decision_incomplete_produces_warn_overall_status() -> Result<(), String> {
    let root = temp_root("gate-incomplete")?;
    write(
        &root.join("target/ripr/reports/gate-decision.md"),
        "content\n",
    )?;
    write(
        &root.join("target/ripr/reports/gate-decision.json"),
        r#"{"decision":"incomplete"}"#,
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));
    let gate_entry = report
        .groups
        .iter()
        .flat_map(|g| g.entries.iter())
        .find(|e| e.id == "gate_decision");
    let Some(entry) = gate_entry else {
        return Err("expected gate_decision entry".to_string());
    };
    assert_eq!(entry.status, "incomplete");
    assert_eq!(report.status, "warn");
    Ok(())
}

#[test]
fn gate_decision_advisory_produces_warn_entry_and_overall_status() -> Result<(), String> {
    let root = temp_root("gate-advisory")?;
    write(
        &root.join("target/ripr/reports/gate-decision.md"),
        "content\n",
    )?;
    write(
        &root.join("target/ripr/reports/gate-decision.json"),
        r#"{"decision":"advisory"}"#,
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));
    let gate_entry = report
        .groups
        .iter()
        .flat_map(|g| g.entries.iter())
        .find(|e| e.id == "gate_decision");
    let Some(entry) = gate_entry else {
        return Err("expected gate_decision entry".to_string());
    };
    assert_eq!(entry.status, "warn");
    assert_eq!(report.status, "warn");
    Ok(())
}

#[test]
fn gate_decision_unknown_token_fails_closed_to_incomplete() -> Result<(), String> {
    let root = temp_root("gate-unknown-token")?;
    write(
        &root.join("target/ripr/reports/gate-decision.md"),
        "content\n",
    )?;
    write(
        &root.join("target/ripr/reports/gate-decision.json"),
        r#"{"decision":"surprising_new_token"}"#,
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));
    let gate_entry = report
        .groups
        .iter()
        .flat_map(|g| g.entries.iter())
        .find(|e| e.id == "gate_decision");
    let Some(entry) = gate_entry else {
        return Err("expected gate_decision entry".to_string());
    };
    assert_eq!(entry.status, "incomplete");
    assert_eq!(report.status, "warn");
    Ok(())
}

#[test]
fn gate_decision_missing_sidecar_fails_closed_to_incomplete() -> Result<(), String> {
    let root = temp_root("gate-missing-sidecar")?;
    // Markdown is present (so the entry is available and authority-backed)
    // but the JSON sidecar is absent: the entry must not claim a pass.
    write(
        &root.join("target/ripr/reports/gate-decision.md"),
        "content\n",
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));
    let gate_entry = report
        .groups
        .iter()
        .flat_map(|g| g.entries.iter())
        .find(|e| e.id == "gate_decision");
    let Some(entry) = gate_entry else {
        return Err("expected gate_decision entry".to_string());
    };
    assert_eq!(entry.status, "incomplete");
    assert_eq!(report.status, "warn");
    Ok(())
}

// ── front_panel: warn and incomplete in full pipeline ────────────────────

#[test]
fn front_panel_advisory_json_status_produces_warn_overall() -> Result<(), String> {
    let root = temp_root("front-panel-advisory")?;
    write(
        &root.join("target/ripr/reports/pr-review-front-panel.md"),
        "content\n",
    )?;
    write(
        &root.join("target/ripr/reports/pr-review-front-panel.json"),
        r#"{"status":"advisory"}"#,
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));
    let entry = report
        .groups
        .iter()
        .flat_map(|g| g.entries.iter())
        .find(|e| e.id == "pr_review_front_panel");
    let Some(e) = entry else {
        return Err("expected pr_review_front_panel entry".to_string());
    };
    assert_eq!(e.status, "warn");
    assert_eq!(report.status, "warn");
    Ok(())
}

#[test]
fn front_panel_acknowledged_json_status_stays_acknowledged() -> Result<(), String> {
    let root = temp_root("front-panel-acknowledged")?;
    write(
        &root.join("target/ripr/reports/pr-review-front-panel.md"),
        "content\n",
    )?;
    write(
        &root.join("target/ripr/reports/pr-review-front-panel.json"),
        r#"{"status":"acknowledged"}"#,
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));
    let entry = report
        .groups
        .iter()
        .flat_map(|g| g.entries.iter())
        .find(|e| e.id == "pr_review_front_panel");
    let Some(e) = entry else {
        return Err("expected pr_review_front_panel entry".to_string());
    };
    assert_eq!(e.status, "acknowledged");
    // Acknowledged is visible state, not hidden success: the aggregate
    // must not read pass while an entry carries it.
    assert_eq!(report.status, "warn");
    Ok(())
}

#[test]
fn front_panel_unknown_json_status_fails_closed_to_incomplete() -> Result<(), String> {
    let root = temp_root("front-panel-unknown-token")?;
    write(
        &root.join("target/ripr/reports/pr-review-front-panel.md"),
        "content\n",
    )?;
    write(
        &root.join("target/ripr/reports/pr-review-front-panel.json"),
        r#"{"status":"surprising_new_token"}"#,
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));
    let entry = report
        .groups
        .iter()
        .flat_map(|g| g.entries.iter())
        .find(|e| e.id == "pr_review_front_panel");
    let Some(e) = entry else {
        return Err("expected pr_review_front_panel entry".to_string());
    };
    assert_eq!(e.status, "incomplete");
    assert_eq!(report.status, "warn");
    Ok(())
}

#[test]
fn front_panel_incomplete_json_status_produces_warn_overall() -> Result<(), String> {
    let root = temp_root("front-panel-incomplete")?;
    write(
        &root.join("target/ripr/reports/pr-review-front-panel.md"),
        "content\n",
    )?;
    write(
        &root.join("target/ripr/reports/pr-review-front-panel.json"),
        r#"{"status":"incomplete"}"#,
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));
    let entry = report
        .groups
        .iter()
        .flat_map(|g| g.entries.iter())
        .find(|e| e.id == "pr_review_front_panel");
    let Some(e) = entry else {
        return Err("expected pr_review_front_panel entry".to_string());
    };
    assert_eq!(e.status, "incomplete");
    assert_eq!(report.status, "warn");
    Ok(())
}

#[test]
fn front_panel_config_error_json_status_produces_fail_overall() -> Result<(), String> {
    let root = temp_root("front-panel-config-error")?;
    write(
        &root.join("target/ripr/reports/pr-review-front-panel.md"),
        "content\n",
    )?;
    write(
        &root.join("target/ripr/reports/pr-review-front-panel.json"),
        r#"{"status":"config_error"}"#,
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));
    let entry = report
        .groups
        .iter()
        .flat_map(|g| g.entries.iter())
        .find(|e| e.id == "pr_review_front_panel");
    let Some(e) = entry else {
        return Err("expected pr_review_front_panel entry".to_string());
    };
    assert_eq!(e.status, "fail");
    assert_eq!(report.status, "fail");
    Ok(())
}

// ── #7380: malformed JSON-kind artifacts fail closed ─────────────────────

#[test]
fn malformed_agent_receipt_is_not_counted_as_available() -> Result<(), String> {
    let root = temp_root("malformed-agent-receipt")?;
    write(
        &root.join("target/ripr/reports/agent-receipt.json"),
        "not json at all {{{",
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));

    assert_eq!(report.status, "warn");
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.kind == "malformed_artifact"),
        "expected a malformed_artifact warning: {:?}",
        report.warnings
    );
    let entry = report
        .groups
        .iter()
        .flat_map(|group| group.entries.iter())
        .find(|entry| entry.id == "agent_receipt");
    let Some(entry) = entry else {
        return Err("expected agent_receipt entry".to_string());
    };
    assert_eq!(entry.status, "malformed");
    assert!(!entry.available);
    assert!(
        entry.next_command.is_some(),
        "malformed entry must carry its regeneration command"
    );
    let rendered = render_report_packet_index_markdown(&report);
    assert!(
        rendered.contains("Agent receipt: malformed ("),
        "markdown must name the malformed receipt: {rendered}"
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn non_object_json_artifact_is_malformed() -> Result<(), String> {
    let root = temp_root("non-object-json")?;
    write(&root.join("target/ripr/reports/ripr.sarif.json"), "[1, 2]")?;
    let report = build_report_packet_index_report(input_for_root(&root));
    let entry = report
        .groups
        .iter()
        .flat_map(|group| group.entries.iter())
        .find(|entry| entry.id == "sarif");
    let Some(entry) = entry else {
        return Err("expected sarif entry".to_string());
    };
    assert_eq!(entry.status, "malformed");
    assert!(!entry.available);
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

// ── #7381: receipts-dir is scanned for receipt JSONs ─────────────────────

#[test]
fn receipts_dir_receipts_are_listed_under_validation_receipts() -> Result<(), String> {
    let root = temp_root("receipts-dir-scan")?;
    write(
        &root.join("target/ripr/receipts/my-receipt.json"),
        r#"{"kind":"agent_receipt","schema_version":"0.1"}"#,
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));

    let group = report
        .groups
        .iter()
        .find(|group| group.group == "validation_receipts");
    let Some(group) = group else {
        return Err("expected validation_receipts group".to_string());
    };
    let entry = group
        .entries
        .iter()
        .find(|entry| entry.path == "target/ripr/receipts/my-receipt.json");
    let Some(entry) = entry else {
        return Err(format!(
            "expected scanned receipt entry, got {:?}",
            group
                .entries
                .iter()
                .map(|entry| &entry.id)
                .collect::<Vec<_>>()
        ));
    };
    assert!(entry.available);
    assert_eq!(entry.status, "available");
    let rendered = render_report_packet_index_markdown(&report);
    assert!(
        rendered.contains("Receipt my-receipt.json: target/ripr/receipts/my-receipt.json"),
        "markdown must list the scanned receipt: {rendered}"
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn malformed_receipt_in_receipts_dir_warns_instead_of_passing() -> Result<(), String> {
    let root = temp_root("receipts-dir-malformed")?;
    write(
        &root.join("target/ripr/receipts/broken-receipt.json"),
        "not json at all {{{",
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));

    assert_ne!(report.status, "pass");
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.kind == "malformed_artifact"),
        "expected a malformed_artifact warning: {:?}",
        report.warnings
    );
    let entry = report
        .groups
        .iter()
        .flat_map(|group| group.entries.iter())
        .find(|entry| entry.path == "target/ripr/receipts/broken-receipt.json");
    let Some(entry) = entry else {
        return Err("expected malformed scanned receipt entry".to_string());
    };
    assert_eq!(entry.status, "malformed");
    assert!(!entry.available);
    let warning = report
        .warnings
        .iter()
        .find(|warning| warning.kind == "malformed_artifact");
    let Some(warning) = warning else {
        return Err("expected malformed_artifact warning".to_string());
    };
    assert!(
        warning.message.contains("invalid JSON"),
        "scanned-receipt warning must carry the parse reason: {}",
        warning.message
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn receipts_dir_that_is_a_file_warns_instead_of_passing_silently() -> Result<(), String> {
    // Review follow-up: a receipts path that exists but cannot be listed
    // (here a regular file sitting where the directory belongs) used to
    // look exactly like "no receipts were written", letting an index with
    // every known artifact available report pass. The packet must warn.
    let root = temp_root("receipts-dir-is-file")?;
    write(&root.join("target/ripr/receipts"), "not a directory")?;
    let report = build_report_packet_index_report(input_for_root(&root));

    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.kind == "receipts_dir_error"),
        "expected a receipts_dir_error warning: {:?}",
        report.warnings
    );
    assert_ne!(
        report.status, "pass",
        "an unreadable receipts directory must not pass silently"
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn malformed_agent_receipt_still_surfaces_check_pr_missing_guidance() -> Result<(), String> {
    // #7380 follow-up from review: a malformed agent receipt must not
    // satisfy the "receipt or check_pr exists" dependency. The receipt
    // keeps its malformed entry while the missing check_pr surface still
    // renders its recovery guidance.
    let root = temp_root("malformed-receipt-check-pr")?;
    write(
        &root.join("target/ripr/reports/test-oracle-assistant-proof.md"),
        "proof\n",
    )?;
    write(
        &root.join("target/ripr/reports/assistant-loop-health.md"),
        "health\n",
    )?;
    write(
        &root.join("target/ripr/reports/agent-receipt.json"),
        "not json at all {{{",
    )?;
    let report = build_report_packet_index_report(input_for_root(&root));

    let receipt = report
        .groups
        .iter()
        .flat_map(|group| group.entries.iter())
        .filter(|entry| entry.id == "agent_receipt")
        .count();
    assert_eq!(
        receipt, 1,
        "agent_receipt must appear exactly once (malformed, not also missing)"
    );
    assert!(
        report
            .missing_expected
            .iter()
            .any(|missing| missing.id == "check_pr"),
        "check_pr must stay a missing expected surface: {:?}",
        report.missing_expected
    );
    let check_pr_entry = report
        .groups
        .iter()
        .flat_map(|group| group.entries.iter())
        .find(|entry| entry.id == "check_pr");
    let Some(check_pr_entry) = check_pr_entry else {
        return Err("expected check_pr missing entry".to_string());
    };
    assert_eq!(check_pr_entry.status, "missing");
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.kind == "missing_expected"),
        "expected a missing_expected warning"
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn receipt_entry_ids_stay_distinct_for_punctuation_collisions() -> Result<(), String> {
    // Punctuation folding alone maps `gap:a.json` and `gap-a.json` onto
    // the same slug; the second claim must carry a digest so entry ids
    // remain unique selectors.
    let mut used = std::collections::HashSet::new();
    let first = unique_receipt_entry_id("gap:a.json", &mut used);
    let second = unique_receipt_entry_id("gap-a.json", &mut used);
    assert_eq!(first, "gap_a_json");
    assert_ne!(
        first, second,
        "punctuation variants must not share an entry id"
    );
    assert!(
        second.starts_with("gap_a_json_"),
        "collision id must build on the slug: {second}"
    );
    Ok(())
}

#[cfg(unix)]
fn index_entry<'a>(report: &'a ReportPacketIndexReport, id: &str) -> Option<&'a IndexEntry> {
    report
        .groups
        .iter()
        .flat_map(|group| group.entries.iter())
        .find(|entry| entry.id == id)
}

/// A FIFO or symlink at a declared spec path is not credited as available (#19218).
#[cfg(unix)]
#[test]
fn non_regular_declared_artifact_specs_fail_closed_without_blocking() -> Result<(), String> {
    let root = temp_root("non-regular-spec")?;
    write(
        &root.join("target/ripr/reports/first-useful-action.md"),
        "Status: pass\n",
    )?;
    write(
        &root.join("target/ripr/reports/test-oracle-assistant-proof.md"),
        "Status: pass\n",
    )?;
    let check_pr = root.join("target/ripr/reports/check-pr.md");
    let review_comments = root.join("target/ripr/review/comments.md");
    let Some(check_parent) = check_pr.parent() else {
        return Err(format!(
            "check-pr path {} has no parent",
            check_pr.display()
        ));
    };
    let Some(comments_parent) = review_comments.parent() else {
        return Err(format!(
            "comments path {} has no parent",
            review_comments.display()
        ));
    };
    std::fs::create_dir_all(check_parent).map_err(|err| err.to_string())?;
    std::fs::create_dir_all(comments_parent).map_err(|err| err.to_string())?;
    let _ = std::fs::remove_file(&check_pr);
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&check_pr)
            .status()
            .map_err(|err| format!("mkfifo check-pr: {err}"))?
            .success()
    );
    let _ = std::fs::remove_file(&review_comments);
    std::os::unix::fs::symlink("/dev/zero", &review_comments)
        .map_err(|err| format!("symlink review guidance: {err}"))?;
    let (tx, rx) = std::sync::mpsc::channel();
    let input = input_for_root(&root);
    std::thread::spawn(move || {
        let _ = tx.send(build_report_packet_index_report(input));
    });
    let report = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .map_err(|err| format!("index blocked on non-regular specs: {err}"))?;
    assert!(
        index_entry(&report, "check_pr").is_none_or(|entry| !entry.available),
        "fifo check-pr.md must not be credited available: {:?}",
        index_entry(&report, "check_pr")
    );
    assert!(
        index_entry(&report, "review_comments").is_none_or(|entry| !entry.available),
        "device symlink comments.md must not be credited available: {:?}",
        index_entry(&report, "review_comments")
    );

    let _ = std::fs::remove_file(&check_pr);
    let _ = std::fs::remove_file(&review_comments);
    write(&check_pr, "Status: pass\nReview-ready gate receipt.\n")?;
    write(&review_comments, "Status: pass\nGuidance comments.\n")?;
    let report = build_report_packet_index_report(input_for_root(&root));
    let check_pr_entry = index_entry(&report, "check_pr")
        .ok_or_else(|| "expected check_pr entry for regular control".to_string())?;
    assert!(
        check_pr_entry.available,
        "regular check-pr.md must be available: {:?}",
        check_pr_entry
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}
