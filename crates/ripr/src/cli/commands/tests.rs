#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::*;

pub(super) fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

/// The adapter must route path rendering through the output-layer policy.
///
/// This asserts the wiring only; `portable_relative_path`'s own behavior,
/// including the platform-specific separator branch, is covered in
/// `output::diff_report`.
#[test]
fn diff_changed_files_render_paths_through_the_output_policy() {
    let diff =
        "--- a/crates/ripr/src/lib.rs\n+++ b/crates/ripr/src/lib.rs\n@@ -1,1 +1,1 @@\n-old\n+new\n";
    let files = diff_changed_files_from_text(diff);
    assert_eq!(files.len(), 1, "expected one changed file: {files:?}");
    assert_eq!(
        files[0].path,
        output::diff_report::portable_relative_path(std::path::Path::new("crates/ripr/src/lib.rs"))
    );
    assert_eq!(files[0].path, "crates/ripr/src/lib.rs");
}

pub(super) fn unique_command_test_dir(label: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "ripr-command-{label}-{}-{stamp}",
        std::process::id()
    ))
}

pub(super) fn unique_repo_relative_test_dir(label: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    PathBuf::from("target/ripr").join(format!(
        "ripr-command-{label}-{}-{stamp}",
        std::process::id()
    ))
}

pub(super) fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub(super) fn copy_sample_workspace_to_temp(label: &str) -> Result<PathBuf, String> {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/sample");
    let dest = unique_command_test_dir(label);
    std::fs::create_dir_all(dest.join("src"))
        .map_err(|err| format!("failed to create temp sample src: {err}"))?;
    std::fs::create_dir_all(dest.join("tests"))
        .map_err(|err| format!("failed to create temp sample tests: {err}"))?;
    for relative in ["example.diff", "src/lib.rs", "tests/pricing.rs"] {
        std::fs::copy(source.join(relative), dest.join(relative))
            .map_err(|err| format!("failed to copy sample file {relative}: {err}"))?;
    }
    Ok(dest)
}

struct GeneratedWorkflowSmokeFixture<'a> {
    commands: &'a [&'a str],
    artifact_paths: &'a [&'a str],
    yaml_advisory_steps: &'a [&'a str],
    forbidden_fragments: &'a [&'a str],
}

fn generated_workflow_smoke_fixture() -> GeneratedWorkflowSmokeFixture<'static> {
    GeneratedWorkflowSmokeFixture {
        commands: &[
            "ripr pilot",
            "ripr agent start",
            "ripr agent packet",
            "ripr check",
            "reports gap-ledger",
            "ripr review-comments",
            "gate evaluate",
            "ripr baseline diff",
            "zero status",
            "pr-ledger record",
            "policy waiver-aging",
            "policy suppression-health",
            "policy readiness",
            "policy operations",
            "policy history",
            "policy promote",
            "assistant-loop proof",
            "assistant-loop health",
            "first-action",
            "pr-review front-panel",
            "first-pr",
            "reports index",
            "pr-comments plan",
            "ripr agent status",
            "ripr agent review-summary",
        ],
        artifact_paths: &[
            "target/ripr/pilot",
            "target/ripr/agent",
            "target/ripr/workflow",
            "target/ripr/reports",
            "target/ripr/review",
            "target/ripr/workflow/before.repo-exposure.json",
            "target/ripr/workflow/agent-packet.json",
            "target/ripr/workflow/agent-brief.json",
            "target/ripr/reports/agent-receipt.json",
            "target/ripr/workflow/agent-status.json",
            "target/ripr/workflow/agent-status.md",
            "target/ripr/workflow/agent-review-summary.json",
            "target/ripr/workflow/agent-review-summary.md",
            "target/ripr/reports/gap-decision-ledger.json",
            "target/ripr/reports/gap-decision-ledger.md",
            "target/ripr/reports/ripr-findings.sarif",
            "target/ripr/reports/ripr-seams.sarif",
            "target/ripr/reports/repo-ripr-badge.json",
            "target/ripr/reports/repo-ripr-badge-shields.json",
            "target/ripr/reports/gate-decision.json",
            "target/ripr/reports/gate-decision.md",
            "target/ripr/reports/baseline-debt-delta.json",
            "target/ripr/reports/baseline-debt-delta.md",
            "target/ripr/reports/ripr-zero-status.json",
            "target/ripr/reports/ripr-zero-status.md",
            "target/ripr/reports/pr-evidence-ledger.json",
            "target/ripr/reports/pr-evidence-ledger.md",
            "target/ripr/reports/waiver-aging.json",
            "target/ripr/reports/waiver-aging.md",
            "target/ripr/reports/suppression-health.json",
            "target/ripr/reports/suppression-health.md",
            "target/ripr/reports/policy-readiness.json",
            "target/ripr/reports/policy-readiness.md",
            "target/ripr/reports/policy-operations.json",
            "target/ripr/reports/policy-operations.md",
            "target/ripr/reports/policy-history.json",
            "target/ripr/reports/policy-history.md",
            "target/ripr/reports/policy-promotion-visible-only.md",
            "target/ripr/reports/policy-promotion-acknowledgeable.md",
            "target/ripr/reports/policy-promotion-baseline-check.md",
            "target/ripr/reports/policy-promotion-calibrated-gate.md",
            "target/ripr/reports/preview-promotion-{language}-boundary-gap.json",
            "target/ripr/reports/preview-promotion-{language}-boundary-gap.md",
            "target/ripr/reports/preview-promotion-typescript-boundary-gap.md",
            "target/ripr/reports/preview-promotion-python-boundary-gap.md",
            "target/ripr/reports/test-oracle-assistant-proof.json",
            "target/ripr/reports/test-oracle-assistant-proof.md",
            "target/ripr/reports/assistant-loop-health.json",
            "target/ripr/reports/assistant-loop-health.md",
            "target/ripr/reports/first-useful-action.json",
            "target/ripr/reports/first-useful-action.md",
            "target/ripr/reports/pr-review-front-panel.json",
            "target/ripr/reports/pr-review-front-panel.md",
            "target/ripr/reports/start-here.md",
            "target/ripr/reports/index.json",
            "target/ripr/reports/index.md",
            "target/ripr/review/comments.json",
            "target/ripr/review/existing-comments.json",
            "target/ripr/review/comment-publish-plan.json",
            "target/ripr/review/comment-publish-plan.md",
            "target/ci/labels.json",
        ],
        // The steps left in YAML; the packet's own steps keep their
        // continue-on-error semantics in `ci_packet::stage_table`.
        yaml_advisory_steps: &[
            "Capture existing RIPR inline comments",
            "Publish RIPR summary comment",
            "Publish RIPR inline comments",
            "Add RIPR advisory summary",
            "Upload RIPR report artifacts",
            // Upload infra is not analysis authority (#2009 review): a
            // CodeQL flake must not fail a gate the analysis passed.
            "Upload RIPR diff findings",
            "Upload RIPR repo seams",
            // #11145: continue-on-error hides a failed upload, so this
            // step says why and what to change.
            "Explain failed SARIF upload",
        ],
        forbidden_fragments: &[
            "fail-on-new-warning",
            "RIPR_PR_COMMENTS",
            "RIPR_GATE_MODE: \"acknowledgeable\"",
            "RIPR_GATE_MODE: \"baseline-check\"",
            "RIPR_GATE_MODE: \"calibrated-gate\"",
            // #3906: CI has no test edit between snapshots, so it
            // never runs the post-edit half of the loop.
            "ripr agent receipt",
            "ripr outcome",
            "> target/ripr/workflow/agent-verify.json",
            "> target/ripr/workflow/after.repo-exposure.json",
            "target/ripr/reports/targeted-test-outcome.json",
        ],
    }
}

fn workflow_step<'a>(workflow: &'a str, name: &str) -> &'a str {
    let marker = format!("      - name: {name}");
    let Some(start) = workflow.find(&marker) else {
        return "";
    };
    let rest = &workflow[start..];
    let end = rest.find("\n\n      - ").unwrap_or(rest.len());
    &rest[..end]
}

fn assert_contains_all(haystack: &str, label: &str, needles: &[&str]) {
    for needle in needles {
        assert!(
            haystack.contains(needle),
            "generated workflow missing {label} `{needle}`"
        );
    }
}

fn assert_step_before(workflow: &str, earlier: &str, later: &str) {
    let earlier_marker = format!("      - name: {earlier}");
    let later_marker = format!("      - name: {later}");
    assert!(
        workflow.contains(&earlier_marker),
        "generated workflow missing step `{earlier}`"
    );
    assert!(
        workflow.contains(&later_marker),
        "generated workflow missing step `{later}`"
    );
    let earlier_index = workflow.find(&earlier_marker).unwrap_or(usize::MAX);
    let later_index = workflow.find(&later_marker).unwrap_or(usize::MAX);
    assert!(
        earlier_index < later_index,
        "`{earlier}` must run before `{later}`"
    );
}
#[test]
fn command_help_branches_return_ok() {
    assert_eq!(init(&args(&["--help"])), Ok(()));
    assert_eq!(config(&args(&["--help"])), Ok(()));
    assert_eq!(pilot(&args(&["--help"])), Ok(()));
    assert_eq!(review_comments(&args(&["--help"])), Ok(()));
    assert_eq!(gate(&args(&["--help"])), Ok(()));
    assert_eq!(calibrate(&args(&["--help"])), Ok(()));
    assert_eq!(agent(&args(&["--help"])), Ok(()));
    assert_eq!(agent(&args(&["start", "--help"])), Ok(()));
    assert_eq!(agent(&args(&["brief", "--help"])), Ok(()));
    assert_eq!(agent(&args(&["status", "--help"])), Ok(()));
    assert_eq!(check(&args(&["--help"])), Ok(()));
    assert_eq!(explain(&args(&["--help"])), Ok(()));
    assert_eq!(context(&args(&["--help"])), Ok(()));
    assert_eq!(reports(&args(&["--help"])), Ok(()));
    assert_eq!(doctor(&args(&["--help"])), Ok(()));
    assert_eq!(lsp(&args(&["--help"])), Ok(()));
}

#[test]
fn outcome_parses_required_paths_format_and_out() {
    assert_eq!(
        parse_outcome_options(&args(&[
            "--before",
            "before.json",
            "--after",
            "after.json",
            "--format",
            "json",
            "--out",
            "target/ripr/outcome/targeted-test-outcome.json",
        ])),
        Ok(OutcomeOptions {
            before: PathBuf::from("before.json"),
            after: PathBuf::from("after.json"),
            format: OutcomeFormat::Json,
            out: Some(PathBuf::from(
                "target/ripr/outcome/targeted-test-outcome.json"
            )),
        })
    );
}
#[test]
fn evidence_health_parses_default_and_full_option_surface() {
    assert_eq!(
        parse_evidence_health_options(&args(&[])),
        Ok(EvidenceHealthOptions {
            root: PathBuf::from("."),
            root_explicit: false,
            out: PathBuf::from("target/ripr/reports/evidence-health.json"),
            out_md: PathBuf::from("target/ripr/reports/evidence-health.md"),
            mutation_calibration: None,
            quiet: false,
        })
    );
    assert_eq!(
        parse_evidence_health_options(&args(&["--quiet"])).map(|options| options.quiet),
        Ok(true)
    );
    assert_eq!(
        parse_evidence_health_options(&args(&[
            "--root",
            "repo",
            "--out",
            "health.json",
            "--out-md",
            "health.md",
            "--mutation-calibration",
            "target/ripr/reports/mutation-calibration.json",
        ])),
        Ok(EvidenceHealthOptions {
            root: PathBuf::from("repo"),
            root_explicit: true,
            out: PathBuf::from("health.json"),
            out_md: PathBuf::from("health.md"),
            mutation_calibration: Some(PathBuf::from(
                "target/ripr/reports/mutation-calibration.json"
            )),
            quiet: false,
        })
    );
}
#[test]
fn evidence_health_rejects_unknown_arguments() {
    assert_eq!(
        parse_evidence_health_options(&args(&["--bad"])),
        Err(
            "unknown evidence-health argument \"--bad\". Run `ripr evidence-health --help`."
                .to_string()
        )
    );
}
#[test]
fn pr_review_bare_shows_help_and_front_panel_requires_input() {
    assert_eq!(pr_review(&args(&[])), Ok(()));
    assert_eq!(
        pr_review(&args(&["front-panel"])),
        Err(PR_REVIEW_FRONT_PANEL_REQUIRES_INPUT.to_string())
    );
    assert_eq!(
        pr_review(&args(&["bogus"])),
        Err("unknown pr-review subcommand \"bogus\". Accepted: front-panel.".to_string())
    );
}
#[test]
fn ripr_zero_status_parses_option_surface() {
    assert_eq!(
        parse_ripr_zero_status_options(&args(&[
            "--baseline",
            ".ripr/gate-baseline.json",
            "--delta",
            "target/ripr/reports/baseline-debt-delta.json",
            "--gap-ledger",
            "target/ripr/reports/gap-decision-ledger.json",
            "--gate",
            "target/ripr/reports/gate-decision.json",
            "--pr-guidance",
            "target/ripr/review/comments.json",
            "--recommendation-calibration",
            "target/ripr/reports/recommendation-calibration.json",
            "--out",
            "target/ripr/reports/ripr-zero-status.json",
            "--out-md",
            "target/ripr/reports/ripr-zero-status.md",
        ])),
        Ok(RiprZeroStatusOptions {
            root: PathBuf::from("."),
            root_explicit: false,
            baseline: Some(PathBuf::from(".ripr/gate-baseline.json")),
            delta: PathBuf::from("target/ripr/reports/baseline-debt-delta.json"),
            gap_ledger: Some(PathBuf::from(
                "target/ripr/reports/gap-decision-ledger.json"
            )),
            gate: Some(PathBuf::from("target/ripr/reports/gate-decision.json")),
            pr_guidance: Some(PathBuf::from("target/ripr/review/comments.json")),
            recommendation_calibration: Some(PathBuf::from(
                "target/ripr/reports/recommendation-calibration.json",
            )),
            out: PathBuf::from("target/ripr/reports/ripr-zero-status.json"),
            out_md: PathBuf::from("target/ripr/reports/ripr-zero-status.md"),
        })
    );
}
#[test]
fn ripr_zero_status_and_pr_ledger_parse_root() {
    let zero = parse_ripr_zero_status_options(&args(&["--delta", "d.json", "--root", "repo"]));
    assert_eq!(
        zero.map(|options| (options.root, options.root_explicit)),
        Ok((PathBuf::from("repo"), true))
    );
    let zero = parse_ripr_zero_status_options(&args(&["--delta", "d.json"]));
    assert_eq!(
        zero.map(|options| (options.root, options.root_explicit)),
        Ok((PathBuf::from("."), false))
    );
    assert_eq!(
        parse_ripr_zero_status_options(&args(&["--delta", "d.json", "--root", "a", "--root", "b"]))
            .map(|_| ()),
        Err("zero status takes --root once (got 'a' and 'b')".to_string())
    );
    let ledger = parse_pr_evidence_ledger_options(&args(&[
        "--pr-number",
        "1",
        "--base",
        "a",
        "--head",
        "b",
        "--gate",
        "g.json",
        "--root",
        "repo",
    ]));
    assert_eq!(
        ledger.map(|options| (options.root, options.root_explicit)),
        Ok((PathBuf::from("repo"), true))
    );
}
#[test]
fn ripr_zero_status_requires_inputs_and_rejects_unknown_args() {
    assert_eq!(zero(&args(&[])), Ok(()));
    assert_eq!(
        zero(&args(&["status"])),
        Err(ZERO_STATUS_REQUIRES_DELTA.to_string())
    );
    assert_eq!(
        zero(&args(&["unknown"])),
        Err("unknown zero subcommand \"unknown\". Accepted: status.".to_string())
    );
    assert_eq!(
        parse_ripr_zero_status_options(&args(&[])),
        Err(ZERO_STATUS_REQUIRES_DELTA.to_string())
    );
    assert_eq!(
        parse_ripr_zero_status_options(&args(&["--delta", ""])),
        Err("zero status --delta requires a non-empty value".to_string())
    );
    assert_eq!(
        parse_ripr_zero_status_options(&args(&["--bad"])),
        Err("unknown zero status argument \"--bad\". Run `ripr zero status --help`.".to_string())
    );
}
#[test]
fn policy_readiness_parses_option_surface() {
    assert_eq!(
        parse_policy_readiness_options(&args(&[
            "--root",
            ".",
            "--gate-decision",
            "target/ripr/reports/gate-decision.json",
            "--baseline-delta",
            "target/ripr/reports/baseline-debt-delta.json",
            "--recommendation-calibration",
            "target/ripr/reports/recommendation-calibration.json",
            "--mutation-calibration",
            "target/ripr/reports/mutation-calibration.json",
            "--waiver-aging",
            "target/ripr/reports/waiver-aging.json",
            "--suppression-health",
            "target/ripr/reports/suppression-health.json",
            "--repo-config",
            "target/ripr/reports/repo-config.json",
            "--previous-readiness",
            "target/ripr/reports/previous-policy-readiness.json",
            "--out",
            "target/ripr/reports/policy-readiness.json",
            "--out-md",
            "target/ripr/reports/policy-readiness.md",
        ])),
        Ok(PolicyReadinessOptions {
            root: ".".to_string(),
            root_explicit: true,
            gate_decision: Some(PathBuf::from("target/ripr/reports/gate-decision.json")),
            baseline_delta: Some(PathBuf::from(
                "target/ripr/reports/baseline-debt-delta.json"
            )),
            recommendation_calibration: Some(PathBuf::from(
                "target/ripr/reports/recommendation-calibration.json"
            )),
            mutation_calibration: Some(PathBuf::from(
                "target/ripr/reports/mutation-calibration.json"
            )),
            waiver_aging: Some(PathBuf::from("target/ripr/reports/waiver-aging.json")),
            suppression_health: Some(PathBuf::from("target/ripr/reports/suppression-health.json")),
            repo_config: Some(PathBuf::from("target/ripr/reports/repo-config.json")),
            previous_readiness: Some(PathBuf::from(
                "target/ripr/reports/previous-policy-readiness.json"
            )),
            out: PathBuf::from("target/ripr/reports/policy-readiness.json"),
            out_md: PathBuf::from("target/ripr/reports/policy-readiness.md"),
        })
    );
}
#[test]
fn policy_readiness_without_root_is_not_explicit() {
    assert_eq!(
        parse_policy_readiness_options(&args(&["--out", "r.json"])).map(|options| (
            options.root,
            options.root_explicit,
            options.out
        )),
        Ok((".".to_string(), false, PathBuf::from("r.json")))
    );
}
#[test]
fn policy_operations_parses_option_surface() {
    assert_eq!(
        parse_policy_operations_options(&args(&[
            "--root",
            ".",
            "--policy-readiness",
            "target/ripr/reports/policy-readiness.json",
            "--waiver-aging",
            "target/ripr/reports/waiver-aging.json",
            "--suppression-health",
            "target/ripr/reports/suppression-health.json",
            "--baseline-delta",
            "target/ripr/reports/baseline-debt-delta.json",
            "--gate-decision",
            "target/ripr/reports/gate-decision.json",
            "--recommendation-calibration",
            "target/ripr/reports/recommendation-calibration.json",
            "--mutation-calibration",
            "target/ripr/reports/mutation-calibration.json",
            "--preview-boundary",
            "target/ripr/reports/preview-boundary.json",
            "--out",
            "target/ripr/reports/policy-operations.json",
            "--out-md",
            "target/ripr/reports/policy-operations.md",
        ])),
        Ok(PolicyOperationsOptions {
            root: ".".to_string(),
            root_explicit: true,
            policy_readiness: Some(PathBuf::from("target/ripr/reports/policy-readiness.json")),
            waiver_aging: Some(PathBuf::from("target/ripr/reports/waiver-aging.json")),
            suppression_health: Some(PathBuf::from("target/ripr/reports/suppression-health.json")),
            baseline_delta: Some(PathBuf::from(
                "target/ripr/reports/baseline-debt-delta.json"
            )),
            gate_decision: Some(PathBuf::from("target/ripr/reports/gate-decision.json")),
            recommendation_calibration: Some(PathBuf::from(
                "target/ripr/reports/recommendation-calibration.json"
            )),
            mutation_calibration: Some(PathBuf::from(
                "target/ripr/reports/mutation-calibration.json"
            )),
            preview_boundary: Some(PathBuf::from("target/ripr/reports/preview-boundary.json")),
            out: PathBuf::from("target/ripr/reports/policy-operations.json"),
            out_md: PathBuf::from("target/ripr/reports/policy-operations.md"),
        })
    );
}
#[test]
fn policy_readiness_rejects_unknown_args() {
    assert_eq!(policy(&args(&[])), Ok(()));
    assert_eq!(
        policy(&args(&["unknown"])),
        Err(
            "unknown policy subcommand \"unknown\". Accepted: readiness, operations, history, promote, preview-promote, waiver-aging, suppression-health."
                .to_string()
        )
    );
    assert_eq!(
        parse_policy_readiness_options(&args(&["--gate-decision", ""])),
        Err("policy readiness --gate-decision requires a non-empty value".to_string())
    );
    assert_eq!(
        parse_policy_readiness_options(&args(&["--bad"])),
        Err(
            "unknown policy readiness argument \"--bad\". Run `ripr policy readiness --help`."
                .to_string()
        )
    );
    assert_eq!(
        parse_policy_operations_options(&args(&[])),
        Err("policy operations requires --policy-readiness <path>; add `--policy-readiness <path>` to the command".to_string())
    );
    assert_eq!(
        parse_policy_operations_options(&args(&["--policy-readiness", ""])),
        Err("policy operations --policy-readiness requires a non-empty value".to_string())
    );
    assert_eq!(
        parse_policy_operations_options(&args(&["--bad"])),
        Err(
            "unknown policy operations argument \"--bad\". Run `ripr policy operations --help`."
                .to_string()
        )
    );
    assert_eq!(
        parse_policy_promotion_options(&args(&[])),
        Err("policy promote requires --to <mode>; add `--to <mode>` to the command".to_string())
    );
    assert_eq!(
        parse_policy_promotion_options(&args(&["--to", "strict"])),
        Err(
            "unknown policy promotion target \"strict\". Accepted: visible-only, acknowledgeable, baseline-check, calibrated-gate."
                .to_string()
        )
    );
    assert_eq!(
        parse_policy_promotion_options(&args(&["--to", "visble-only"])),
        Err(
            "unknown policy promotion target \"visble-only\". Did you mean `visible-only`? Accepted: visible-only, acknowledgeable, baseline-check, calibrated-gate."
                .to_string()
        )
    );
    assert_eq!(
        parse_policy_promotion_options(&args(&["--to", "visible-only"])),
        Err(
            "policy promote requires --operations <path>; add `--operations <path>` to the command"
                .to_string()
        )
    );
    assert_eq!(
        parse_policy_promotion_options(&args(&["--to", "visible-only", "--operations", ""])),
        Err("policy promote --operations requires a non-empty value".to_string())
    );
    assert_eq!(
        parse_policy_promotion_options(&args(&["--bad"])),
        Err(
            "unknown policy promote argument \"--bad\". Run `ripr policy promote --help`."
                .to_string()
        )
    );
    assert_eq!(
        parse_policy_preview_promotion_options(&args(&[])),
        Err("policy preview-promote requires --language <language>; add `--language <language>` to the command".to_string())
    );
    assert_eq!(
        parse_policy_preview_promotion_options(&args(&["--language", "ruby"])),
        Err(
            "unknown preview promotion language \"ruby\". Accepted: typescript, python."
                .to_string()
        )
    );
    assert_eq!(
        parse_policy_preview_promotion_options(&args(&["--language", "pythn"])),
        Err(
            "unknown preview promotion language \"pythn\". Did you mean `python`? Accepted: typescript, python."
                .to_string()
        )
    );
    assert_eq!(
        parse_policy_preview_promotion_options(&args(&["--language", "typescript"])),
        Err(
            "policy preview-promote requires --class <class>; add `--class <class>` to the command"
                .to_string()
        )
    );
    assert_eq!(
        parse_policy_preview_promotion_options(&args(
            &["--language", "typescript", "--class", "",]
        )),
        Err("policy preview-promote --class requires a non-empty value".to_string())
    );
    assert_eq!(
        parse_policy_preview_promotion_options(&args(&["--bad"])),
        Err("unknown policy preview-promote argument \"--bad\". Run `ripr policy preview-promote --help`.".to_string())
    );
}
#[test]
fn policy_history_parses_option_surface() {
    assert_eq!(
        parse_policy_history_options(&args(&[
            "--root",
            ".",
            "--current",
            "target/ripr/reports/policy-operations.json",
            "--history",
            ".ripr/policy-history.jsonl",
            "--commit",
            "HEAD",
            "--pr-number",
            "123",
            "--out",
            "target/ripr/reports/policy-history.json",
            "--out-md",
            "target/ripr/reports/policy-history.md",
        ])),
        Ok(PolicyHistoryOptions {
            root: ".".to_string(),
            root_explicit: true,
            current: PathBuf::from("target/ripr/reports/policy-operations.json"),
            history: Some(PathBuf::from(".ripr/policy-history.jsonl")),
            commit: Some("HEAD".to_string()),
            pr_number: Some("123".to_string()),
            out: PathBuf::from("target/ripr/reports/policy-history.json"),
            out_md: PathBuf::from("target/ripr/reports/policy-history.md"),
            out_jsonl: None,
        })
    );
    assert_eq!(
        parse_policy_history_options(&args(&[])),
        Err(
            "policy history requires --current <path>; add `--current <path>` to the command"
                .to_string()
        )
    );
    assert_eq!(
        parse_policy_history_options(&args(&["--current", ""])),
        Err("policy history --current requires a non-empty value".to_string())
    );
    assert_eq!(
        parse_policy_history_options(&args(&["--current", "ops.json", "--bad"])),
        Err(
            "unknown policy history argument \"--bad\". Run `ripr policy history --help`."
                .to_string()
        )
    );
    assert_eq!(
        parse_policy_history_options(&args(&[
            "--current",
            "ops.json",
            "--out-jsonl",
            ".ripr/policy-history.jsonl",
        ])),
        Ok(PolicyHistoryOptions {
            root: ".".to_string(),
            root_explicit: false,
            current: PathBuf::from("ops.json"),
            history: None,
            commit: None,
            pr_number: None,
            out: PathBuf::from(output::policy_history::DEFAULT_POLICY_HISTORY_OUT),
            out_md: PathBuf::from(output::policy_history::DEFAULT_POLICY_HISTORY_MD_OUT),
            out_jsonl: Some(PathBuf::from(".ripr/policy-history.jsonl")),
        })
    );
    // The output-naming-input refusal runs after the handler anchors the
    // outputs to the resolved root (#18181), so it is a separate step here.
    let refuse_after_parse = |argv: &[&str]| {
        parse_policy_history_options(&args(argv))
            .and_then(|options| refuse_policy_history_output_naming_input(&options))
    };
    assert_eq!(
        refuse_after_parse(&[
            "--current",
            "ops.json",
            "--out",
            "policy-history.json",
            "--out-jsonl",
            "policy-history.json",
        ]),
        Err(
            "policy history --out-jsonl must not be the same path as --out, --out-md, or --current"
                .to_string()
        )
    );
    assert_eq!(
        refuse_after_parse(&[
            "--current",
            "ops.json",
            "--out",
            "./policy-history.json",
            "--out-jsonl",
            "policy-history.json",
        ]),
        Err(
            "policy history --out-jsonl must not be the same path as --out, --out-md, or --current"
                .to_string()
        )
    );
    assert_eq!(
        refuse_after_parse(&["--current", "ops.json", "--out-jsonl", "ops.json",]),
        Err(
            "policy history --out-jsonl must not be the same path as --out, --out-md, or --current"
                .to_string()
        )
    );
    assert_eq!(
        parse_policy_history_options(&args(&[
            "--current",
            "ops.json",
            "--history",
            ".ripr/policy-history.jsonl",
            "--out-jsonl",
            ".ripr/policy-history.jsonl",
        ]))
        .map(|options| options.out_jsonl),
        Ok(Some(PathBuf::from(".ripr/policy-history.jsonl")))
    );
}
#[test]
fn policy_promotion_parses_option_surface() {
    assert_eq!(
        parse_policy_promotion_options(&args(&[
            "--root",
            ".",
            "--to",
            "baseline-check",
            "--operations",
            "target/ripr/reports/policy-operations.json",
            "--history",
            "target/ripr/reports/policy-history.json",
            "--out",
            "target/ripr/reports/policy-promotion-baseline-check.json",
            "--out-md",
            "target/ripr/reports/policy-promotion-baseline-check.md",
        ])),
        Ok(PolicyPromotionOptions {
            root: ".".to_string(),
            root_explicit: true,
            target_mode: "baseline-check".to_string(),
            operations: PathBuf::from("target/ripr/reports/policy-operations.json"),
            history: Some(PathBuf::from("target/ripr/reports/policy-history.json")),
            out: PathBuf::from("target/ripr/reports/policy-promotion-baseline-check.json"),
            out_md: PathBuf::from("target/ripr/reports/policy-promotion-baseline-check.md"),
        })
    );
    assert_eq!(
        parse_policy_promotion_options(&args(&[
            "--to",
            "visible-only",
            "--operations",
            "target/ripr/reports/policy-operations.json",
        ])),
        Ok(PolicyPromotionOptions {
            root: ".".to_string(),
            root_explicit: false,
            target_mode: "visible-only".to_string(),
            operations: PathBuf::from("target/ripr/reports/policy-operations.json"),
            history: None,
            out: PathBuf::from("target/ripr/reports/policy-promotion-visible-only.json"),
            out_md: PathBuf::from("target/ripr/reports/policy-promotion-visible-only.md"),
        })
    );
}
#[test]
fn policy_preview_promotion_parses_option_surface() {
    assert_eq!(
        parse_policy_preview_promotion_options(&args(&[
            "--root",
            ".",
            "--language",
            "typescript",
            "--class",
            "boundary_gap",
            "--evidence",
            "target/ripr/reports/preview-promotion-evidence.json",
            "--out",
            "target/ripr/reports/preview-promotion-typescript-boundary-gap.json",
            "--out-md",
            "target/ripr/reports/preview-promotion-typescript-boundary-gap.md",
        ])),
        Ok(PolicyPreviewPromotionOptions {
            root: ".".to_string(),
            root_explicit: true,
            language: "typescript".to_string(),
            candidate_class: "boundary_gap".to_string(),
            evidence: Some(PathBuf::from(
                "target/ripr/reports/preview-promotion-evidence.json"
            )),
            out: PathBuf::from(
                "target/ripr/reports/preview-promotion-typescript-boundary-gap.json"
            ),
            out_md: PathBuf::from(
                "target/ripr/reports/preview-promotion-typescript-boundary-gap.md"
            ),
        })
    );
    assert_eq!(
        parse_policy_preview_promotion_options(&args(&[
            "--language",
            "python",
            "--class",
            "boundary_gap",
        ])),
        Ok(PolicyPreviewPromotionOptions {
            root: ".".to_string(),
            root_explicit: false,
            language: "python".to_string(),
            candidate_class: "boundary_gap".to_string(),
            evidence: None,
            out: PathBuf::from("target/ripr/reports/preview-promotion-python-boundary-gap.json"),
            out_md: PathBuf::from("target/ripr/reports/preview-promotion-python-boundary-gap.md"),
        })
    );
}
#[test]
fn policy_waiver_aging_parses_option_surface() {
    assert_eq!(
        parse_policy_waiver_aging_options(&args(&[
            "--root",
            ".",
            "--ledger",
            "target/ripr/reports/pr-evidence-ledger.json",
            "--history",
            ".ripr/pr-evidence-ledger.jsonl",
            "--out",
            "target/ripr/reports/waiver-aging.json",
            "--out-md",
            "target/ripr/reports/waiver-aging.md",
        ])),
        Ok(PolicyWaiverAgingOptions {
            root: ".".to_string(),
            root_explicit: true,
            ledger: Some(PathBuf::from("target/ripr/reports/pr-evidence-ledger.json")),
            history: Some(PathBuf::from(".ripr/pr-evidence-ledger.jsonl")),
            out: PathBuf::from("target/ripr/reports/waiver-aging.json"),
            out_md: PathBuf::from("target/ripr/reports/waiver-aging.md"),
        })
    );
}
#[test]
fn policy_waiver_aging_rejects_unknown_args() {
    assert_eq!(
        parse_policy_waiver_aging_options(&args(&["--ledger", ""])),
        Err("policy waiver-aging --ledger requires a non-empty value".to_string())
    );
    assert_eq!(
        parse_policy_waiver_aging_options(&args(&["--bad"])),
        Err("unknown policy waiver-aging argument \"--bad\". Run `ripr policy waiver-aging --help`.".to_string())
    );
}
#[test]
fn policy_suppression_health_parses_option_surface() {
    assert_eq!(
        parse_policy_suppression_health_options(&args(&[
            "--root",
            ".",
            "--manifest",
            ".ripr/suppressions.toml",
            "--out",
            "target/ripr/reports/suppression-health.json",
            "--out-md",
            "target/ripr/reports/suppression-health.md",
        ])),
        Ok(PolicySuppressionHealthOptions {
            root: PathBuf::from("."),
            root_explicit: true,
            manifest: PathBuf::from(".ripr/suppressions.toml"),
            manifest_explicit: true,
            out: PathBuf::from("target/ripr/reports/suppression-health.json"),
            out_md: PathBuf::from("target/ripr/reports/suppression-health.md"),
        })
    );
}
#[test]
fn policy_suppression_health_rejects_unknown_args() {
    assert_eq!(
        parse_policy_suppression_health_options(&args(&["--manifest", ""])),
        Err("policy suppression-health --manifest requires a non-empty value".to_string())
    );
    assert_eq!(
        parse_policy_suppression_health_options(&args(&["--bad"])),
        Err("unknown policy suppression-health argument \"--bad\". Run `ripr policy suppression-health --help`.".to_string())
    );
}
#[test]
fn policy_readiness_command_writes_reports() -> Result<(), String> {
    let dir = unique_command_test_dir("policy-readiness");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create policy dir: {err}"))?;
    let gate = dir.join("gate-decision.json");
    let baseline = dir.join("baseline-debt-delta.json");
    let out = dir.join("policy-readiness.json");
    let out_md = dir.join("policy-readiness.md");
    std::fs::write(
        &gate,
        r#"{
              "schema_version": "0.1",
              "status": "advisory",
              "mode": "visible-only",
              "summary": {"blocking": 0, "acknowledged": 0, "advisory": 1, "suppressed": 0, "not_applicable": 0},
              "decisions": [{
                "decision": "advisory",
                "language": "typescript",
                "language_status": "preview",
                "static_limit_kind": "dynamic_dispatch"
              }]
            }"#,
    )
    .map_err(|err| format!("write gate: {err}"))?;
    std::fs::write(
        &baseline,
        r#"{
              "schema_version": "0.1",
              "kind": "baseline_debt_delta",
              "delta": {"still_present": 1, "resolved": 0, "new_policy_eligible": 0, "acknowledged": 0, "suppressed": 0, "stale_baseline_entry": 0, "invalid_baseline_entry": 0, "missing_current_input": 0}
            }"#,
    )
    .map_err(|err| format!("write baseline: {err}"))?;

    policy(&args(&[
        "readiness",
        "--gate-decision",
        &gate.display().to_string(),
        "--baseline-delta",
        &baseline.display().to_string(),
        "--out",
        &out.display().to_string(),
        "--out-md",
        &out_md.display().to_string(),
    ]))?;

    let json_text =
        std::fs::read_to_string(&out).map_err(|err| format!("read policy json: {err}"))?;
    let md_text =
        std::fs::read_to_string(&out_md).map_err(|err| format!("read policy md: {err}"))?;
    assert!(json_text.contains("\"status\": \"ready_for_baseline_check\""));
    assert!(json_text.contains("\"recommended_mode\": \"baseline-check\""));
    assert!(json_text.contains("\"preview_findings_gate_eligible\": 0"));
    assert!(json_text.contains("\"preview_findings_ripr_zero_blocking\": 0"));
    assert!(md_text.contains("# RIPR Policy Readiness"));
    assert!(md_text.contains("Recommended mode: baseline-check"));
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove policy dir: {err}"))?;
    Ok(())
}
/// #14311: a supplied gate decision that is missing, not JSON, empty, or
/// another artifact never yields a `ready_for_*` recommendation; the run
/// writes `config_error` and refuses, naming the input.
#[test]
fn policy_readiness_refuses_an_unusable_supplied_input() -> Result<(), String> {
    let dir = unique_command_test_dir("policy-readiness-unusable");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create dir: {err}"))?;
    let out = dir.join("policy-readiness.json");
    let out_md = dir.join("policy-readiness.md");
    let gate = dir.join("gate-decision.json");
    for body in [
        None,
        Some("not json {"),
        Some("{}"),
        Some("[]"),
        Some(r#"{"schema":"ripr.other","x":1}"#),
    ] {
        if gate.exists() {
            std::fs::remove_file(&gate).map_err(|err| format!("remove gate: {err}"))?;
        }
        if let Some(body) = body {
            std::fs::write(&gate, body).map_err(|err| format!("write gate: {err}"))?;
        }
        let Err(err) = policy(&args(&[
            "readiness",
            "--gate-decision",
            &gate.display().to_string(),
            "--out",
            &out.display().to_string(),
            "--out-md",
            &out_md.display().to_string(),
        ])) else {
            return Err(format!("gate decision {body:?} must be refused"));
        };
        assert!(
            err.contains("policy readiness could not use 1 supplied input")
                && err.contains("gate-decision.json")
                && err.contains("written as `config_error`"),
            "{body:?}: {err}"
        );
        let report: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(&out).map_err(|err| format!("read report: {err}"))?,
        )
        .map_err(|err| format!("parse report: {err}"))?;
        assert_eq!(report["status"], "config_error", "{body:?}");
    }
    // Another artifact's `kind` is refused on the input it was passed to.
    let baseline = dir.join("baseline-debt-delta.json");
    std::fs::write(
        &baseline,
        r#"{"schema_version":"0.1","kind":"waiver_aging","delta":{"still_present":0}}"#,
    )
    .map_err(|err| format!("write baseline: {err}"))?;
    let Err(err) = policy(&args(&[
        "readiness",
        "--baseline-delta",
        &baseline.display().to_string(),
        "--out",
        &out.display().to_string(),
        "--out-md",
        &out_md.display().to_string(),
    ])) else {
        return Err(
            "a waiver-aging document passed as --baseline-delta must be refused".to_string(),
        );
    };
    assert!(
        err.contains("its kind is `waiver_aging`, expected `baseline_debt_delta`"),
        "{err}"
    );
    // Discriminating control: a real gate decision still completes.
    std::fs::write(
        &gate,
        r#"{"schema_version":"0.1","status":"advisory","mode":"visible-only","summary":{"blocking":0,"acknowledged":0,"advisory":0,"suppressed":0,"not_applicable":0},"decisions":[]}"#,
    )
    .map_err(|err| format!("write gate: {err}"))?;
    policy(&args(&[
        "readiness",
        "--gate-decision",
        &gate.display().to_string(),
        "--out",
        &out.display().to_string(),
        "--out-md",
        &out_md.display().to_string(),
    ]))?;
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove dir: {err}"))?;
    Ok(())
}
#[test]
fn policy_operations_command_writes_reports() -> Result<(), String> {
    let dir = unique_command_test_dir("policy-operations");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create operations dir: {err}"))?;
    let readiness = dir.join("policy-readiness.json");
    let waiver = dir.join("waiver-aging.json");
    let suppression = dir.join("suppression-health.json");
    let baseline = dir.join("baseline-debt-delta.json");
    let gate = dir.join("gate-decision.json");
    let out = dir.join("policy-operations.json");
    let out_md = dir.join("policy-operations.md");
    std::fs::write(
        &readiness,
        r#"{
              "schema_version": "0.1",
              "kind": "policy_readiness",
              "status": "ready_for_acknowledgeable",
              "next_policy_action": "Review baseline blockers before baseline-check.",
              "preview_evidence_boundary": {
                "state": "healthy",
                "preview_languages": ["typescript"],
                "preview_findings_visible": 1,
                "preview_findings_gate_eligible": 0,
                "preview_findings_ripr_zero_blocking": 0,
                "preview_findings_calibrated_confidence": 0,
                "missing_language_status": 0,
                "static_limits_seen": 1
              }
            }"#,
    )
    .map_err(|err| format!("write readiness: {err}"))?;
    std::fs::write(
        &waiver,
        r#"{"schema_version":"0.1","kind":"waiver_aging","status":"advisory","summary":{"waiver_count":1}}"#,
    )
    .map_err(|err| format!("write waiver: {err}"))?;
    std::fs::write(
        &suppression,
        r#"{"schema_version":"0.1","kind":"suppression_health","status":"healthy","summary":{"warnings":0,"config_errors":0}}"#,
    )
    .map_err(|err| format!("write suppression: {err}"))?;
    std::fs::write(
        &baseline,
        r#"{
              "schema_version": "0.1",
              "kind": "baseline_debt_delta",
              "delta": {"still_present": 1, "resolved": 0, "new_policy_eligible": 0, "acknowledged": 0, "suppressed": 0, "stale_baseline_entry": 1, "invalid_baseline_entry": 0, "missing_current_input": 0}
            }"#,
    )
    .map_err(|err| format!("write baseline: {err}"))?;
    std::fs::write(
        &gate,
        r#"{"schema_version":"0.1","kind":"gate_decision","status":"advisory","mode":"visible-only"}"#,
    )
    .map_err(|err| format!("write gate: {err}"))?;

    policy(&args(&[
        "operations",
        "--policy-readiness",
        &readiness.display().to_string(),
        "--waiver-aging",
        &waiver.display().to_string(),
        "--suppression-health",
        &suppression.display().to_string(),
        "--baseline-delta",
        &baseline.display().to_string(),
        "--gate-decision",
        &gate.display().to_string(),
        "--out",
        &out.display().to_string(),
        "--out-md",
        &out_md.display().to_string(),
    ]))?;

    let json_text =
        std::fs::read_to_string(&out).map_err(|err| format!("read operations json: {err}"))?;
    let md_text =
        std::fs::read_to_string(&out_md).map_err(|err| format!("read operations md: {err}"))?;
    assert!(json_text.contains("\"kind\": \"policy_operations\""));
    assert!(json_text.contains("\"current_policy_ceiling\": \"ready_for_acknowledgeable\""));
    assert!(json_text.contains("\"mode\": \"acknowledgeable\""));
    assert!(json_text.contains("\"mode\": \"baseline-check\""));
    assert!(json_text.contains("\"baseline_stale_entries\""));
    assert!(md_text.contains("# RIPR Policy Operations"));
    assert!(md_text.contains("Current ceiling: ready_for_acknowledgeable"));
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove operations dir: {err}"))?;
    Ok(())
}
#[test]
fn policy_history_command_writes_reports() -> Result<(), String> {
    let dir = unique_command_test_dir("policy-history");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create history dir: {err}"))?;
    let current = dir.join("policy-operations.json");
    let history = dir.join("policy-history.jsonl");
    let out = dir.join("policy-history.json");
    let out_md = dir.join("policy-history.md");
    std::fs::write(
        &current,
        r#"{
              "schema_version": "0.1",
              "kind": "policy_operations",
              "generated_at": "unix_ms:10",
              "current_policy_ceiling": "ready_for_acknowledgeable",
              "safe_to_promote_to": [
                {"mode": "visible-only", "allowed_now": true, "reason": "ok", "source_artifacts": []},
                {"mode": "acknowledgeable", "allowed_now": true, "reason": "ok", "source_artifacts": []}
              ],
              "not_safe_to_promote_to": [],
              "promotion_blockers": [],
              "input_artifacts": [
                {"kind":"baseline_delta","path":"baseline.json","status":"read"},
                {"kind":"waiver_aging","path":"waiver.json","status":"read"},
                {"kind":"suppression_health","path":"suppression.json","status":"read"},
                {"kind":"recommendation_calibration","path":"recommendation.json","status":"omitted"}
              ],
              "current": {
                "new_policy_eligible_count": 1,
                "waiver_count": 2,
                "stale_suppression_count": 0,
                "baseline_still_present": 4,
                "baseline_resolved": 1
              }
            }"#,
    )
    .map_err(|err| format!("write current: {err}"))?;
    let history_text = r#"{"generated_at":"unix_ms:1","current_policy_ceiling":"ready_for_visible_only","recommended_mode":"visible-only","baseline_health":"healthy","waiver_health":"healthy","suppression_health":"healthy","calibration_health":"not_ready","preview_boundary_state":"healthy","new_policy_eligible_count":1,"waiver_count":2,"stale_suppression_count":0,"baseline_still_present":5,"baseline_resolved":0}
"#;
    std::fs::write(&history, history_text).map_err(|err| format!("write history: {err}"))?;

    policy(&args(&[
        "history",
        "--current",
        &current.display().to_string(),
        "--history",
        &history.display().to_string(),
        "--commit",
        "HEAD",
        "--pr-number",
        "123",
        "--out",
        &out.display().to_string(),
        "--out-md",
        &out_md.display().to_string(),
    ]))?;

    let json_text =
        std::fs::read_to_string(&out).map_err(|err| format!("read history json: {err}"))?;
    let md_text =
        std::fs::read_to_string(&out_md).map_err(|err| format!("read history md: {err}"))?;
    assert!(json_text.contains("\"kind\": \"policy_history\""));
    assert!(json_text.contains("\"readiness_improved\": true"));
    assert!(json_text.contains("\"example_append_record\""));
    assert!(md_text.contains("# RIPR Policy History"));
    assert!(md_text.contains("Readiness: improved"));
    assert_eq!(
        std::fs::read_to_string(&history).map_err(|err| format!("read history: {err}"))?,
        history_text
    );
    assert!(
        !dir.join("produced.jsonl").exists(),
        "default policy history must not write JSONL without --out-jsonl"
    );
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove history dir: {err}"))?;
    Ok(())
}
#[test]
fn policy_history_out_jsonl_is_opt_in_and_feeds_non_null_trend() -> Result<(), String> {
    let dir = unique_command_test_dir("policy-history-jsonl");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create history dir: {err}"))?;
    let current = dir.join("policy-operations.json");
    let jsonl = dir.join("policy-history.jsonl");
    let first_out = dir.join("first.json");
    let first_md = dir.join("first.md");
    let second_out = dir.join("second.json");
    let second_md = dir.join("second.md");
    std::fs::write(
        &current,
        r#"{
              "schema_version": "0.1",
              "kind": "policy_operations",
              "generated_at": "unix_ms:10",
              "current_policy_ceiling": "ready_for_acknowledgeable",
              "safe_to_promote_to": [
                {"mode": "visible-only", "allowed_now": true, "reason": "ok", "source_artifacts": []},
                {"mode": "acknowledgeable", "allowed_now": true, "reason": "ok", "source_artifacts": []}
              ],
              "not_safe_to_promote_to": [],
              "promotion_blockers": [],
              "input_artifacts": [
                {"kind":"baseline_delta","path":"baseline.json","status":"read"},
                {"kind":"waiver_aging","path":"waiver.json","status":"read"},
                {"kind":"suppression_health","path":"suppression.json","status":"read"},
                {"kind":"recommendation_calibration","path":"recommendation.json","status":"omitted"}
              ],
              "current": {
                "new_policy_eligible_count": 1,
                "waiver_count": 2,
                "stale_suppression_count": 0,
                "baseline_still_present": 4,
                "baseline_resolved": 1
              }
            }"#,
    )
    .map_err(|err| format!("write current: {err}"))?;

    policy(&args(&[
        "history",
        "--current",
        &current.display().to_string(),
        "--commit",
        "HEAD",
        "--pr-number",
        "1",
        "--out",
        &first_out.display().to_string(),
        "--out-md",
        &first_md.display().to_string(),
        "--out-jsonl",
        &jsonl.display().to_string(),
    ]))?;

    let first_json =
        std::fs::read_to_string(&first_out).map_err(|err| format!("read first json: {err}"))?;
    assert!(
        first_json.contains("\"history_not_supplied\"")
            || first_json.contains("\"direction\": \"unknown\""),
        "first snapshot without history stays unknown: {first_json}"
    );
    let produced =
        std::fs::read_to_string(&jsonl).map_err(|err| format!("read produced jsonl: {err}"))?;
    let first_line = produced
        .lines()
        .next()
        .ok_or_else(|| "produced jsonl must have one line".to_string())?;
    assert!(
        !first_line.contains("\"kind\""),
        "policy history jsonl is a snapshot, not the full report: {first_line}"
    );

    policy(&args(&[
        "history",
        "--current",
        &current.display().to_string(),
        "--history",
        &jsonl.display().to_string(),
        "--commit",
        "HEAD",
        "--pr-number",
        "2",
        "--out",
        &second_out.display().to_string(),
        "--out-md",
        &second_md.display().to_string(),
        "--out-jsonl",
        &jsonl.display().to_string(),
    ]))?;

    let second_json =
        std::fs::read_to_string(&second_out).map_err(|err| format!("read second json: {err}"))?;
    assert!(
        second_json.contains("\"entries\": 2"),
        "history from --out-jsonl must populate entries: {second_json}"
    );
    assert!(
        second_json.contains("\"direction\": \"unchanged\""),
        "supplied history must populate trend, not unknown: {second_json}"
    );
    let appended =
        std::fs::read_to_string(&jsonl).map_err(|err| format!("read appended jsonl: {err}"))?;
    let lines: Vec<&str> = appended.lines().filter(|line| !line.is_empty()).collect();
    assert_eq!(lines.len(), 2, "second --out-jsonl must append: {appended}");
    assert_eq!(
        lines[0], first_line,
        "append must preserve the prior record"
    );
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove history dir: {err}"))?;
    Ok(())
}
#[test]
fn policy_history_out_jsonl_refuses_unavailable_current() -> Result<(), String> {
    let dir = unique_command_test_dir("policy-history-jsonl-refuse");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create history dir: {err}"))?;
    let current = dir.join("missing-policy-operations.json");
    let jsonl = dir.join("policy-history.jsonl");
    let out = dir.join("policy-history.json");
    let out_md = dir.join("policy-history.md");
    let error = match policy(&args(&[
        "history",
        "--current",
        &current.display().to_string(),
        "--out",
        &out.display().to_string(),
        "--out-md",
        &out_md.display().to_string(),
        "--out-jsonl",
        &jsonl.display().to_string(),
    ])) {
        Err(error) => error,
        Ok(()) => return Err("unavailable current must refuse --out-jsonl".to_string()),
    };
    assert!(
        error.contains("refuses to append"),
        "expected refuse error, got {error}"
    );
    assert!(
        !jsonl.exists(),
        "unavailable current must not produce a durable JSONL line"
    );
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove history dir: {err}"))?;
    Ok(())
}
#[test]
fn policy_promotion_command_writes_reports() -> Result<(), String> {
    let dir = unique_command_test_dir("policy-promotion");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create promotion dir: {err}"))?;
    let operations = dir.join("policy-operations.json");
    let history = dir.join("policy-history.json");
    let out = dir.join("policy-promotion-baseline-check.json");
    let out_md = dir.join("policy-promotion-baseline-check.md");
    std::fs::write(
        &operations,
        r#"{
              "schema_version": "0.1",
              "kind": "policy_operations",
              "current_policy_ceiling": "ready_for_acknowledgeable",
              "safe_to_promote_to": [
                {"mode": "visible-only", "allowed_now": true, "reason": "visible ok", "source_artifacts": []},
                {"mode": "acknowledgeable", "allowed_now": true, "reason": "ack ok", "source_artifacts": []}
              ],
              "not_safe_to_promote_to": [
                {"mode": "baseline-check", "allowed_now": false, "reason": "baseline-check is blocked", "blockers": ["Review stale baseline entries."]}
              ],
              "promotion_blockers": [
                {
                  "kind": "baseline_stale_entries",
                  "severity": "warning",
                  "message": "Baseline contains stale entries.",
                  "target_modes": ["baseline-check"],
                  "source_artifact": "baseline-debt-delta.json",
                  "repair_action": "Run shrink-only baseline review."
                }
              ],
              "baseline_actions": ["Run shrink-only baseline review."],
              "waiver_actions": [],
              "suppression_actions": [],
              "calibration_actions": [],
              "preview_boundary_actions": ["Keep preview evidence advisory."],
              "warnings": [],
              "unknowns": [],
              "input_artifacts": []
            }"#,
    )
    .map_err(|err| format!("write operations: {err}"))?;
    std::fs::write(
        &history,
        r#"{"schema_version":"0.1","kind":"policy_history","history_summary":{"entries":1}}"#,
    )
    .map_err(|err| format!("write history: {err}"))?;

    policy(&args(&[
        "promote",
        "--to",
        "baseline-check",
        "--operations",
        &operations.display().to_string(),
        "--history",
        &history.display().to_string(),
        "--out",
        &out.display().to_string(),
        "--out-md",
        &out_md.display().to_string(),
    ]))?;

    let json_text =
        std::fs::read_to_string(&out).map_err(|err| format!("read promotion json: {err}"))?;
    let md_text =
        std::fs::read_to_string(&out_md).map_err(|err| format!("read promotion md: {err}"))?;
    assert!(json_text.contains("\"kind\": \"policy_promotion_packet\""));
    assert!(json_text.contains("\"target_mode\": \"baseline-check\""));
    assert!(json_text.contains("\"allowed_now\": false"));
    assert!(json_text.contains("Run shrink-only baseline review."));
    assert!(md_text.contains("# RIPR Policy Promotion Packet"));
    assert!(md_text.contains("Allowed now: no"));
    assert_eq!(
        std::fs::read_to_string(&history).map_err(|err| format!("read history: {err}"))?,
        r#"{"schema_version":"0.1","kind":"policy_history","history_summary":{"entries":1}}"#
    );
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove promotion dir: {err}"))?;
    Ok(())
}
#[test]
fn policy_preview_promotion_command_writes_reports() -> Result<(), String> {
    let dir = unique_command_test_dir("policy-preview-promotion");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create preview promotion dir: {err}"))?;
    let evidence = dir.join("preview-promotion-evidence.json");
    let out = dir.join("preview-promotion-typescript-boundary-gap.json");
    let out_md = dir.join("preview-promotion-typescript-boundary-gap.md");
    let evidence_text = r#"{
          "language": "typescript",
          "language_status": "preview",
          "candidate_class": "boundary_gap",
          "supplied_evidence": ["fixture_corpus_coverage"],
          "static_limit_exclusions": true
        }"#;
    std::fs::write(&evidence, evidence_text)
        .map_err(|err| format!("write preview evidence: {err}"))?;

    policy(&args(&[
        "preview-promote",
        "--language",
        "typescript",
        "--class",
        "boundary_gap",
        "--evidence",
        &evidence.display().to_string(),
        "--out",
        &out.display().to_string(),
        "--out-md",
        &out_md.display().to_string(),
    ]))?;

    let json_text = std::fs::read_to_string(&out)
        .map_err(|err| format!("read preview promotion json: {err}"))?;
    let md_text = std::fs::read_to_string(&out_md)
        .map_err(|err| format!("read preview promotion md: {err}"))?;
    assert!(json_text.contains("\"kind\": \"preview_evidence_promotion_packet\""));
    assert!(json_text.contains("\"language_status\": \"preview\""));
    assert!(json_text.contains("\"allowed_now\": false"));
    assert!(json_text.contains("\"fixture_corpus_coverage\""));
    assert!(json_text.contains("\"recommendation_calibration\""));
    assert!(json_text.contains("\"may_fail_check\": false"));
    assert!(md_text.contains("# RIPR Preview Evidence Promotion Packet"));
    assert!(md_text.contains("Allowed now: no"));
    assert!(md_text.contains("may fail check: no"));
    assert_eq!(
        std::fs::read_to_string(&evidence)
            .map_err(|err| format!("read preview evidence: {err}"))?,
        evidence_text
    );
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove preview promotion dir: {err}"))?;
    Ok(())
}
#[test]
fn policy_waiver_aging_command_writes_reports() -> Result<(), String> {
    let dir = unique_command_test_dir("waiver-aging");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create waiver dir: {err}"))?;
    let ledger = dir.join("pr-evidence-ledger.json");
    let history = dir.join("pr-evidence-ledger.jsonl");
    let out = dir.join("waiver-aging.json");
    let out_md = dir.join("waiver-aging.md");
    let ledger_text = r#"{
          "schema_version": "0.1",
          "kind": "pr_evidence_ledger",
          "pr": {"number": "10"},
          "top_repair_route": {"seam_id": "seam-a", "path": "src/lib.rs"},
          "waivers": [{
            "label": "ripr-waive",
            "canonical_gap_id": "gap-a",
            "seam_id": "seam-a",
            "age_prs": 1,
            "age_days": 7,
            "reason": "accepted for this PR",
            "still_visible": true
          }]
        }"#;
    std::fs::write(&ledger, ledger_text).map_err(|err| format!("write ledger: {err}"))?;
    let history_text = serde_json::to_string(
        &serde_json::from_str::<serde_json::Value>(ledger_text)
            .map_err(|err| format!("parse ledger fixture: {err}"))?,
    )
    .map_err(|err| format!("compact history fixture: {err}"))?;
    std::fs::write(&history, format!("{history_text}\n"))
        .map_err(|err| format!("write history: {err}"))?;

    policy(&args(&[
        "waiver-aging",
        "--ledger",
        &ledger.display().to_string(),
        "--history",
        &history.display().to_string(),
        "--out",
        &out.display().to_string(),
        "--out-md",
        &out_md.display().to_string(),
    ]))?;

    let json_text =
        std::fs::read_to_string(&out).map_err(|err| format!("read waiver json: {err}"))?;
    let md_text =
        std::fs::read_to_string(&out_md).map_err(|err| format!("read waiver md: {err}"))?;
    assert!(json_text.contains("\"kind\": \"waiver_aging\""));
    assert!(json_text.contains("\"status\": \"advisory\""));
    assert!(json_text.contains("\"candidate_for_focused_test\": true"));
    assert!(json_text.contains("\"warnings\": []"));
    assert!(md_text.contains("# RIPR Waiver Aging"));
    assert!(md_text.contains("Repeated waiver is not a failure."));
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove waiver dir: {err}"))?;
    Ok(())
}
#[test]
fn policy_suppression_health_command_writes_reports() -> Result<(), String> {
    let dir = unique_command_test_dir("suppression-health");
    let ripr_dir = dir.join(".ripr");
    std::fs::create_dir_all(&ripr_dir).map_err(|err| format!("create suppression dir: {err}"))?;
    let manifest = ripr_dir.join("suppressions.toml");
    let out = dir.join("suppression-health.json");
    let out_md = dir.join("suppression-health.md");
    std::fs::write(
        &manifest,
        r#"schema_version = 1

[[suppressions]]
kind = "exposure_gap"
finding_id = "probe:src/pricing.rs:88:predicate"
owner = "billing"
reason = "accepted durable policy exception"
scope = "seam:pricing::threshold"
created_at = "2026-01-01"
last_seen = "2026-05-01"
expected_visibility = "suppressed_visible"
static_class = "weakly_exposed"
language = "rust"
"#,
    )
    .map_err(|err| format!("write suppression manifest: {err}"))?;

    policy(&args(&[
        "suppression-health",
        "--root",
        &dir.display().to_string(),
        "--manifest",
        ".ripr/suppressions.toml",
        "--out",
        &out.display().to_string(),
        "--out-md",
        &out_md.display().to_string(),
    ]))?;

    let json_text = std::fs::read_to_string(&out)
        .map_err(|err| format!("read suppression health json: {err}"))?;
    let md_text = std::fs::read_to_string(&out_md)
        .map_err(|err| format!("read suppression health md: {err}"))?;
    assert!(json_text.contains("\"kind\": \"suppression_health\""));
    assert!(json_text.contains("\"status\": \"warning\""));
    assert!(json_text.contains("\"still_visible\": true"));
    assert!(md_text.contains("# RIPR Suppression Health"));
    assert!(md_text.contains("Suppressed findings remain visible"));
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove suppression dir: {err}"))?;
    Ok(())
}
#[test]
fn policy_suppression_health_command_treats_missing_manifest_as_no_suppressions()
-> Result<(), String> {
    let dir = unique_command_test_dir("suppression-health-missing");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create suppression dir: {err}"))?;
    let out = dir.join("suppression-health.json");
    let out_md = dir.join("suppression-health.md");

    policy(&args(&[
        "suppression-health",
        "--root",
        &dir.display().to_string(),
        "--out",
        &out.display().to_string(),
        "--out-md",
        &out_md.display().to_string(),
    ]))?;

    let json_text = std::fs::read_to_string(&out)
        .map_err(|err| format!("read suppression health json: {err}"))?;
    assert!(json_text.contains("\"status\": \"no_suppressions\""));
    assert!(json_text.contains("\"suppressions\": 0"));
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove suppression dir: {err}"))?;
    Ok(())
}
#[test]
fn policy_suppression_health_rejects_missing_root_without_writing() -> Result<(), String> {
    let dir = unique_command_test_dir("suppression-health-no-root");
    let out = dir.join("suppression-health.json");
    let out_md = dir.join("suppression-health.md");
    let missing = dir.join("does-not-exist");

    let err = policy(&args(&[
        "suppression-health",
        "--root",
        &missing.display().to_string(),
        "--out",
        &out.display().to_string(),
        "--out-md",
        &out_md.display().to_string(),
    ]))
    .err()
    .ok_or_else(|| "missing --root must fail".to_string())?;

    assert!(err.contains("does not exist"), "{err}");
    assert!(err.contains("does-not-exist"), "{err}");
    assert!(
        !out.exists() && !out_md.exists(),
        "no report may be written"
    );
    Ok(())
}
#[test]
fn policy_suppression_health_rejects_file_root_without_writing() -> Result<(), String> {
    let dir = unique_command_test_dir("suppression-health-file-root");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create suppression dir: {err}"))?;
    let root_file = dir.join("root-file");
    std::fs::write(&root_file, "not a directory")
        .map_err(|err| format!("write root file: {err}"))?;
    let out = dir.join("suppression-health.json");
    let out_md = dir.join("suppression-health.md");

    let result = policy(&args(&[
        "suppression-health",
        "--root",
        &root_file.display().to_string(),
        "--out",
        &out.display().to_string(),
        "--out-md",
        &out_md.display().to_string(),
    ]));
    let reports_written = out.exists() || out_md.exists();
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove suppression dir: {err}"))?;

    let err = result
        .err()
        .ok_or_else(|| "file --root must fail".to_string())?;
    assert!(err.contains("is not a directory"), "{err}");
    assert!(err.contains("root-file"), "{err}");
    assert!(!reports_written, "no report may be written");
    Ok(())
}
#[test]
fn pr_evidence_ledger_parses_option_surface() {
    assert_eq!(
        parse_pr_evidence_ledger_options(&args(&[
            "--pr-number",
            "123",
            "--base",
            "base",
            "--head",
            "head",
            "--label",
            "ripr-waive",
            "--gate",
            "target/ripr/reports/gate-decision.json",
            "--baseline-delta",
            "target/ripr/reports/baseline-debt-delta.json",
            "--zero-status",
            "target/ripr/reports/ripr-zero-status.json",
            "--pr-guidance",
            "target/ripr/review/comments.json",
            "--gap-ledger",
            "target/ripr/reports/gap-decision-ledger.json",
            "--recommendation-calibration",
            "target/ripr/reports/recommendation-calibration.json",
            "--agent-receipt",
            "target/ripr/reports/agent-receipt.json",
            "--coverage",
            "target/ripr/reports/coverage-summary.json",
            "--history",
            ".ripr/pr-evidence-ledger.jsonl",
            "--out",
            "target/ripr/reports/pr-evidence-ledger.json",
            "--out-md",
            "target/ripr/reports/pr-evidence-ledger.md",
        ])),
        Ok(PrEvidenceLedgerOptions {
            root: PathBuf::from("."),
            root_explicit: false,
            pr_number: "123".to_string(),
            base: "base".to_string(),
            head: "head".to_string(),
            labels: vec!["ripr-waive".to_string()],
            gate: Some(PathBuf::from("target/ripr/reports/gate-decision.json")),
            baseline_delta: Some(PathBuf::from(
                "target/ripr/reports/baseline-debt-delta.json"
            )),
            zero_status: Some(PathBuf::from("target/ripr/reports/ripr-zero-status.json")),
            pr_guidance: Some(PathBuf::from("target/ripr/review/comments.json")),
            gap_ledger: Some(PathBuf::from(
                "target/ripr/reports/gap-decision-ledger.json"
            )),
            recommendation_calibration: Some(PathBuf::from(
                "target/ripr/reports/recommendation-calibration.json"
            )),
            agent_receipt: Some(PathBuf::from("target/ripr/reports/agent-receipt.json")),
            coverage: Some(PathBuf::from("target/ripr/reports/coverage-summary.json")),
            history: Some(PathBuf::from(".ripr/pr-evidence-ledger.jsonl")),
            out: PathBuf::from("target/ripr/reports/pr-evidence-ledger.json"),
            out_md: PathBuf::from("target/ripr/reports/pr-evidence-ledger.md"),
            out_jsonl: None,
        })
    );
}
#[test]
fn pr_evidence_ledger_requires_identity_and_evidence() {
    assert_eq!(pr_ledger(&args(&[])), Ok(()));
    assert_eq!(
        pr_ledger(&args(&["record"])),
        Err(
            "pr-ledger record requires at least one of --gate, --baseline-delta, --zero-status, --pr-guidance, or --gap-ledger"
                .to_string()
        )
    );
    assert_eq!(
        pr_ledger(&args(&["unknown"])),
        Err("unknown pr-ledger subcommand \"unknown\". Accepted: record.".to_string())
    );
    assert_eq!(
        parse_pr_evidence_ledger_options(&args(&[
            "--pr-number",
            "123",
            "--base",
            "base",
            "--head",
            "head"
        ])),
        Err(
            "pr-ledger record requires at least one of --gate, --baseline-delta, --zero-status, --pr-guidance, or --gap-ledger"
                .to_string()
        )
    );
    assert_eq!(
        parse_pr_evidence_ledger_options(&args(&[
            "--pr-number",
            "123",
            "--base",
            "base",
            "--head",
            "head",
            "--gap-ledger",
            "gap-ledger.json",
        ]))
        .map(|options| options.gap_ledger),
        Ok(Some(PathBuf::from("gap-ledger.json")))
    );
    assert_eq!(
        parse_pr_evidence_ledger_options(&args(&[
            "--base",
            "base",
            "--head",
            "head",
            "--gate",
            "gate.json"
        ])),
        Err(PR_LEDGER_REQUIRES_PR_NUMBER.to_string())
    );
    assert_eq!(
        parse_pr_evidence_ledger_options(&args(&[
            "--pr-number",
            "",
            "--base",
            "base",
            "--head",
            "head",
            "--gate",
            "gate.json"
        ])),
        Err("pr-ledger record --pr-number requires a non-empty value".to_string())
    );
    assert_eq!(
        parse_pr_evidence_ledger_options(&args(&["--bad"])),
        Err(
            "unknown pr-ledger record argument \"--bad\". Run `ripr pr-ledger record --help`."
                .to_string()
        )
    );
    assert_eq!(
        parse_pr_evidence_ledger_options(&args(&[
            "--pr-number",
            "123",
            "--base",
            "base",
            "--head",
            "head",
            "--gap-ledger",
            "gap-ledger.json",
            "--out-jsonl",
            ".ripr/pr-evidence-ledger.jsonl",
        ]))
        .map(|options| options.out_jsonl),
        Ok(Some(PathBuf::from(".ripr/pr-evidence-ledger.jsonl")))
    );
    assert_eq!(
        parse_pr_evidence_ledger_options(&args(&[
            "--pr-number",
            "123",
            "--base",
            "base",
            "--head",
            "head",
            "--gap-ledger",
            "gap-ledger.json",
            "--out",
            "ledger.json",
            "--out-jsonl",
            "ledger.json",
        ]))
        .map(|options| options.out_jsonl),
        // Parsing keeps the typed spellings; the collision is judged on the
        // anchored destinations (`refuse_pr_ledger_output_naming_input`).
        Ok(Some(PathBuf::from("ledger.json")))
    );
    let parsed = parse_pr_evidence_ledger_options(&args(&[
        "--pr-number",
        "123",
        "--base",
        "base",
        "--head",
        "head",
        "--gap-ledger",
        "gap-ledger.json",
        "--out",
        "ledger.json",
        "--out-jsonl",
        "ledger.json",
    ]));
    assert_eq!(parsed.as_ref().err(), None);
    let Some(identical) = parsed.ok() else {
        return;
    };
    assert_eq!(
        refuse_pr_ledger_output_naming_input(&identical),
        Err(
            "pr-ledger record --out-jsonl must not be the same path as --out, --out-md, or an evidence input"
                .to_string()
        )
    );
    // A different anchored destination is not a collision.
    let moved = PrEvidenceLedgerOptions {
        out: PathBuf::from("/foreign/ledger.json"),
        out_jsonl: Some(PathBuf::from("/repo/ledger.json")),
        ..identical
    };
    assert_eq!(refuse_pr_ledger_output_naming_input(&moved), Ok(()));
    assert_eq!(
        parse_pr_evidence_ledger_options(&args(&[
            "--pr-number",
            "123",
            "--base",
            "base",
            "--head",
            "head",
            "--gap-ledger",
            "gap-ledger.json",
            "--out",
            "./ledger.json",
            "--out-jsonl",
            "ledger.json",
        ]))
        .and_then(|options| refuse_pr_ledger_output_naming_input(&options)),
        Err(
            "pr-ledger record --out-jsonl must not be the same path as --out, --out-md, or an evidence input"
                .to_string()
        )
    );
    assert_eq!(
        parse_pr_evidence_ledger_options(&args(&[
            "--pr-number",
            "123",
            "--base",
            "base",
            "--head",
            "head",
            "--gap-ledger",
            "gap-ledger.json",
            "--out-jsonl",
            "gap-ledger.json",
        ]))
        .and_then(|options| refuse_pr_ledger_output_naming_input(&options)),
        Err(
            "pr-ledger record --out-jsonl must not be the same path as --out, --out-md, or an evidence input"
                .to_string()
        )
    );
    assert_eq!(
        parse_pr_evidence_ledger_options(&args(&[
            "--pr-number",
            "123",
            "--base",
            "base",
            "--head",
            "head",
            "--gap-ledger",
            "gap-ledger.json",
            "--history",
            ".ripr/pr-evidence-ledger.jsonl",
            "--out-jsonl",
            ".ripr/pr-evidence-ledger.jsonl",
        ]))
        .map(|options| options.out_jsonl),
        Ok(Some(PathBuf::from(".ripr/pr-evidence-ledger.jsonl")))
    );
}
#[test]
fn pr_comments_plan_parses_option_surface() {
    assert_eq!(
        parse_pr_comments_plan_options(&args(&[
            "--root",
            ".",
            "--pr-guidance",
            "target/ripr/review/comments.json",
            "--existing-comments",
            "target/ripr/review/existing-comments.json",
            "--mode",
            "inline",
            "--pull-request",
            "123",
            "--event-name",
            "pull_request",
            "--head-repo",
            "EffortlessMetrics/ripr",
            "--base-repo",
            "EffortlessMetrics/ripr",
            "--token-available",
            "--no-write-permission",
            "--max-inline-comments",
            "2",
            "--out",
            "target/ripr/review/comment-publish-plan.json",
            "--out-md",
            "target/ripr/review/comment-publish-plan.md",
        ])),
        Ok(PrCommentsPlanOptions {
            root: ".".to_string(),
            root_explicit: true,
            pr_guidance: Some(PathBuf::from("target/ripr/review/comments.json")),
            existing_comments: Some(PathBuf::from("target/ripr/review/existing-comments.json")),
            mode: output::pr_inline_comment_publish_plan::CommentMode::Inline,
            pull_request: Some(123),
            event_name: Some("pull_request".to_string()),
            head_repo: Some("EffortlessMetrics/ripr".to_string()),
            base_repo: Some("EffortlessMetrics/ripr".to_string()),
            token_available: true,
            write_permission: false,
            max_inline_comments: 2,
            out: PathBuf::from("target/ripr/review/comment-publish-plan.json"),
            out_md: PathBuf::from("target/ripr/review/comment-publish-plan.md"),
        })
    );
}
#[test]
fn pr_comments_plan_rejects_bad_subcommands_and_options() {
    // Bare `ripr pr-comments` prints the group help and writes no plan
    // (#15985); only an explicit `plan` writes the default files.
    let json_path = "target/ripr/review/comment-publish-plan.json";
    let md_path = "target/ripr/review/comment-publish-plan.md";
    for residue in [json_path, md_path] {
        let _ = std::fs::remove_file(residue);
    }
    assert_eq!(pr_comments(&args(&[])), Ok(()));
    for residue in [json_path, md_path] {
        assert!(
            !std::path::Path::new(residue).exists(),
            "bare pr-comments must not write {residue}"
        );
    }
    assert_eq!(
        pr_comments(&args(&["publish"])),
        Err("unknown pr-comments subcommand \"publish\". Accepted: plan, existing, requests, summary.".to_string())
    );
    assert_eq!(
        parse_pr_comments_plan_options(&args(&["--mode", "post"])),
        Err("unknown pr-comments plan mode \"post\". Accepted: off, plan, inline.".to_string())
    );
    assert_eq!(
        parse_pr_comments_plan_options(&args(&["--mode", "inlin"])),
        Err(
            "unknown pr-comments plan mode \"inlin\". Did you mean `inline`? Accepted: off, plan, inline."
                .to_string()
        )
    );
    // #11146: an empty mode is named as empty (not as an unknown value
    // `""`) and says how to publish nothing.
    assert_eq!(
        parse_pr_comments_plan_options(&args(&["--mode", ""])),
        Err("pr-comments plan mode is empty; expected `off`, `plan`, or `inline` (leave `--mode` out, or pass `off`, to publish no comments)".to_string())
    );
    assert_eq!(
        parse_pr_comments_plan_options(&args(&["--pr-guidance", ""])),
        Err("pr-comments plan --pr-guidance requires a non-empty value".to_string())
    );
    assert_eq!(
        parse_pr_comments_plan_options(&args(&["--max-inline-comments", "0"])),
        Err("pr-comments plan --max-inline-comments must be greater than zero; pass a whole number of 1 or more".to_string())
    );
    assert_eq!(
        parse_pr_comments_plan_options(&args(&["--bad"])),
        Err(
            "unknown pr-comments plan argument \"--bad\". Run `ripr pr-comments plan --help`."
                .to_string()
        )
    );
}
#[test]
fn pr_comments_plan_writes_json_and_markdown_reports() -> Result<(), String> {
    let dir = unique_command_test_dir("pr-comments-plan");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;
    let comments = dir.join("comments.json");
    let out = dir.join("comment-publish-plan.json");
    let out_md = dir.join("comment-publish-plan.md");
    std::fs::write(
        &comments,
        r#"{"comments":[{"id":"ripr-review-a","dedupe_key":"ripr:a","gap_state":"actionable","placement":{"path":"src/lib.rs","line":7,"side":"RIGHT","mode":"exact_seam_line"},"reason":"add focused assertion"}],"summary_only":[],"suppressed":[]}"#,
    )
    .map_err(|err| format!("write comments: {err}"))?;

    pr_comments(&args(&[
        "plan",
        "--pr-guidance",
        &comments.display().to_string(),
        "--mode",
        "plan",
        "--out",
        &out.display().to_string(),
        "--out-md",
        &out_md.display().to_string(),
    ]))?;

    let json =
        std::fs::read_to_string(&out).map_err(|err| format!("read publish plan JSON: {err}"))?;
    let markdown = std::fs::read_to_string(&out_md)
        .map_err(|err| format!("read publish plan Markdown: {err}"))?;
    assert!(json.contains(r#""kind": "pr_inline_comment_publish_plan""#));
    assert!(json.contains(r#""planned_create": 1"#));
    assert!(markdown.contains("# RIPR Inline Comment Publish Plan"));
    assert!(markdown.contains("publishable comments: 1"));
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
#[test]
fn render_report_warnings_is_empty_without_warnings() {
    assert_eq!(render_report_warnings(&[]), "");
}
#[test]
fn render_report_warnings_names_the_missing_input() {
    // The exact stderr surface a missing-input router run must produce
    // (#9856): non-empty, count line, one line per warning, each naming
    // the input the run could not read.
    let rendered = render_report_warnings(&[
        "required baseline debt delta input missing.json is invalid: not found".to_string(),
    ]);
    assert_eq!(
        rendered,
        "Warnings: 1\nWarning: required baseline debt delta input missing.json is invalid: not found\n"
    );
    assert!(rendered.contains("missing.json"), "{rendered}");
}
#[test]
fn zero_status_missing_delta_writes_report_then_refuses() -> Result<(), String> {
    // Same as first-action (#15254): the report keeps its warnings and
    // stderr renders them, but the unreadable input refuses with exit 2.
    let dir = unique_command_test_dir("zero-status-missing-delta");
    std::fs::create_dir_all(&dir)
        .map_err(|err| format!("create zero status missing-delta dir: {err}"))?;
    let missing = dir.join("missing-delta.json");
    let out = dir.join("ripr-zero-status.json");
    let out_md = dir.join("ripr-zero-status.md");
    let refusal = zero(&args(&[
        "status",
        "--delta",
        &missing.display().to_string(),
        "--out",
        &out.display().to_string(),
        "--out-md",
        &out_md.display().to_string(),
    ]))
    .err()
    .ok_or("missing-input zero status must refuse (exit 2, #15254)")?;
    assert!(
        refusal.contains("--delta") && refusal.contains("Pass an existing file"),
        "{refusal}"
    );
    let json =
        std::fs::read_to_string(&out).map_err(|err| format!("read zero status JSON: {err}"))?;
    let value: serde_json::Value =
        serde_json::from_str(&json).map_err(|err| format!("zero status JSON must parse: {err}"))?;
    let warnings = value
        .get("warnings")
        .and_then(serde_json::Value::as_array)
        .ok_or("zero status JSON must carry a warnings array")?;
    assert!(!warnings.is_empty(), "warnings must not be empty: {json}");
    let missing_display = output::ripr_zero_status::display_path(&missing);
    assert!(
        warnings.iter().any(|warning| warning
            .as_str()
            .is_some_and(|text| text.contains(&missing_display))),
        "warnings must name the missing input {missing_display}: {json}"
    );
    let texts: Vec<String> = warnings
        .iter()
        .filter_map(serde_json::Value::as_str)
        .map(str::to_string)
        .collect();
    let rendered = render_report_warnings(&texts);
    assert!(!rendered.is_empty(), "stderr warnings must be non-empty");
    assert!(rendered.contains(&missing_display), "{rendered}");
    std::fs::remove_dir_all(&dir)
        .map_err(|err| format!("remove zero status missing-delta dir: {err}"))?;
    Ok(())
}
#[test]
fn ripr_zero_status_writes_json_and_markdown_reports() -> Result<(), String> {
    let dir = unique_command_test_dir("ripr-zero-status");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create zero status dir: {err}"))?;
    let out = dir.join("ripr-zero-status.json");
    let out_md = dir.join("ripr-zero-status.md");
    let baseline =
        repo_root().join("fixtures/boundary_gap/expected/baseline-debt-delta/mixed/baseline.json");
    let delta = repo_root()
        .join("fixtures/boundary_gap/expected/baseline-debt-delta/mixed/baseline-debt-delta.json");

    zero(&args(&[
        "status",
        "--baseline",
        &baseline.display().to_string(),
        "--delta",
        &delta.display().to_string(),
        "--out",
        &out.display().to_string(),
        "--out-md",
        &out_md.display().to_string(),
    ]))?;

    let json_text =
        std::fs::read_to_string(&out).map_err(|err| format!("read zero json: {err}"))?;
    assert!(json_text.contains("\"kind\": \"ripr_zero_status\""));
    assert!(json_text.contains("\"status\": \"advisory\""));
    assert!(json_text.contains("\"baseline_debt_delta\""));

    let markdown =
        std::fs::read_to_string(&out_md).map_err(|err| format!("read zero md: {err}"))?;
    assert!(markdown.starts_with("# RIPR Zero Status"));
    assert!(markdown.contains("Visible unresolved gaps"));

    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove zero status dir: {err}"))?;
    Ok(())
}
#[test]
fn pr_evidence_ledger_writes_json_and_markdown_reports() -> Result<(), String> {
    let dir = unique_command_test_dir("pr-evidence-ledger");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create ledger dir: {err}"))?;
    let out = dir.join("pr-evidence-ledger.json");
    let out_md = dir.join("pr-evidence-ledger.md");
    let gap_ledger = dir.join("gap-decision-ledger.json");
    let fixture = repo_root().join("fixtures/boundary_gap/expected/pr-evidence-ledger/mixed");
    std::fs::write(
        &gap_ledger,
        r#"{"gap_records":[{"gap_id":"gap:pr:cli","canonical_gap_id":"gap:rust:cli","kind":"MissingBoundaryAssertion","language":"rust","language_status":"stable","scope":"pr_local","gap_state":"actionable","policy_state":"new","repairability":"repairable","anchor":{"file":"src/cli.rs","line":7},"repair_route":{"route_kind":"AddBoundaryAssertion","assertion_shape":"assert!(cli())"},"verification_commands":["cargo xtask fixtures boundary_gap"]}]}"#,
    )
    .map_err(|err| format!("write gap ledger: {err}"))?;

    pr_ledger(&args(&[
        "record",
        "--pr-number",
        "123",
        "--base",
        "base",
        "--head",
        "head",
        "--gate",
        &fixture.join("gate-decision.json").display().to_string(),
        "--baseline-delta",
        &fixture
            .join("baseline-debt-delta.json")
            .display()
            .to_string(),
        "--zero-status",
        &fixture.join("ripr-zero-status.json").display().to_string(),
        "--pr-guidance",
        &fixture.join("comments.json").display().to_string(),
        "--gap-ledger",
        &gap_ledger.display().to_string(),
        "--agent-receipt",
        &fixture.join("agent-receipt.json").display().to_string(),
        "--history",
        &fixture.join("history.jsonl").display().to_string(),
        "--out",
        &out.display().to_string(),
        "--out-md",
        &out_md.display().to_string(),
    ]))?;

    let json_text =
        std::fs::read_to_string(&out).map_err(|err| format!("read ledger json: {err}"))?;
    assert!(json_text.contains("\"kind\": \"pr_evidence_ledger\""));
    assert!(json_text.contains("\"baseline_resolved\": 3"));
    assert!(json_text.contains("\"source\": \"gap_decision_ledger\""));
    assert!(json_text.contains("\"gap_id\": \"gap:pr:cli\""));
    let md_text =
        std::fs::read_to_string(&out_md).map_err(|err| format!("read ledger md: {err}"))?;
    assert!(md_text.contains("# RIPR PR Evidence Ledger"));
    assert!(md_text.contains("Gate: acknowledgeable / acknowledged"));
    assert!(md_text.contains("Gap decision ledger:"));
    assert!(
        !dir.join("produced.jsonl").exists(),
        "default pr-ledger record must not write JSONL without --out-jsonl"
    );

    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove ledger dir: {err}"))?;
    Ok(())
}
#[test]
fn pr_evidence_ledger_out_jsonl_is_opt_in_and_feeds_non_null_history() -> Result<(), String> {
    let dir = unique_command_test_dir("pr-evidence-ledger-jsonl");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create ledger dir: {err}"))?;
    let out = dir.join("pr-evidence-ledger.json");
    let out_md = dir.join("pr-evidence-ledger.md");
    let jsonl = dir.join("pr-evidence-ledger.jsonl");
    let second_out = dir.join("second.json");
    let second_md = dir.join("second.md");
    let gap_ledger = dir.join("gap-decision-ledger.json");
    let fixture = repo_root().join("fixtures/boundary_gap/expected/pr-evidence-ledger/mixed");
    std::fs::write(
        &gap_ledger,
        r#"{"gap_records":[{"gap_id":"gap:pr:cli","canonical_gap_id":"gap:rust:cli","kind":"MissingBoundaryAssertion","language":"rust","language_status":"stable","scope":"pr_local","gap_state":"actionable","policy_state":"new","repairability":"repairable","anchor":{"file":"src/cli.rs","line":7},"repair_route":{"route_kind":"AddBoundaryAssertion","assertion_shape":"assert!(cli())"},"verification_commands":["cargo xtask fixtures boundary_gap"]}]}"#,
    )
    .map_err(|err| format!("write gap ledger: {err}"))?;

    pr_ledger(&args(&[
        "record",
        "--pr-number",
        "1",
        "--base",
        "base",
        "--head",
        "head",
        "--gate",
        &fixture.join("gate-decision.json").display().to_string(),
        "--baseline-delta",
        &fixture
            .join("baseline-debt-delta.json")
            .display()
            .to_string(),
        "--zero-status",
        &fixture.join("ripr-zero-status.json").display().to_string(),
        "--pr-guidance",
        &fixture.join("comments.json").display().to_string(),
        "--gap-ledger",
        &gap_ledger.display().to_string(),
        "--out",
        &out.display().to_string(),
        "--out-md",
        &out_md.display().to_string(),
        "--out-jsonl",
        &jsonl.display().to_string(),
    ]))?;

    let first_json =
        std::fs::read_to_string(&out).map_err(|err| format!("read first json: {err}"))?;
    assert!(
        first_json.contains("\"history\": null"),
        "first record without --history stays null: {first_json}"
    );
    let produced =
        std::fs::read_to_string(&jsonl).map_err(|err| format!("read produced jsonl: {err}"))?;
    let first_line = produced
        .lines()
        .next()
        .ok_or_else(|| "produced jsonl must have one line".to_string())?;
    assert!(
        first_line.contains("\"kind\":\"pr_evidence_ledger\""),
        "pr-ledger jsonl is the compact record object: {first_line}"
    );

    pr_ledger(&args(&[
        "record",
        "--pr-number",
        "2",
        "--base",
        "base",
        "--head",
        "head",
        "--gate",
        &fixture.join("gate-decision.json").display().to_string(),
        "--baseline-delta",
        &fixture
            .join("baseline-debt-delta.json")
            .display()
            .to_string(),
        "--zero-status",
        &fixture.join("ripr-zero-status.json").display().to_string(),
        "--pr-guidance",
        &fixture.join("comments.json").display().to_string(),
        "--gap-ledger",
        &gap_ledger.display().to_string(),
        "--history",
        &jsonl.display().to_string(),
        "--out",
        &second_out.display().to_string(),
        "--out-md",
        &second_md.display().to_string(),
        "--out-jsonl",
        &jsonl.display().to_string(),
    ]))?;

    let second_json =
        std::fs::read_to_string(&second_out).map_err(|err| format!("read second json: {err}"))?;
    assert!(
        !second_json.contains("\"history\": null"),
        "history from --out-jsonl must be non-null: {second_json}"
    );
    assert!(
        second_json.contains("\"records\": 1"),
        "history must count the appended record: {second_json}"
    );
    assert!(
        second_json.contains("\"trend\": \"improving\"")
            || second_json.contains("\"trend\": \"regressing\"")
            || second_json.contains("\"trend\": \"stable\""),
        "trend must be populated from produced history: {second_json}"
    );
    let appended =
        std::fs::read_to_string(&jsonl).map_err(|err| format!("read appended jsonl: {err}"))?;
    let lines: Vec<&str> = appended.lines().filter(|line| !line.is_empty()).collect();
    assert_eq!(lines.len(), 2, "second --out-jsonl must append: {appended}");
    assert_eq!(
        lines[0], first_line,
        "append must preserve the prior record"
    );
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove ledger dir: {err}"))?;
    Ok(())
}
#[test]
fn coverage_grip_frontier_parses_option_surface() {
    assert_eq!(
        parse_coverage_grip_frontier_options(&args(&[
            "--coverage",
            "target/ripr/reports/coverage-summary.json",
            "--ledger",
            "target/ripr/reports/pr-evidence-ledger.json",
            "--baseline-delta",
            "target/ripr/reports/baseline-debt-delta.json",
            "--zero-status",
            "target/ripr/reports/ripr-zero-status.json",
            "--out",
            "target/ripr/reports/coverage-grip-frontier.json",
            "--out-md",
            "target/ripr/reports/coverage-grip-frontier.md",
        ])),
        Ok(CoverageGripFrontierOptions {
            coverage: Some(PathBuf::from("target/ripr/reports/coverage-summary.json")),
            ledger: Some(PathBuf::from("target/ripr/reports/pr-evidence-ledger.json")),
            baseline_delta: Some(PathBuf::from(
                "target/ripr/reports/baseline-debt-delta.json"
            )),
            zero_status: Some(PathBuf::from("target/ripr/reports/ripr-zero-status.json")),
            out: PathBuf::from("target/ripr/reports/coverage-grip-frontier.json"),
            out_md: PathBuf::from("target/ripr/reports/coverage-grip-frontier.md"),
        })
    );
}
#[test]
fn coverage_grip_frontier_requires_movement_input() {
    assert_eq!(coverage_grip(&args(&[])), Ok(()));
    assert_eq!(
        coverage_grip(&args(&["frontier"])),
        Err(
            "coverage-grip frontier requires at least one of --ledger, --baseline-delta, or --zero-status"
                .to_string()
        )
    );
    assert_eq!(
        coverage_grip(&args(&["unknown"])),
        Err("unknown coverage-grip subcommand \"unknown\". Accepted: frontier.".to_string())
    );
    assert_eq!(
        parse_coverage_grip_frontier_options(&args(&["--coverage", "coverage.json"])),
        Err(
            "coverage-grip frontier requires at least one of --ledger, --baseline-delta, or --zero-status"
                .to_string()
        )
    );
    assert_eq!(
        parse_coverage_grip_frontier_options(&args(&["--bad"])),
        Err("unknown coverage-grip frontier argument \"--bad\". Run `ripr coverage-grip frontier --help`.".to_string())
    );
}
#[test]
fn coverage_grip_frontier_writes_json_and_markdown_reports() -> Result<(), String> {
    let dir = unique_command_test_dir("coverage-grip-frontier");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create frontier dir: {err}"))?;
    let coverage = dir.join("coverage-summary.json");
    let ledger = repo_root()
        .join("fixtures/boundary_gap/expected/pr-evidence-ledger/mixed/pr-evidence-ledger.json");
    let out = dir.join("coverage-grip-frontier.json");
    let out_md = dir.join("coverage-grip-frontier.md");
    std::fs::write(
        &coverage,
        r#"{"coverage_delta_percent":0.0,"ripr_visible_unresolved_delta":-3}"#,
    )
    .map_err(|err| format!("write coverage: {err}"))?;

    coverage_grip(&args(&[
        "frontier",
        "--coverage",
        &coverage.display().to_string(),
        "--ledger",
        &ledger.display().to_string(),
        "--out",
        &out.display().to_string(),
        "--out-md",
        &out_md.display().to_string(),
    ]))?;

    let rendered =
        std::fs::read_to_string(&out).map_err(|err| format!("read frontier JSON: {err}"))?;
    let markdown =
        std::fs::read_to_string(&out_md).map_err(|err| format!("read frontier Markdown: {err}"))?;
    assert!(rendered.contains(r#""kind": "coverage_grip_frontier""#));
    assert!(rendered.contains("behavioral grip improved without line-coverage movement"));
    assert!(markdown.contains("# RIPR Coverage / Grip Frontier"));
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove frontier dir: {err}"))?;
    Ok(())
}
#[test]
fn outcome_defaults_to_markdown_stdout_shape() {
    assert_eq!(
        parse_outcome_options(&args(
            &["--before", "before.json", "--after", "after.json",]
        )),
        Ok(OutcomeOptions {
            before: PathBuf::from("before.json"),
            after: PathBuf::from("after.json"),
            format: OutcomeFormat::Markdown,
            out: None,
        })
    );
}
#[test]
fn outcome_requires_before_and_after() {
    assert_eq!(
        parse_outcome_options(&args(&["--after", "after.json"])),
        Err(OUTCOME_BEFORE_REFUSAL.to_string())
    );
    assert_eq!(
        parse_outcome_options(&args(&["--before", "before.json"])),
        Err(OUTCOME_AFTER_REFUSAL.to_string())
    );
}
#[test]
fn outcome_help_returns_ok() {
    assert_eq!(outcome(&args(&["--help"])), Ok(()));
}

/// Run the retained `ripr check` production path over the
/// `ts_repair_packet_complete` fixture and return the rendered check JSON.
#[cfg(feature = "lang-typescript")]
fn ts_repair_packet_complete_check_json() -> Result<serde_json::Value, String> {
    let fixture = repo_root().join("fixtures/ts_repair_packet_complete");
    let mut input = crate::app::CheckInput {
        root: fixture.join("input"),
        diff_file: Some(fixture.join("diff.patch")),
        mode: crate::app::Mode::Draft,
        ..crate::app::CheckInput::default()
    };
    let config = crate::config::load_for_root(&input.root)?;
    crate::config::apply_to_check_input(
        &mut input,
        &config,
        crate::config::CheckInputExplicit::default(),
    );
    let output = crate::app::check_workspace_with_config(input, &config)?;
    let rendered = crate::output::json::render_with_config(&output, &config, None);
    serde_json::from_str(&rendered).map_err(|err| format!("check JSON did not parse: {err}"))
}

/// The single TypeScript repair packet the fixture's check JSON carries.
#[cfg(feature = "lang-typescript")]
fn ts_repair_packet(check: &serde_json::Value) -> Result<&serde_json::Value, String> {
    let packets: Vec<&serde_json::Value> = check["findings"]
        .as_array()
        .ok_or("check JSON must carry a findings array")?
        .iter()
        .filter_map(|finding| finding.get("typescript_repair_packet"))
        .collect();
    match packets.as_slice() {
        [packet] => Ok(packet),
        other => Err(format!(
            "expected exactly one TypeScript repair packet, got {}",
            other.len()
        )),
    }
}

#[cfg(feature = "lang-typescript")]
fn ts_packet_receipt_command(packet: &serde_json::Value) -> Result<String, String> {
    packet["receipt_command"]
        .as_str()
        .map(ToString::to_string)
        .ok_or_else(|| format!("TypeScript repair packet has no receipt_command: {packet}"))
}

/// Split a copied command into argv under the same contract the recovery
/// parser enforces for the quoting `shell_arg` emits on the running host
/// (#7729: POSIX single quotes off Windows, the Windows console form on
/// it; #8152 review: this helper reuses the shared parser instead of
/// forking a third one). Anything the parser fails closed on errors
/// instead of being guessed at.
fn posix_words(command: &str) -> Result<Vec<String>, String> {
    crate::agent::command_specs::shell_words_for(command, cfg!(windows))
        .ok_or_else(|| format!("command is not parseable host shell text: `{command}`"))
}

/// #3906 / RIPR-SPEC-0079 `canonical_receipt_command` field rule: the
/// receipt command the TypeScript preview packet emits is copied verbatim
/// into a shell, so it must be the canonical `ripr receipt write` form and
/// every argument it carries must be accepted by that command's parser.
#[test]
#[cfg(feature = "lang-typescript")]
fn typescript_preview_receipt_command_parses_as_receipt_write() -> Result<(), String> {
    let check = ts_repair_packet_complete_check_json()?;
    let packet = ts_repair_packet(&check)?;
    let command = ts_packet_receipt_command(packet)?;
    let words = posix_words(&command)?;
    let rest = words
        .strip_prefix(&[
            "ripr".to_string(),
            "receipt".to_string(),
            "write".to_string(),
        ])
        .ok_or_else(|| format!("not a `ripr receipt write` command: {command}"))?;
    let options = receipt_command::parse_receipt_write_options(rest)
        .map_err(|err| format!("`{command}` is rejected by ripr receipt write: {err}"))?;
    assert_eq!(
        options.canonical_gap_id,
        "gap:typescript:typescript_preview:2396aec1"
    );
    assert_eq!(
        Some(options.canonical_gap_id.as_str()),
        packet["canonical_gap_id"].as_str(),
        "receipt must bind to the packet's canonical gap id"
    );
    assert_eq!(
        options.verify_command,
        "npx --no-install jest --coverage=false tests/discount.test.ts"
    );
    assert_eq!(
        Some(options.verify_command.as_str()),
        packet["verify_command"].as_str(),
        "receipt must carry the packet's real verify command"
    );
    assert_eq!(options.verify_status, "not_run");
    assert_eq!(
        options.out,
        Some(PathBuf::from(
            "target/ripr/receipts/gap%3Atypescript%3Atypescript_preview%3A2396aec1.json"
        ))
    );
    Ok(())
}

/// RIPR-SPEC-0079 "`ripr outcome` is not a receipt command": the emitted
/// TypeScript receipt command is not a movement invocation, `ripr outcome`
/// rejects its arguments, and the retired movement form it replaced is not
/// a receipt write either. The gap ledger also synthesizes the same string
/// for the same gap when the packet supplies none, so both surfaces agree.
#[test]
#[cfg(feature = "lang-typescript")]
fn typescript_preview_receipt_command_is_not_ripr_outcome() -> Result<(), String> {
    let check = ts_repair_packet_complete_check_json()?;
    let command = ts_packet_receipt_command(ts_repair_packet(&check)?)?;
    if command.contains("ripr outcome") {
        return Err(format!(
            "receipt_command must not be a ripr outcome invocation: {command}"
        ));
    }
    let words = posix_words(&command)?;
    if words.get(..3)
        != Some(
            &[
                "ripr".to_string(),
                "receipt".to_string(),
                "write".to_string(),
            ][..],
        )
    {
        return Err(format!(
            "receipt_command must be a ripr receipt write invocation: {command}"
        ));
    }
    let receipt_args = words.get(3..).ok_or("receipt command has no arguments")?;
    if parse_outcome_options(receipt_args).is_ok() {
        return Err(format!(
            "ripr outcome must reject the receipt-write arguments of `{command}`"
        ));
    }
    let retired_movement_form = args(&[
        "--before",
        "<baseline>",
        "--after",
        "<repair>",
        "--out",
        "target/ripr/receipts/gap_typescript_typescript_preview_2396aec1.targeted-test-outcome.json",
    ]);
    if receipt_command::parse_receipt_write_options(&retired_movement_form).is_ok() {
        return Err("ripr receipt write must reject the retired movement form".to_string());
    }

    let mut without_packet_receipt = check.clone();
    if let Some(packet) = without_packet_receipt["findings"]
        .as_array_mut()
        .and_then(|findings| findings.first_mut())
        .and_then(|finding| finding.get_mut("typescript_repair_packet"))
        .and_then(serde_json::Value::as_object_mut)
    {
        packet.remove("receipt_command");
    }
    let ledger = crate::output::gap_decision_ledger::build_gap_decision_ledger_report(
        crate::output::gap_decision_ledger::GapDecisionLedgerInput {
            root: ".".to_string(),
            generated_at: "test".to_string(),
            source_kind:
                crate::output::gap_decision_ledger::GapDecisionLedgerSourceKind::CheckOutput,
            records_path: "target/ripr/reports/check.json".to_string(),
            records_json: Ok(without_packet_receipt.to_string()),
        },
    );
    let ledger: serde_json::Value = serde_json::from_str(
        &crate::output::gap_decision_ledger::render_gap_decision_ledger_json(&ledger)?,
    )
    .map_err(|err| format!("gap ledger JSON did not parse: {err}"))?;
    let synthesized = match ledger["records"].as_array().map(Vec::as_slice) {
        Some([record]) => record["receipt_command"].as_str().map(ToString::to_string),
        other => {
            return Err(format!(
                "expected one gap-ledger record, got {:?}",
                other.map(<[serde_json::Value]>::len)
            ));
        }
    };
    assert_eq!(
        synthesized.as_deref(),
        Some(command.as_str()),
        "gap ledger and TypeScript packet must emit the same receipt command"
    );
    Ok(())
}
#[test]
fn evidence_health_help_returns_ok() {
    assert_eq!(evidence_health(&args(&["--help"])), Ok(()));
}
#[test]
fn outcome_command_writes_json_file() -> Result<(), String> {
    let dir = unique_command_test_dir("outcome");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;
    let before = dir.join("before.json");
    let after = dir.join("after.json");
    let out = dir.join("nested/targeted-test-outcome.json");
    std::fs::write(&before, outcome_before_json())
        .map_err(|err| format!("write before snapshot: {err}"))?;
    std::fs::write(&after, outcome_after_json())
        .map_err(|err| format!("write after snapshot: {err}"))?;

    outcome(&args(&[
        "--before",
        &before.display().to_string(),
        "--after",
        &after.display().to_string(),
        "--format",
        "json",
        "--out",
        &out.display().to_string(),
    ]))?;

    let rendered =
        std::fs::read_to_string(&out).map_err(|err| format!("read outcome output: {err}"))?;
    assert!(rendered.contains(r#""schema_version": "0.1""#));
    assert!(rendered.contains(r#""moved": 1"#));
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
#[test]
fn outcome_command_reports_read_failures() -> Result<(), String> {
    let dir = unique_command_test_dir("outcome-read");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;
    let before = dir.join("before.json");
    std::fs::write(&before, outcome_before_json())
        .map_err(|err| format!("write before snapshot: {err}"))?;

    let missing_before_path = dir.join("missing-before.json");
    let missing_before_display = output::outcome::display_path(&missing_before_path);
    let missing_before = err_message(
        outcome(&args(&[
            "--before",
            &missing_before_path.display().to_string(),
            "--after",
            &dir.join("missing-after.json").display().to_string(),
        ])),
        "missing --before must fail",
    )?;
    assert_missing_snapshot_named_capture(
        &missing_before,
        &missing_before_display,
        // The redirect operand keeps the native spelling (#8240); only the
        // prose path uses `display_path`.
        &format!(
            "ripr check --format repo-exposure-json > {}",
            crate::agent::loop_commands::shell_arg(&missing_before_path.to_string_lossy())
        ),
        &["cargo mutants"],
    );
    assert!(
        missing_before.contains("ripr check --json"),
        "outcome snapshots also accept check JSON:\n{missing_before}"
    );

    let missing_after_path = dir.join("missing-after.json");
    let missing_after_display = output::outcome::display_path(&missing_after_path);
    let missing_after = err_message(
        outcome(&args(&[
            "--before",
            &before.display().to_string(),
            "--after",
            &missing_after_path.display().to_string(),
        ])),
        "missing --after must fail",
    )?;
    assert_missing_snapshot_named_capture(
        &missing_after,
        &missing_after_display,
        // The redirect operand keeps the native spelling (#8240); only the
        // prose path uses `display_path`.
        &format!(
            "ripr check --format repo-exposure-json > {}",
            crate::agent::loop_commands::shell_arg(&missing_after_path.to_string_lossy())
        ),
        &["cargo mutants"],
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
#[test]
fn outcome_non_not_found_read_error_keeps_raw_io_and_omits_capture_hint() -> Result<(), String> {
    let dir = unique_command_test_dir("outcome-invalid-utf8");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;
    let before = dir.join("before.json");
    let after = dir.join("after.json");
    // Not UTF-8, and no UTF-16 mark: an empty marked UTF-16 file now decodes
    // (#15936), so the read-error fixture must be undecodable outright.
    std::fs::write(&before, [0xff]).map_err(|err| format!("write invalid before: {err}"))?;
    std::fs::write(&after, outcome_after_json())
        .map_err(|err| format!("write after snapshot: {err}"))?;

    let message = err_message(
        outcome(&args(&[
            "--before",
            &before.display().to_string(),
            "--after",
            &after.display().to_string(),
        ])),
        "invalid UTF-8 must fail",
    )?;
    let displayed = output::outcome::display_path(&before);
    assert!(
        message.starts_with(&format!("read {displayed} failed:")),
        "{message}"
    );
    assert!(
        !message.contains("not found"),
        "non-NotFound must keep the raw I/O reason:\n{message}"
    );
    assert!(
        !message.contains("ripr check --format repo-exposure-json"),
        "capture hint is NotFound-only:\n{message}"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
#[test]
fn calibrate_parses_required_inputs_format_and_out() {
    assert_eq!(
        parse_calibrate_cargo_mutants_options(&args(&[
            "--mutants-json",
            "target/mutants/outcomes.json",
            "--repo-exposure-json",
            "target/ripr/after.repo-exposure.json",
            "--format",
            "json",
            "--out",
            "target/ripr/calibration/mutation-calibration.json",
        ])),
        Ok(CalibrateOptions {
            mutants_json: PathBuf::from("target/mutants/outcomes.json"),
            repo_exposure_json: PathBuf::from("target/ripr/after.repo-exposure.json"),
            format: CalibrateFormat::Json,
            out: Some(PathBuf::from(
                "target/ripr/calibration/mutation-calibration.json"
            )),
        })
    );
}
#[test]
fn calibrate_bare_shows_help_and_requires_inputs() {
    assert_eq!(calibrate(&args(&[])), Ok(()));
    assert_eq!(
        calibrate(&args(&["runtime"])),
        Err("unknown calibrate subcommand \"runtime\". Accepted: cargo-mutants.".to_string())
    );
    assert_eq!(
        parse_calibrate_cargo_mutants_options(&args(&["--repo-exposure-json", "repo.json"])),
        Err(CALIBRATE_REQUIRES_MUTANTS_JSON.to_string())
    );
    assert_eq!(
        parse_calibrate_cargo_mutants_options(&args(&["--mutants-json", "mutants.json"])),
        Err(CALIBRATE_REQUIRES_REPO_EXPOSURE_JSON.to_string())
    );
}
#[test]
fn calibrate_help_returns_ok() {
    assert_eq!(calibrate(&args(&["--help"])), Ok(()));
    assert_eq!(calibrate(&args(&["cargo-mutants", "--help"])), Ok(()));
}
#[test]
fn calibrate_command_writes_json_file() -> Result<(), String> {
    let dir = unique_command_test_dir("calibrate");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;
    let repo = dir.join("repo-exposure.json");
    let mutants = dir.join("mutants.json");
    let out = dir.join("nested/mutation-calibration.json");
    std::fs::write(&repo, calibration_repo_json())
        .map_err(|err| format!("write repo exposure: {err}"))?;
    std::fs::write(&mutants, calibration_mutants_json())
        .map_err(|err| format!("write mutants: {err}"))?;

    calibrate(&args(&[
        "cargo-mutants",
        "--mutants-json",
        &mutants.display().to_string(),
        "--repo-exposure-json",
        &repo.display().to_string(),
        "--format",
        "json",
        "--out",
        &out.display().to_string(),
    ]))?;

    let rendered =
        std::fs::read_to_string(&out).map_err(|err| format!("read calibration output: {err}"))?;
    assert!(rendered.contains(r#""schema_version": "0.3""#));
    assert!(rendered.contains(r#""static_gap_and_runtime_signal": 1"#));
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
#[test]
fn calibrate_zero_recognized_mutant_records_fails_closed() -> Result<(), String> {
    let dir = unique_command_test_dir("calibrate-zero-records");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;
    let repo = dir.join("repo-exposure.json");
    std::fs::write(&repo, calibration_repo_json())
        .map_err(|err| format!("write repo exposure: {err}"))?;

    for (label, body) in [
        ("empty-array", "[]"),
        ("empty-object", "{}"),
        ("non-mutant-array", r#"["hello"]"#),
    ] {
        let mutants = dir.join(format!("{label}.json"));
        std::fs::write(&mutants, body).map_err(|err| format!("write {label}: {err}"))?;
        let message = err_message(
            calibrate(&args(&[
                "cargo-mutants",
                "--mutants-json",
                &mutants.display().to_string(),
                "--repo-exposure-json",
                &repo.display().to_string(),
            ])),
            &format!("{label} must fail closed"),
        )?;
        assert!(
            message.contains("0 mutant records recognized"),
            "{label}: expected zero-record error, got {message}"
        );
        assert!(
            !message.contains("All imported runtime mutants matched a static seam"),
            "{label}: command error must not render the vacuous all-matched report:\n{message}"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
#[test]
fn calibrate_missing_inputs_name_the_caller_capture_command() -> Result<(), String> {
    let dir = unique_command_test_dir("calibrate-missing");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;
    let repo = dir.join("repo-exposure.json");
    std::fs::write(&repo, calibration_repo_json())
        .map_err(|err| format!("write repo exposure: {err}"))?;

    let missing_mutants = dir.join("missing-mutants.json");
    let missing_mutants_display = output::outcome::display_path(&missing_mutants);
    let mutants_message = err_message(
        calibrate(&args(&[
            "cargo-mutants",
            "--mutants-json",
            &missing_mutants.display().to_string(),
            "--repo-exposure-json",
            &repo.display().to_string(),
        ])),
        "missing --mutants-json must fail",
    )?;
    assert_missing_snapshot_named_capture(
        &mutants_message,
        &missing_mutants_display,
        "cargo mutants",
        &[
            "ripr check --format repo-exposure-json",
            "ripr check --json",
        ],
    );

    let missing_repo = dir.join("missing-repo-exposure.json");
    let missing_repo_display = output::outcome::display_path(&missing_repo);
    let repo_message = err_message(
        calibrate(&args(&[
            "cargo-mutants",
            "--mutants-json",
            &missing_mutants.display().to_string(),
            "--repo-exposure-json",
            &missing_repo.display().to_string(),
        ])),
        "missing --repo-exposure-json must fail",
    )?;
    assert_missing_snapshot_named_capture(
        &repo_message,
        &missing_repo_display,
        // The redirect operand keeps the native spelling (#8240); only the
        // prose path uses `display_path`.
        &format!(
            "ripr check --format repo-exposure-json > {}",
            crate::agent::loop_commands::shell_arg(&missing_repo.to_string_lossy())
        ),
        &["cargo mutants", "ripr check --json"],
    );

    let empty_dir = dir.join("empty-mutants-out");
    std::fs::create_dir_all(&empty_dir).map_err(|err| format!("create empty dir: {err}"))?;
    let directory_message = err_message(
        calibrate(&args(&[
            "cargo-mutants",
            "--mutants-json",
            &empty_dir.display().to_string(),
            "--repo-exposure-json",
            &repo.display().to_string(),
        ])),
        "empty cargo-mutants directory must fail",
    )?;
    assert!(
        directory_message
            .contains("is a directory but contains neither outcomes.json nor mutants.json"),
        "{directory_message}"
    );
    assert!(
        !directory_message.contains("Run `cargo mutants` first"),
        "directory contents error is not NotFound:\n{directory_message}"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
#[test]
fn read_calibration_text_names_capture_command_per_kind() -> Result<(), String> {
    let missing = PathBuf::from("definitely-missing-snapshot.json");
    let outcome = err_message(
        read_calibration_text(&missing, "test --flag", SnapshotCaptureKind::Outcome),
        "missing outcome snapshot must fail",
    )?;
    assert_missing_snapshot_named_capture(
        &outcome,
        "definitely-missing-snapshot.json",
        "ripr check --format repo-exposure-json > definitely-missing-snapshot.json",
        &["cargo mutants"],
    );
    assert!(
        outcome.contains("ripr check --json"),
        "outcome kind must mention check JSON:\n{outcome}"
    );

    let repo = err_message(
        read_calibration_text(&missing, "test --flag", SnapshotCaptureKind::RepoExposure),
        "missing repo-exposure snapshot must fail",
    )?;
    assert_missing_snapshot_named_capture(
        &repo,
        "definitely-missing-snapshot.json",
        "ripr check --format repo-exposure-json > definitely-missing-snapshot.json",
        &["cargo mutants", "ripr check --json"],
    );

    let mutants = err_message(
        read_calibration_text(&missing, "test --flag", SnapshotCaptureKind::CargoMutants),
        "missing cargo-mutants snapshot must fail",
    )?;
    assert_missing_snapshot_named_capture(
        &mutants,
        "definitely-missing-snapshot.json",
        "cargo mutants",
        &[
            "ripr check --format repo-exposure-json",
            "ripr check --json",
        ],
    );
    Ok(())
}
#[test]
fn read_calibration_text_quotes_spaced_not_found_redirect_and_keeps_plain_path_bare()
-> Result<(), String> {
    use crate::agent::loop_commands::shell_arg;

    let plain = PathBuf::from("definitely-missing-snapshot.json");
    let plain_display = output::outcome::display_path(&plain);
    assert_eq!(
        shell_arg(&plain_display),
        plain_display,
        "control path must stay a bare shell token"
    );
    let plain_message = err_message(
        read_calibration_text(&plain, "test --flag", SnapshotCaptureKind::Outcome),
        "plain missing outcome snapshot must fail",
    )?;
    assert_missing_snapshot_named_capture(
        &plain_message,
        &plain_display,
        &format!(
            "ripr check --format repo-exposure-json > {}",
            plain.to_string_lossy()
        ),
        &["cargo mutants"],
    );
    assert!(
        !plain_message.contains(&format!("> '{plain_display}'")),
        "unambiguous redirect must stay unquoted:\n{plain_message}"
    );

    let spaced = PathBuf::from("missing snapshot.json");
    let spaced_display = output::outcome::display_path(&spaced);
    // Executable redirect operands keep the native spelling; only prose uses
    // `display_path`, which normalizes separators (#8240).
    let quoted = shell_arg(&spaced.to_string_lossy());
    assert_ne!(
        quoted, spaced_display,
        "a space must force quoting of the redirect token"
    );
    assert!(
        spaced_display.contains(' '),
        "fixture path must contain a space: {spaced_display}"
    );

    let outcome = err_message(
        read_calibration_text(&spaced, "test --flag", SnapshotCaptureKind::Outcome),
        "spaced missing outcome snapshot must fail",
    )?;
    assert!(
        outcome.starts_with(&format!("read {spaced_display} failed: not found.")),
        "NotFound prefix stays unquoted:\n{outcome}"
    );
    assert_missing_snapshot_named_capture(
        &outcome,
        &spaced_display,
        &format!("ripr check --format repo-exposure-json > {quoted}"),
        &["cargo mutants"],
    );
    assert!(
        !outcome.contains(&format!("> {spaced_display}`")),
        "spaced redirect must not stay bare:\n{outcome}"
    );

    let repo = err_message(
        read_calibration_text(&spaced, "test --flag", SnapshotCaptureKind::RepoExposure),
        "spaced missing repo-exposure snapshot must fail",
    )?;
    assert!(
        repo.starts_with(&format!("read {spaced_display} failed: not found.")),
        "RepoExposure prefix stays unquoted:\n{repo}"
    );
    assert_missing_snapshot_named_capture(
        &repo,
        &spaced_display,
        &format!("ripr check --format repo-exposure-json > {quoted}"),
        &["cargo mutants", "ripr check --json"],
    );
    Ok(())
}
#[test]
fn outcome_not_found_quotes_spaced_capture_redirect() -> Result<(), String> {
    use crate::agent::loop_commands::shell_arg;

    let dir = unique_command_test_dir("outcome-spaced");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;
    let missing_before = dir.join("missing before.json");
    let displayed = output::outcome::display_path(&missing_before);
    let quoted = shell_arg(&missing_before.to_string_lossy());
    assert!(
        displayed.contains(' '),
        "CLI fixture path must contain a space: {displayed}"
    );
    assert_ne!(quoted, displayed);

    let message = err_message(
        outcome(&args(&[
            "--before",
            &missing_before.display().to_string(),
            "--after",
            &dir.join("after.json").display().to_string(),
        ])),
        "spaced missing --before must fail",
    )?;
    assert!(
        message.starts_with(&format!("read {displayed} failed: not found.")),
        "CLI NotFound prefix stays unquoted:\n{message}"
    );
    assert_missing_snapshot_named_capture(
        &message,
        &displayed,
        &format!("ripr check --format repo-exposure-json > {quoted}"),
        &["cargo mutants"],
    );
    assert!(
        !message.contains(&format!("> {displayed}`")),
        "CLI spaced redirect must not stay bare:\n{message}"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

fn err_message<T: std::fmt::Debug>(
    result: Result<T, String>,
    context: &str,
) -> Result<String, String> {
    match result {
        Err(message) => Ok(message),
        Ok(value) => Err(format!("{context}; got Ok({value:?})")),
    }
}

fn assert_missing_snapshot_named_capture(
    message: &str,
    displayed_path: &str,
    expected_command: &str,
    forbidden: &[&str],
) {
    assert!(
        message.starts_with(&format!("read {displayed_path} failed: not found.")),
        "{message}"
    );
    assert!(
        !message.contains("os error"),
        "NotFound must name the capture command instead of a raw OS error:\n{message}"
    );
    assert!(
        message.contains(expected_command),
        "expected {expected_command:?} in:\n{message}"
    );
    for fragment in forbidden {
        assert!(
            !message.contains(fragment),
            "caller-specific hint must not include {fragment:?}:\n{message}"
        );
    }
}
#[test]
fn calibrate_reads_cargo_mutants_directory() -> Result<(), String> {
    let dir = unique_command_test_dir("calibrate-dir");
    let mutants_dir = dir.join("cargo-mutants");
    std::fs::create_dir_all(&mutants_dir).map_err(|err| format!("create mutants dir: {err}"))?;
    std::fs::write(
        mutants_dir.join("mutants.json"),
        r#"{"mutants":[{"id":"m1","seam_id":"seam-a","operator":"replace"}]}"#,
    )
    .map_err(|err| format!("write mutants.json: {err}"))?;
    std::fs::write(
        mutants_dir.join("outcomes.json"),
        r#"{"outcomes":[{"id":"m1","outcome":"missed"}]}"#,
    )
    .map_err(|err| format!("write outcomes.json: {err}"))?;

    let combined = read_calibration_mutants_json(&mutants_dir)?;
    assert!(combined.contains("mutants"));
    assert!(combined.contains("outcomes"));
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// A headed cargo-mutants directory keeps its head identity through the
/// CLI combine: agreeing members surface the shared head, and
/// disagreeing members are disclosed as a conflict instead of a
/// missing head.
#[test]
fn calibrate_directory_preserves_member_head_identity() -> Result<(), String> {
    let dir = unique_command_test_dir("calibrate-dir-heads");
    let mutants_dir = dir.join("cargo-mutants");
    std::fs::create_dir_all(&mutants_dir).map_err(|err| format!("create mutants dir: {err}"))?;
    let head = "1111111111111111111111111111111111111140";
    std::fs::write(
        mutants_dir.join("outcomes.json"),
        format!(
            r#"{{"artifact":{{"repository":{{"head":"{head}"}}}},"outcomes":[{{"id":"m1","outcome":"missed"}}]}}"#
        ),
    )
    .map_err(|err| format!("write outcomes.json: {err}"))?;
    std::fs::write(
        mutants_dir.join("mutants.json"),
        r#"{"mutants":[{"id":"m1","operator":"replace"}]}"#,
    )
    .map_err(|err| format!("write mutants.json: {err}"))?;

    let combined = read_calibration_mutants_json(&mutants_dir)?;
    let disclosure = output::mutation_calibration::calibrate_head_provenance_disclosure(
        &snapshot_with_head(head),
        &combined,
    );
    assert!(
        disclosure.contains(head) && disclosure.contains("same commit"),
        "agreeing directory members must surface the shared head: {disclosure}"
    );

    // Disagreeing members: rewrite mutants.json with a different head.
    let other = "2222222222222222222222222222222222222241";
    std::fs::write(
        mutants_dir.join("mutants.json"),
        format!(
            r#"{{"artifact":{{"repository":{{"head":"{other}"}}}},"mutants":[{{"id":"m1","operator":"replace"}}]}}"#
        ),
    )
    .map_err(|err| format!("rewrite mutants.json: {err}"))?;
    let combined = read_calibration_mutants_json(&mutants_dir)?;
    let disclosure = output::mutation_calibration::calibrate_head_provenance_disclosure(
        &snapshot_with_head(head),
        &combined,
    );
    assert!(
        disclosure.contains("conflicting repository heads")
            && disclosure.contains(head)
            && disclosure.contains(other),
        "disagreeing directory members must be disclosed as a conflict: {disclosure}"
    );
    assert!(
        !disclosure.contains("does not carry a head SHA"),
        "a disagreement must not be reported as an absent head: {disclosure}"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

fn snapshot_with_head(head: &str) -> String {
    serde_json::json!({
        "schema_version": "0.3",
        "artifact": { "repository": { "root": "/w", "head": head } },
    })
    .to_string()
}
#[test]
fn init_requires_root_value() {
    assert_eq!(
        init(&args(&["--root"])),
        Err("missing value for --root; pass a value right after it".to_string())
    );
    assert_eq!(
        init(&args(&["--ci"])),
        Err("missing value for --ci; pass a value right after it".to_string())
    );
}
#[test]
fn init_rejects_unknown_arguments() {
    assert_eq!(
        init(&args(&["--wat"])),
        Err("unknown init argument \"--wat\". Run `ripr init --help`.".to_string())
    );
    assert_eq!(
        init(&args(&["--ci", "jenkins"])),
        Err("unknown init --ci provider \"jenkins\". Accepted: github, gitlab.".to_string())
    );
    assert_eq!(
        parse_init_options(&args(&["--ci", "gitlab"])).map(|options| options.ci),
        Ok(Some(InitCi::Gitlab))
    );
}
#[test]
fn init_parses_mcp_flag() {
    assert_eq!(
        parse_init_options(&args(&["--mcp"])).map(|options| options.mcp),
        Ok(true)
    );
    assert_eq!(
        parse_init_options(&args(&[])).map(|options| options.mcp),
        Ok(false)
    );
}
#[test]
fn init_parses_root_dry_run_and_force() {
    assert_eq!(
        parse_init_options(&args(&[
            "--root",
            "repo",
            "--dry-run",
            "--force",
            "--ci",
            "github",
        ])),
        Ok(InitOptions {
            root: PathBuf::from("repo"),
            dry_run: true,
            force: true,
            ci: Some(InitCi::Github),
            mcp: false,
            agents: Vec::new(),
        })
    );
}

/// The contiguous `#` comment lines immediately above `<name>:` in the
/// generated workflow's `env:` block. Extracting the block is what makes
/// the negative assertions below mean anything: a phrase deleted from this
/// comment could still match somewhere else in a 2000-line workflow.
fn generated_workflow_env_comment(workflow: &str, name: &str) -> Result<String, String> {
    let mut comment: Vec<&str> = Vec::new();
    for line in workflow.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with(&format!("{name}:")) {
            // #5409: a setting's comment can trail its entry on the
            // same line.
            if let Some((_, trailing)) = trimmed.split_once(" # ") {
                comment.push(trailing);
            }
            // An empty block means the comment moved away from the entry
            // (a blank line between them also lands here). Fail with that
            // as the reason rather than running `contains` on "".
            if comment.is_empty() {
                return Err(format!("`{name}:` has no comment above or beside it"));
            }
            return Ok(comment.join("\n"));
        }
        if let Some(text) = trimmed.strip_prefix("# ") {
            comment.push(text);
        } else if trimmed.starts_with('#') {
            comment.push("");
        } else {
            comment.clear();
        }
    }
    Err(format!("generated workflow has no `{name}:` env entry"))
}

/// One `- \`NAME\` ...` entry of docs/CI.md's generated-workflow
/// settings list, joined onto one line.
fn ci_doc_setting(name: &str) -> Result<String, String> {
    let doc = include_str!("../../../../../docs/CI.md");
    let section = doc
        .split("#### Generated workflow settings and steps\n")
        .nth(1)
        .ok_or("docs/CI.md has no generated workflow settings section")?;
    let start = format!("- `{name}` ");
    let entry = section
        .split("\n- ")
        .map(|entry| format!("- {}", entry.trim_start_matches("- ")))
        .find(|entry| entry.starts_with(&start))
        .ok_or_else(|| format!("docs/CI.md settings do not document `{name}`"))?;
    let entry = entry.split("\n\n").next().unwrap_or_default();
    Ok(entry.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// The generated workflow documents the gate to whoever adopts it, and
/// nothing else reads those comments, so they drift silently. Bind them to
/// the two contracts they describe rather than to their own wording.
#[test]
fn generated_workflow_env_comments_match_the_gate_contract() -> Result<(), String> {
    let workflow = generated_github_actions_workflow();
    let gate_help = crate::cli::help::help_text_for("gate")
        .ok_or_else(|| "`ripr gate` has no help text".to_string())?;

    // `--baseline` takes a filesystem path, and the workflow feeds this
    // variable straight to that flag, so the comment cannot call it a ref.
    assert!(
        gate_help.contains("--baseline PATH"),
        "gate help no longer declares --baseline as a PATH:\n{gate_help}"
    );
    let (packet, _) = ci_packet::recorded_full_packet()?;
    assert!(
        include_str!("ci_packet.rs")
            .contains("settings.gate_baseline = var(\"RIPR_GATE_BASELINE\");")
            && packet
                .lines()
                .any(|line| line.starts_with("ripr gate evaluate ")
                    && line.ends_with(" --baseline .ripr/gate-baseline.json")),
        "generated workflow no longer passes RIPR_GATE_BASELINE to --baseline"
    );
    // #5409: the long setting docs live in docs/CI.md; the workflow keeps
    // a one-line mode list and its header links the adoption guide, which
    // links there.
    let baseline = ci_doc_setting("RIPR_GATE_BASELINE")?;
    // The path comes from `ripr baseline create`'s own default rather than
    // from a copy of the docs, so renaming the ledger fails here.
    assert!(
        baseline.contains(crate::output::baseline::DEFAULT_BASELINE_OUT),
        "RIPR_GATE_BASELINE comment does not name `{}`:\n{baseline}",
        crate::output::baseline::DEFAULT_BASELINE_OUT
    );
    for ref_wording in ["git ref", "tag, branch", "SHA"] {
        assert!(
            !baseline.contains(ref_wording),
            "RIPR_GATE_BASELINE comment describes a git ref, but the flag \
                 takes a path:\n{baseline}"
        );
    }

    // Every mode the CLI accepts is listed, derived from the help line
    // rather than from a second list kept here.
    // `gate check` documents `--mode MODE` too, by reference to this
    // list, so read the evaluate section that spells the modes out.
    // The option description wraps at 80 columns (#17342), so read the
    // `--mode MODE` line together with its indented continuation lines.
    let mut evaluate_lines = gate_help
        .split_once("Evaluate options:")
        .map_or(gate_help, |(_, evaluate)| evaluate)
        .lines()
        .skip_while(|line| !line.trim_start().starts_with("--mode MODE"));
    let first = evaluate_lines
        .next()
        .ok_or_else(|| format!("gate help does not document --mode:\n{gate_help}"))?;
    let mode_line = std::iter::once(first.trim())
        .chain(
            evaluate_lines
                .take_while(|line| {
                    let trimmed = line.trim_start();
                    !trimmed.is_empty() && !trimmed.starts_with("--")
                })
                .map(str::trim),
        )
        .collect::<Vec<_>>()
        .join(" ");
    let mode_line = mode_line.as_str();
    let modes: Vec<&str> = mode_line
        .split_once("MODE")
        .map(|(_, values)| values)
        .unwrap_or(mode_line)
        .split('.')
        .next()
        .unwrap_or_default()
        .split(&[',', ' '][..])
        .map(|token| token.trim())
        .filter(|token| {
            !token.is_empty()
                && *token != "or"
                && token
                    .chars()
                    .all(|character| character.is_ascii_lowercase() || character == '-')
        })
        .collect();
    // Guards the parse above, not the mode set: modes are only ever added,
    // so a short inventory means this stopped reading the help line.
    assert!(
        modes.len() >= 4,
        "parsed no usable mode inventory from: {mode_line}"
    );
    let mode_comment = generated_workflow_env_comment(&workflow, "RIPR_GATE_MODE")?;
    let mode_doc = ci_doc_setting("RIPR_GATE_MODE")?;
    for mode in &modes {
        assert!(
            mode_doc.contains(&format!("`{mode}`")),
            "docs/CI.md does not document gate mode `{mode}`:\n{mode_doc}"
        );
        assert!(
            mode_comment.contains(mode),
            "generated workflow does not document gate mode `{mode}`:\n{mode_comment}"
        );
        // And each one is a mode the evaluator actually accepts, so a
        // documented mode that no longer parses fails here too.
        assert!(
            crate::output::gate::GateMode::parse(mode).is_ok(),
            "help and the workflow document `{mode}`, which `GateMode::parse` rejects"
        );
    }

    // calibrated-gate blocks a strict subset of what acknowledgeable
    // blocks: `output::gate` requires a new baseline identity, supporting
    // calibration evidence, and warning severity, where acknowledgeable
    // blocks every policy-eligible candidate.
    assert!(
        !mode_doc.contains("any actionable finding"),
        "calibrated-gate is described as the broadest mode:\n{mode_doc}"
    );
    assert!(
        mode_doc.contains("new,") && mode_doc.contains("policy-eligible"),
        "calibrated-gate entry does not state what it narrows to:\n{mode_doc}"
    );
    assert!(
        workflow.contains(
            "# CI guide: https://github.com/EffortlessMetrics/ripr/blob/main/docs/ADOPTING_IN_CI.md\n"
        ),
        "the workflow no longer gives the adopter a public CI guide URL"
    );

    Ok(())
}

/// #5955: the CI-integration section of docs/EXIT_CODES.md kept
/// describing a retired `check_status`/`review-comments` step graph
/// after the template moved to one `ripr reports ci-packet` step, so the
/// canonical exit-code reference and the generated file described two
/// different workflows. Pin the section to the generated bytes: the step
/// it shows must be the template's analysis step, and every `ripr`
/// command its fenced blocks show must exist in the generated workflow.
#[test]
fn exit_codes_ci_section_only_describes_generated_workflow_steps() -> Result<(), String> {
    let workflow = generated_github_actions_workflow();
    let doc = include_str!("../../../../../docs/EXIT_CODES.md");
    let section = doc
        .split_once("## CI integration\n")
        .map(|(_, rest)| rest)
        .ok_or("docs/EXIT_CODES.md has no `## CI integration` section")?;
    let section = section
        .split_once("\n## ")
        .map(|(section, _)| section)
        .unwrap_or(section);

    // The analysis step the section shows must be the template's own
    // step, byte-for-byte, so a template change the section did not
    // follow fails here.
    let step_start = workflow
        .find("- name: Run RIPR")
        .ok_or("generated workflow has no `Run RIPR` step")?;
    let step = workflow[step_start..]
        .lines()
        .take(2)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        section.contains(&step),
        "docs/EXIT_CODES.md CI integration does not show the generated \
             analysis step:\n{step}\n\nsection:\n{section}"
    );

    // Every `ripr` command the section's fenced blocks show must exist
    // in the generated workflow, so a retired step graph cannot be
    // attributed to it again. Prose names commands with inline backticks
    // and stays unchecked; a fenced block claims generated-file content.
    let mut fenced = false;
    for line in section.lines() {
        if line.starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if !fenced {
            continue;
        }
        let trimmed = line.trim();
        let command = trimmed.strip_prefix("run: ").unwrap_or(trimmed);
        if !command.starts_with("ripr ") {
            continue;
        }
        assert!(
            workflow.contains(command),
            "docs/EXIT_CODES.md CI integration shows command `{command}`, \
                 which the generated workflow does not contain"
        );
    }

    // The prose claims bind to their owned sources too (#6876 review), so
    // a template or packet change cannot leave the section green while it
    // drifts: the gate authority to the template's own job-level line,
    // the failure-surviving uploads and summary to the template's
    // `always()` steps, and the failure roles to the packet's own
    // messages and command-metadata stop states.
    let job_continue = workflow
        .lines()
        .find(|line| line.contains("vars.RIPR_GATE_MODE == ''"))
        .map(str::trim)
        .ok_or("generated workflow has no job-level RIPR_GATE_MODE continue-on-error")?;
    assert!(
        section.contains(job_continue),
        "docs/EXIT_CODES.md CI integration does not quote the generated \
             job-level continue-on-error expression:\n{job_continue}\n\nsection:\n{section}"
    );
    for step in ["Add RIPR advisory summary", "Upload RIPR report artifacts"] {
        assert!(
            workflow.contains(&format!("- name: {step}\n        if: always()")),
            "the generated workflow no longer runs `{step}` under \
                 `if: always()`, but the section still claims the steps after \
                 a failure upload artifacts and the step summary"
        );
    }
    assert!(
        section.contains("always()"),
        "the section no longer names the always() steps the binding above checks"
    );
    // #14841: the packet exits 3 when only the gate blocked and 2 on any
    // other required failure; the section and the catalog stop states
    // must both say so.
    assert!(
        section.contains("makes the packet exit `3`")
            && section.contains("exit `2` after")
            && include_str!("../command_metadata.rs")
                .contains("a blocked gate exits 3 after the packet is written")
            && include_str!("../command_metadata.rs")
                .contains("exits 2 after the packet is written")
            && include_str!("ci_packet.rs").contains("failed and is advisory; continuing"),
        "the section's failure-role prose no longer matches the ci-packet \
             stop states or advisory-continuation message; revisit the section"
    );

    Ok(())
}

/// The reverse of the setting checks above (#6723): every setting,
/// permission, job setting and step that docs/CI.md describes for the
/// generated workflow is still in it, so removing one from the template
/// while the doc still explains it fails here. A bullet this test cannot
/// bind fails too, so a new doc entry has to be added here.
#[test]
fn ci_doc_describes_only_what_the_generated_workflow_has() -> Result<(), String> {
    let workflow = generated_github_actions_workflow();
    let workflow_lines: Vec<&str> = workflow.lines().map(str::trim_start).collect();
    let doc = include_str!("../../../../../docs/CI.md");
    let section = doc
        .split_once("#### Generated workflow settings and steps\n")
        .and_then(|(_, rest)| rest.split_once("\nFor a first rollout"))
        .map(|(section, _)| section)
        .ok_or("docs/CI.md has no generated workflow settings section ending at \"For a first rollout\"")?;
    let mut entries = 0usize;
    for entry in section.lines().filter_map(|line| line.strip_prefix("- ")) {
        let step = entry
            .strip_prefix("**")
            .and_then(|rest| rest.split_once("**"))
            .map(|(step, _)| step);
        let setting = entry
            .strip_prefix('`')
            .and_then(|rest| rest.split_once('`'))
            .map(|(setting, _)| setting);
        let present = match (step, setting) {
            // The two unnamed steps are documented by what they use.
            (Some("Checkout"), _) => workflow_lines
                .iter()
                .any(|line| line.starts_with("- uses: actions/checkout@")),
            (Some("actions/cache"), _) => workflow_lines
                .iter()
                .any(|line| line.starts_with("- uses: actions/cache@")),
            (Some(name), _) => {
                let expected = format!("- name: {name}");
                workflow_lines.iter().any(|line| *line == expected)
            }
            (None, Some("labeled")) => workflow_lines.iter().any(|line| {
                line.starts_with("types: [")
                    && line.contains(" labeled,")
                    && line.contains(" unlabeled]")
            }),
            (None, Some(setting)) if setting.starts_with("RIPR_") => {
                let expected = format!("{setting}:");
                workflow_lines
                    .iter()
                    .any(|line| line.starts_with(&expected))
            }
            (None, Some(permission)) => workflow_lines
                .iter()
                .any(|line| line.split(" #").next().map(str::trim_end) == Some(permission)),
            (None, None) if entry.starts_with("Every run step is bash") => {
                workflow.contains("\ndefaults:\n  run:\n    shell: bash\n")
            }
            (None, None) if entry.starts_with("One run per pull request") => {
                workflow.contains("\nconcurrency:\n")
                    && workflow_lines.contains(&"cancel-in-progress: true")
            }
            (None, None) if entry.starts_with("The job is `continue-on-error`") => workflow_lines
                .iter()
                .any(|line| line.starts_with("continue-on-error: ${{ vars.RIPR_GATE_MODE == '' ")),
            (None, None) => {
                return Err(format!(
                    "docs/CI.md entry is not bound to the generated workflow; add it to this test: {entry}"
                ));
            }
        };
        assert!(
            present,
            "docs/CI.md describes `{entry}`, which the generated workflow no longer has"
        );
        entries += 1;
    }
    // Today's inventory: 4 settings, 6 permission and job entries and 8
    // steps. Fewer means the section stopped being read or lost an entry.
    assert!(entries >= 18, "read only {entries} entries:\n{section}");
    Ok(())
}
#[test]
fn init_generated_github_workflow_is_advisory() -> Result<(), String> {
    let workflow = generated_github_actions_workflow();
    let (packet, _) = ci_packet::recorded_full_packet()?;
    assert!(workflow.contains("github/codeql-action/upload-sarif@v4"));
    assert!(workflow.contains("actions/upload-artifact@v7"));
    assert!(workflow.contains("RIPR_UPLOAD_SARIF"));
    assert!(workflow.contains("RIPR_GATE_MODE: ${{ vars.RIPR_GATE_MODE || '' }}"));
    assert!(
        workflow.contains("RIPR_SUPPRESSION_POLICY: ${{ vars.RIPR_SUPPRESSION_POLICY || '' }}")
    );
    assert!(workflow.contains("RIPR_GATE_BASELINE: ${{ vars.RIPR_GATE_BASELINE || '' }}"));
    assert!(workflow.contains("RIPR_PILOT_TIMEOUT_MS: ${{ vars.RIPR_PILOT_TIMEOUT_MS || '' }}"));
    assert!(workflow.contains("RIPR_COMMENT_MODE: ${{ vars.RIPR_COMMENT_MODE || 'off' }}"));
    assert!(workflow.contains("pull-requests: write"));
    assert!(workflow.contains("run: ripr reports ci-packet --root ."));
    // The gate's advisory switch lives in the packet now: a gate input
    // failure blocks only under a blocking RIPR_GATE_MODE (#2009).
    assert!(
        include_str!("ci_packet.rs")
            .contains("self.gate_mode.is_empty() || self.gate_mode == \"visible-only\"")
    );
    for command in [
        "--format sarif",
        // `--format repo-sarif` runs on manual runs only (#14300).
        "--format repo-badge-json",
        "ripr pilot",
        "ripr agent start",
        "ripr agent packet",
        "ripr agent status",
        "ripr agent review-summary",
        "ripr check --root . --base origin/main --format json > target/ripr/pr/check.json",
        "--check-output target/ripr/pr/check.json",
    ] {
        assert!(
            packet.contains(command),
            "packet runs no `{command}`:\n{packet}"
        );
    }
    assert!(workflow.contains("name: Capture existing RIPR inline comments"));
    assert!(workflow.contains("name: Publish RIPR inline comments"));
    assert!(workflow.contains("name: Add RIPR advisory summary"));
    // The annotation program moved into the packet; parity with the
    // retired jq is pinned by the replay suite.
    assert!(!workflow.contains("def escape_data:"));
    assert!(!workflow.contains("::warning file="));
    assert!(!workflow.contains("fail-on-new-warning"));
    assert!(!workflow.contains("pull_request_target"));
    assert!(!workflow.contains("RIPR_GATE_MODE: \"acknowledgeable\""));
    assert!(!workflow.contains("RIPR_GATE_MODE: \"baseline-check\""));
    assert!(!workflow.contains("RIPR_GATE_MODE: \"calibrated-gate\""));
    Ok(())
}
#[test]
fn init_generated_gitlab_ci_is_advisory_merge_request_flow() {
    let yaml = generated_gitlab_ci_yaml();
    assert!(yaml.contains("allow_failure: true"));
    assert!(yaml.contains(r#"$CI_PIPELINE_SOURCE == "merge_request_event""#));
    assert!(yaml.contains("ripr check --root . --base"));
    assert!(!yaml.contains("ripr check --root . --head"));
    assert!(yaml.contains("ripr review-comments --root ."));
    assert!(yaml.contains("paths:\n      - target/ripr/"));
    assert!(!yaml.contains("RIPR_GATE_MODE"));
    assert!(!yaml.contains("ripr reports ci-packet"));
}

#[test]
fn init_generated_github_workflow_never_auto_refreshes_baseline() -> Result<(), String> {
    let workflow = generated_github_actions_workflow();
    let (packet, _) = ci_packet::recorded_full_packet()?;
    assert!(packet.contains("ripr baseline diff --baseline .ripr/gate-baseline.json"));
    for surface in [workflow.as_str(), packet.as_str()] {
        assert!(!surface.contains("ripr baseline update"));
        assert!(!surface.contains("--remove-resolved"));
        assert!(!surface.contains("--adopt-new"));
        assert!(!surface.contains("--out .ripr/gate-baseline.json"));
    }
    Ok(())
}
#[test]
fn generated_workflow_label_events_neither_cancel_pushes_nor_run_in_advisory_mode()
-> Result<(), String> {
    let workflow = generated_github_actions_workflow();
    // A label gets its own concurrency group, so it cannot cancel a push run (#11753).
    assert!(workflow.contains(
        "-${{ (github.event.action == 'labeled' || github.event.action == 'unlabeled') && github.event.action || 'run' }}\n  cancel-in-progress: true"
    ));
    // The job skips label events unless a waiver-reading gate mode is set.
    let condition = workflow
        .lines()
        .find(|line| {
            line.trim_start()
                .starts_with("if: ${{ (github.event.action != 'labeled'")
        })
        .ok_or("missing label-event job condition")?;
    assert!(
        condition.contains("github.event.action != 'unlabeled'"),
        "{condition}"
    );
    assert!(
        condition.contains("vars.RIPR_GATE_MODE != '' && vars.RIPR_GATE_MODE != 'visible-only'"),
        "{condition}"
    );
    // Push, open and reopen runs stay unconditional: the `on:` types are unchanged.
    assert!(workflow.contains("types: [opened, synchronize, reopened, labeled, unlabeled]"));
    Ok(())
}
#[test]
fn init_generated_github_workflow_uploads_reports_and_makes_sarif_optional() -> Result<(), String> {
    let workflow = generated_github_actions_workflow();
    assert!(workflow.contains("name: RIPR advisory reports"));
    let upload = workflow_step(&workflow, "Upload RIPR report artifacts");
    assert!(
        upload.contains("          path: |\n            target/ripr\n            target/ci\n"),
        "{upload}"
    );
    assert!(workflow.contains("name: ripr-reports"));
    // An adopter repository has no xtask; the workflow must not call it.
    assert!(!workflow.contains("cargo xtask"));
    // The RIPR-source-tree-only cockpit step is gone from the adopter
    // workflow (F60-8).
    assert!(!workflow.contains("hashFiles('xtask/src/reports/operator.rs')"));
    // #5409: ripr does the comment JSON work; the YAML only calls GitHub.
    assert!(workflow.contains("| ripr pr-comments existing --root . --raw -"));
    assert!(workflow.contains("ripr pr-comments requests --root ."));
    assert!(workflow.contains("gh api --method \"$method\""));
    assert!(!workflow.contains("jq "));
    assert!(workflow.contains(
        "env.RIPR_UPLOAD_SARIF == 'true' && github.event_name != 'pull_request' && hashFiles('target/ripr/reports/ripr-seams.sarif')"
    ));
    assert!(
        workflow.contains("env.RIPR_UPLOAD_SARIF == 'true' && github.event_name == 'pull_request'")
    );

    // With SARIF off, the packet renders none for the upload steps to
    // find.
    let root = unique_command_test_dir("ci-packet-sarif-off");
    std::fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    let (commands, _) = ci_packet::recorded_commands(&root, Default::default(), None);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        !commands.iter().any(|line| line.contains("sarif")),
        "{commands:?}"
    );
    assert!(
        commands
            .iter()
            .any(|line| line.contains("--format repo-badge-json")),
        "{commands:?}"
    );
    Ok(())
}
#[test]
fn init_generated_github_workflow_names_cockpit_repair_commands() {
    let packet = include_str!("ci_packet.rs");
    assert!(packet.contains(
        "Safe next action: run `ripr first-action --root . --pr-guidance target/ripr/review/comments.json --out target/ripr/reports/first-useful-action.json --out-md target/ripr/reports/first-useful-action.md`"
    ));
    assert!(packet.contains(
        "Safe next action: run `ripr pr-review front-panel --root . --pr-guidance target/ripr/review/comments.json --out target/ripr/reports/pr-review-front-panel.json --out-md target/ripr/reports/pr-review-front-panel.md`"
    ));
    assert!(
        packet.contains("println!(\"Regenerate command: `ripr {}`.\", regenerate.join(\" \"));")
    );
}
#[test]
fn init_generated_github_workflow_groups_preview_languages_only_when_configured() {
    // The preview-promotion packets read the typed language config
    // (#2072), not the human "Enabled languages:" line, and disclose a
    // config failure instead of claiming "none configured" (#2182
    // review). The summary's own grouping reads the same enabled set
    // (`output::ci_summary` tests pin it).
    let packet = include_str!("ci_packet.rs");
    let packets = packet
        .split("fn preview_promotion_packets")
        .nth(1)
        .unwrap_or_default();
    assert!(packets.contains("crate::config::load_for_root(&self.root)"));
    assert!(packets.contains("Reading the language configuration failed"));
    assert!(packets.contains(
        "No TypeScript or Python preview languages are configured; preview promotion packets were not generated."
    ));
}
#[test]
fn init_generated_github_workflow_renders_the_summary_with_one_command() {
    let workflow = generated_github_actions_workflow();
    let summary = workflow_step(&workflow, "Add RIPR advisory summary");
    assert!(summary.contains("        if: always()\n        continue-on-error: true\n"));
    // #5409: the command reads the base ref and settings from the
    // workflow env, so the step passes no flags.
    assert!(
        summary.contains("          ripr reports ci-summary --root . >> \"$GITHUB_STEP_SUMMARY\""),
        "{summary}"
    );
    assert!(!summary.contains("RIPR_BASE_REF"));
    // #5236 review: when the install failed, the step still writes a
    // summary that says so and where to look, instead of nothing.
    assert!(summary.contains("          RIPR_INSTALL_OUTCOME: ${{ steps.install.outcome }}\n"));
    let (guard, render) = summary
        .split_once("          ripr reports ci-summary")
        .unwrap_or_default();
    assert!(guard.contains("if [ \"${RIPR_INSTALL_OUTCOME:-}\" != success ]; then"));
    assert!(guard.contains("Next: open the Install ripr step log."));
    // The guard only prints fixed text; the summary itself is rendered
    // by the command, not by shell.
    for retired in ["markdown_inline", "repo_relative", "jq ", "echo "] {
        assert!(
            !render.contains(retired),
            "the summary step still carries `{retired}`"
        );
    }
    assert!(!workflow.contains("markdown_inline()"));
    // Every flag the step passes is one the command parses.
    let options = super::ci_summary::parse_ci_summary_options(&[
        "--root".to_string(),
        ".".to_string(),
        "--base-ref".to_string(),
        "trunk".to_string(),
        "--upload-sarif".to_string(),
        String::new(),
        "--gate-baseline".to_string(),
        String::new(),
        "--comment-mode".to_string(),
        String::new(),
    ]);
    assert_eq!(
        options.map(|options| options.base_ref),
        Ok("trunk".to_string())
    );
    // With no flags, the settings come from the workflow env: the PR base
    // first, then the repository default branch, and an explicit flag
    // still wins.
    let workflow_env = ci_packet::CiSettings {
        base_ref: String::new(),
        default_branch: "trunk".to_string(),
        upload_sarif: "true".to_string(),
        gate_baseline: ".ripr/gate-baseline.json".to_string(),
        comment_mode: "inline".to_string(),
        ..Default::default()
    };
    let from_env = super::ci_summary::parse_ci_summary_options_with(
        &["--root".to_string(), ".".to_string()],
        &workflow_env,
    );
    assert_eq!(
        from_env.map(|options| (
            options.base_ref,
            options.upload_sarif,
            options.gate_baseline,
            options.comment_mode
        )),
        Ok((
            "trunk".to_string(),
            "true".to_string(),
            ".ripr/gate-baseline.json".to_string(),
            "inline".to_string()
        ))
    );
    let pr_env = ci_packet::CiSettings {
        base_ref: "release".to_string(),
        ..workflow_env
    };
    let overridden = super::ci_summary::parse_ci_summary_options_with(
        &["--comment-mode".to_string(), "off".to_string()],
        &pr_env,
    );
    assert_eq!(
        overridden.map(|options| (options.base_ref, options.comment_mode)),
        Ok(("release".to_string(), "off".to_string()))
    );
    // #7368: with no base_ref/default_branch anywhere, the base stays
    // empty so the summary renders its fail-closed "no base derivable"
    // wording instead of inventing `origin/main`.
    let bare = super::ci_summary::parse_ci_summary_options(&[]);
    assert_eq!(bare.map(|options| options.base_ref), Ok(String::new()));
}
#[test]
fn init_generated_github_workflow_matches_smoke_fixture() -> Result<(), String> {
    use super::init_workflow::workflow_install_version;

    let workflow = generated_github_actions_workflow();
    let fixture = generated_workflow_smoke_fixture();
    // The analysis steps run inside `ripr reports ci-packet` (#4696). Its
    // own tests pin every command line a pull request run records and
    // each step's continue-on-error and always() semantics; this test
    // pins what is left in YAML and that the two meet.
    let (packet, failed) = ci_packet::recorded_full_packet()?;
    assert!(failed.is_empty(), "{failed:?}");
    // The packet's own tests name the agent-loop artifact paths.
    let packet_source = concat!(
        include_str!("ci_packet.rs"),
        include_str!("ci_packet_tests.rs")
    );
    let surface = format!("{workflow}\n{packet}\n{packet_source}");

    // The DX bar from #5409: a workflow an adopter can read in one sitting.
    let line_count = workflow.lines().count();
    assert!(
        line_count <= 150,
        "generated workflow is {line_count} lines; #5409 set 150 and brought it back there by installing through the release's ripr-check action instead of an inline installer"
    );

    assert!(workflow.contains("RIPR_UPLOAD_SARIF: \"true\""));
    // The install downloads the prebuilt release binary instead of
    // compiling ripr, so the job sets up no Rust toolchain or cargo
    // cache of its own.
    assert!(!workflow.contains("Swatinem/rust-cache"));
    assert!(!workflow.contains("dtolnay/rust-toolchain"));
    assert!(workflow.contains("RIPR_GATE_MODE: ${{ vars.RIPR_GATE_MODE || '' }}"));
    assert!(
        workflow.contains("RIPR_SUPPRESSION_POLICY: ${{ vars.RIPR_SUPPRESSION_POLICY || '' }}")
    );
    assert!(workflow.contains("actions/upload-artifact@v7"));
    assert!(workflow.contains("github/codeql-action/upload-sarif@v4"));
    assert_contains_all(&packet, "command", fixture.commands);
    assert!(packet_source.contains("\"preview-promote\","));
    assert_contains_all(&surface, "artifact path", fixture.artifact_paths);

    // Workflow hardening: the job token is not persisted into the
    // checkout that PR-controlled code runs in.
    assert!(workflow.contains("          persist-credentials: false #"));
    // #17925: the checkout holds one commit; the install step's
    // `fetch-base` input has the action fetch only the base branch.
    assert!(!workflow.contains("fetch-depth"));
    assert!(workflow.contains("          install-only: true\n          fetch-base: true # "));
    // Checked-in files under target/ripr and target/ci are removed before
    // any RIPR step, so gate inputs read "when present" come only from
    // this run. The analysis cache is restored outside the checkout, so
    // the cleanup cannot discard it and the restore cannot land a file
    // the cleanup was meant to remove.
    let cleanup = workflow_step(&workflow, "Remove checked-in RIPR artifacts");
    assert!(cleanup.contains("run: rm -rf target/ripr target/ci"));
    // #5409: the analysis step names the restored cache directory itself.
    let run = workflow_step(&workflow, "Run RIPR");
    assert!(run.contains("          RIPR_CACHE_DIR: ${{ runner.temp }}/ripr-cache\n"));
    let cache = workflow
        .split("\n\n")
        .find(|block| {
            block.contains(
                "      - uses: actions/cache@55cc8345863c7cc4c66a329aec7e433d2d1c52a9 # v6.1.0",
            )
        })
        .unwrap_or_default();
    assert!(cache.contains("          path: ${{ runner.temp }}/ripr-cache\n"));
    // The job token has write scopes, so the action is pinned to a SHA.
    assert!(!workflow.contains("actions/cache@v"));
    // #5208: the cache key pins the installed version — the generator
    // itself when released, the latest release when unreleased.
    assert!(cache.contains(&format!(
        "          key: ripr-cache-{}-${{{{ runner.os }}}}-",
        workflow_install_version(env!("CARGO_PKG_VERSION"))
    )));
    let cache_at = workflow
        .find("      - uses: actions/cache@55cc8345863c7cc4c66a329aec7e433d2d1c52a9")
        .unwrap_or(usize::MAX);
    let install_at = workflow.find("      - name: Install ripr").unwrap_or(0);
    let run_at = workflow.find("      - name: Run RIPR\n").unwrap_or(0);
    assert!(
        install_at < cache_at && cache_at < run_at,
        "the cache restores after the install and before the first analysis"
    );
    assert_step_before(
        &workflow,
        "Remove checked-in RIPR artifacts",
        "Install ripr",
    );
    assert_step_before(&workflow, "Remove checked-in RIPR artifacts", "Run RIPR");
    // #5409: the bot-author filter and the CR/LF folding of printed
    // messages live in `output::pr_inline_comment_github`, whose tests pin
    // them; the steps hand ripr the API pages and replay its requests.
    let capture = workflow_step(&workflow, "Capture existing RIPR inline comments");
    assert!(capture.contains("| ripr pr-comments existing --root . --raw -"));
    let publish = workflow_step(&workflow, "Publish RIPR inline comments");
    assert!(publish.contains("done < target/ripr/review/publish/requests.tsv"));
    // The conversation comment is on by default, but never for a fork or
    // Dependabot head, whose token cannot write, and it stays advisory.
    let summary = workflow_step(&workflow, "Publish RIPR summary comment");
    assert!(summary.contains("env.RIPR_SUMMARY_COMMENT != 'false'"));
    assert!(summary.contains("github.event.pull_request.head.repo.full_name == github.repository"));
    assert!(summary.contains("github.actor != 'dependabot[bot]'"));
    assert!(summary.contains("continue-on-error: true"));
    assert!(summary.contains("| ripr pr-comments summary --root . --raw -"));
    // #4452, #5409: the pull request values reach shell through job env,
    // never as `${{ }}` inside `run:`; the repository is the runner's own
    // GITHUB_REPOSITORY.
    assert!(workflow.contains(
        "    env:\n      PR_NUMBER: ${{ github.event.pull_request.number }}\n      PR_HEAD_SHA: ${{ github.event.pull_request.head.sha }}\n    steps:\n"
    ));
    assert!(!workflow.contains("REPO: ${{ github.repository }}"));
    assert!(summary.contains("\"repos/$GITHUB_REPOSITORY/issues/$PR_NUMBER/comments\""));
    assert!(summary.contains("--pull-request \"$PR_NUMBER\" --head-sha \"$PR_HEAD_SHA\""));
    assert!(summary.contains("done < target/ripr/review/summary/summary.tsv"));
    assert_step_before(&workflow, "Run RIPR", "Publish RIPR summary comment");

    assert_eq!(
        run,
        "      - name: Run RIPR\n        env:\n          RIPR_CACHE_DIR: ${{ runner.temp }}/ripr-cache\n        run: ripr reports ci-packet --root .",
        "the packet step has no condition or continue-on-error: a required \
             step's failure must fail the job"
    );
    assert_step_before(
        &workflow,
        "Capture existing RIPR inline comments",
        "Run RIPR",
    );
    assert_step_before(&workflow, "Run RIPR", "Publish RIPR inline comments");
    assert_step_before(&workflow, "Run RIPR", "Add RIPR advisory summary");

    let existing_comments = workflow_step(&workflow, "Capture existing RIPR inline comments");
    assert!(existing_comments.contains("env.RIPR_COMMENT_MODE != 'off'"));
    assert!(existing_comments.contains("GH_TOKEN: ${{ github.token }}"));
    assert!(existing_comments.contains("gh api --paginate --slurp"));
    assert!(existing_comments.contains("pulls/$PR_NUMBER/comments"));
    // The command's default output is the file the packet's plan reads.
    assert!(include_str!("pr/comments_github.rs").contains(
        "const DEFAULT_EXISTING_OUT: &str = \"target/ripr/review/existing-comments.json\";"
    ));
    // The capture runs before the guidance exists, so it cannot wait on it.
    assert!(!existing_comments.contains("hashFiles"));

    let publish_comments = workflow_step(&workflow, "Publish RIPR inline comments");
    assert!(publish_comments.contains("env.RIPR_COMMENT_MODE == 'inline'"));
    assert!(publish_comments.contains("hashFiles('target/ripr/review/comment-publish-plan.json')"));
    assert!(publish_comments.contains("--head-sha \"$PR_HEAD_SHA\""));
    assert!(publish_comments.contains(
        "gh api --method \"$method\" \"repos/$GITHUB_REPOSITORY/$endpoint\" --input \"$request\""
    ));

    // The packet writes the plan the publish step reads, and the comment
    // capture writes the file the plan reads.
    assert!(packet.contains(
        "--existing-comments target/ripr/review/existing-comments.json --token-available --write-permission"
    ));
    assert!(packet.contains("--out target/ripr/review/comment-publish-plan.json"));
    // Dependabot runs get a read-only token whatever the permissions say.
    assert!(packet_source.contains(
        "settings.actor == \"dependabot[bot]\" || settings.pr_author == \"dependabot[bot]\""
    ));
    assert!(packet_source.contains("\"--no-write-permission\""));
    // first-pr checks the review cards were built for its base; the
    // cards use the PR's base, so first-pr must too (F60-8).
    assert!(packet.contains("ripr review-comments --root . --base origin/main --head HEAD"));
    assert!(packet.contains("ripr first-pr --root . --base origin/main --head HEAD"));
    assert!(packet_source.contains("\"/top_actionable_seams/0/seam_id\""));

    let artifact_upload = workflow_step(&workflow, "Upload RIPR report artifacts");
    assert!(artifact_upload.contains("if-no-files-found: ignore"));
    for path in ["            target/ripr\n", "            target/ci\n"] {
        assert!(
            artifact_upload.contains(path),
            "artifact upload must include {path}"
        );
    }

    for step in fixture.yaml_advisory_steps {
        let block = workflow_step(&workflow, step);
        assert!(
            block.contains("continue-on-error: true"),
            "`{step}` must remain advisory/non-blocking"
        );
    }
    for step in ["Upload RIPR diff findings", "Upload RIPR repo seams"] {
        assert!(
            workflow_step(&workflow, step).contains("env.RIPR_UPLOAD_SARIF == 'true'"),
            "`{step}` must stay gated by RIPR_UPLOAD_SARIF"
        );
    }
    // #11145: `continue-on-error` turns a rejected upload (private
    // repository without Code Security, code scanning off, read-only fork
    // token) into a green step. The explanation fires on the upload
    // steps' own outcome, so it names both ids, names the fix, and does
    // not fire when no upload ran.
    let upload_ids = [
        ("Upload RIPR diff findings", "id: sarif_findings"),
        ("Upload RIPR repo seams", "id: sarif_seams"),
    ];
    for (step, id) in upload_ids {
        assert!(
            workflow_step(&workflow, step).contains(id),
            "`{step}` needs `{id}`"
        );
    }
    let explain = workflow_step(&workflow, "Explain failed SARIF upload");
    assert!(
        explain.contains("steps.sarif_findings.outcome == 'failure'")
            && explain.contains("steps.sarif_seams.outcome == 'failure'"),
        "{explain}"
    );
    assert!(explain.contains("always()"), "{explain}");
    assert!(explain.contains("continue-on-error: true"), "{explain}");
    assert!(
        explain.contains("set RIPR_UPLOAD_SARIF to false")
            && explain.contains("GitHub Code Security"),
        "{explain}"
    );
    // Failure only: the whole `if:` is exactly this condition, so no
    // success/skipped/`!=` branch can be added without failing here. The
    // behavior (failure runs it; success, skipped, cancelled do not) is
    // pinned by `explain_failed_sarif_upload_condition_follows_the_upload_outcomes`.
    assert!(
        explain.contains(
            "if: always() && (steps.sarif_findings.outcome == 'failure' || steps.sarif_seams.outcome == 'failure')\n"
        ),
        "{explain}"
    );
    assert!(
        explain.contains("Usual causes include")
            && explain.contains("log of the failed upload step"),
        "the warning must hedge the cause and point at the failed step's log: {explain}"
    );
    // #17655: a read-only `pull-requests` token fails a publish step with a
    // bare HTTP 403 behind continue-on-error. The failing write itself
    // prints one warning that names the permission and the switches, and
    // still fails the step; no extra step, so the workflow stays in budget.
    let publish_failed = "</dev/null >/dev/null || { echo \"::warning title=RIPR comment publish failed::RIPR could not write to this pull request (gh error above). The usual cause is a job token without pull-requests: write. To stop writing, set the RIPR_SUMMARY_COMMENT variable to false and keep RIPR_COMMENT_MODE off.\"; exit 1; }\n";
    for step in [
        "Publish RIPR summary comment",
        "Publish RIPR inline comments",
    ] {
        let block = workflow_step(&workflow, step);
        assert_eq!(block.matches(publish_failed).count(), 1, "{block}");
        assert_eq!(block.matches("gh api --method").count(), 1, "{block}");
    }
    // The SARIF renders stay gated by RIPR_UPLOAD_SARIF inside the packet.
    assert!(packet.contains("--format sarif"));
    // The repo seam SARIF renders on manual runs only (#14300); the
    // recorded packet is a pull request run.
    assert!(!packet.contains("--format repo-sarif"));
    assert!(packet_source.contains("let sarif = self.settings.upload_sarif == \"true\";"));
    assert!(packet_source.contains("sarif && !pr,"));

    let artifact_check = packet_source
        .split("fn check_advisory_artifacts")
        .nth(1)
        .unwrap_or_default();
    assert!(artifact_check.contains("::warning::"));
    assert!(artifact_check.contains("{GATE_DECISION} (RIPR_GATE_MODE is set)"));
    assert!(packet_source.contains("No RIPR PR review front-panel inputs were available."));
    assert!(packet_source.contains("No RIPR report-packet index inputs were available."));

    // #3906 (F60-1): before and after would both be this HEAD, so verify
    // has no movement to compare and exits 2 on every run. CI writes the
    // before side only; the repair's after phase writes the rest where
    // the test edit happens.
    for forbidden in fixture.forbidden_fragments {
        assert!(
            !workflow.contains(forbidden) && !packet.contains(forbidden),
            "generated workflow must not enable `{forbidden}` by default"
        );
    }
    assert!(!packet.contains("ripr agent verify"));
    Ok(())
}
#[test]
fn init_ci_github_writes_workflow_and_preserves_existing_config() -> Result<(), String> {
    let dir = unique_command_test_dir("init-ci");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;
    crate::git::run_git(&dir, &["init", "-q"]).map_err(|err| format!("git init: {err}"))?;
    let config = dir.join(CONFIG_FILE_NAME);
    std::fs::write(&config, "# existing policy\n")
        .map_err(|err| format!("write existing config: {err}"))?;

    init(&args(&[
        "--root",
        &dir.display().to_string(),
        "--ci",
        "github",
    ]))?;

    let config_text =
        std::fs::read_to_string(&config).map_err(|err| format!("read config: {err}"))?;
    let workflow_path = dir.join(".github/workflows/ripr.yml");
    let workflow =
        std::fs::read_to_string(&workflow_path).map_err(|err| format!("read workflow: {err}"))?;
    assert_eq!(config_text, "# existing policy\n");
    assert!(workflow.contains("RIPR advisory reports"));
    assert!(workflow.contains("continue-on-error: true"));
    assert!(workflow.contains("actions/upload-artifact@v7"));
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
#[test]
fn init_ci_github_refuses_existing_workflow_without_force() -> Result<(), String> {
    let dir = unique_command_test_dir("init-ci-existing");
    let workflow_dir = dir.join(".github/workflows");
    std::fs::create_dir_all(&workflow_dir).map_err(|err| format!("create workflow dir: {err}"))?;
    crate::git::run_git(&dir, &["init", "-q"]).map_err(|err| format!("git init: {err}"))?;
    let workflow = workflow_dir.join("ripr.yml");
    std::fs::write(&workflow, "name: Existing\n")
        .map_err(|err| format!("write existing workflow: {err}"))?;

    let result = init(&args(&[
        "--root",
        &dir.display().to_string(),
        "--ci",
        "github",
    ]));
    assert!(matches!(result, Err(message) if message.contains("already exists")));
    assert!(!dir.join(CONFIG_FILE_NAME).exists());
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
#[test]
#[cfg(unix)]
fn init_force_replaces_symlink_without_clobbering_target() -> Result<(), String> {
    // #2101: a pre-placed ripr.toml symlink plus --force must not
    // clobber the symlink target; the link itself is replaced by a
    // regular config file.
    let dir = unique_command_test_dir("init-force-symlink");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;
    let target = dir.join("target.txt");
    std::fs::write(&target, "do not clobber\n").map_err(|err| format!("write target: {err}"))?;
    let config = dir.join(CONFIG_FILE_NAME);
    std::os::unix::fs::symlink(&target, &config).map_err(|err| format!("plant symlink: {err}"))?;

    init(&args(&["--root", &dir.display().to_string(), "--force"]))?;

    let target_text =
        std::fs::read_to_string(&target).map_err(|err| format!("read target: {err}"))?;
    assert_eq!(target_text, "do not clobber\n");
    let metadata =
        std::fs::symlink_metadata(&config).map_err(|err| format!("stat config: {err}"))?;
    assert!(metadata.file_type().is_file());
    let config_text =
        std::fs::read_to_string(&config).map_err(|err| format!("read config: {err}"))?;
    assert!(config_text.contains("[analysis]"));
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn explain_requires_selector() {
    assert_eq!(
        explain(&args(&[])),
        Err("missing finding selector; pass a finding id (e.g. `probe:src_lib.rs:error_path:abc123`) or `file:line`. Run `ripr check --json` to list finding ids".to_string())
    );
}

/// The regression this guards is not a missing suggestion but a missing
/// *error*: the positional-selector arm accepted any token, so a mistyped
/// flag became the finding selector and `explain` ran a full analysis
/// against `--fromm` as if it were a finding id. A flag-shaped token must
/// be rejected as a flag, with the suggestion the parser now routes to.
#[test]
fn explain_suggests_the_nearest_flag_instead_of_taking_a_typo_as_the_selector() {
    assert_eq!(
        explain(&args(&["--fromm", "artifact.json"])),
        Err(
            "unknown explain argument \"--fromm\". Did you mean `--from`? \
                 Run `ripr explain --help`."
                .to_string()
        )
    );
}

/// A `file:line` selector may legitimately begin with `-`, because
/// `app/selector.rs` splits on the last `:` and accepts any path. Guarding
/// the positional arm on the `-` prefix alone would reject
/// `-generated.rs:42`, a previously usable selector, with no `--`
/// end-of-options escape to recover it. The token must reach selector
/// handling, while a genuine typo still gets the suggestion.
///
/// The selector is explained against an empty `--diff` so the test never
/// analyzes the host checkout's diff against its default branch, which on
/// a PR with a large Rust diff took over thirty minutes.
#[test]
fn explain_keeps_dash_prefixed_file_line_selectors() -> Result<(), String> {
    let dir =
        std::env::temp_dir().join(format!("ripr-explain-dash-selector-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|error| format!("create {dir:?}: {error}"))?;
    let diff = dir.join("empty.diff");
    std::fs::write(&diff, "").map_err(|error| format!("write {diff:?}: {error}"))?;
    let diff_arg = diff.to_string_lossy().into_owned();
    let unknown_argument_error =
        "unknown explain argument \"-generated.rs:42\". Run `ripr explain --help`.";
    let result = explain(&args(&["--diff", &diff_arg, "-generated.rs:42"]));
    let _ = std::fs::remove_dir_all(&dir);
    assert_ne!(
        result,
        Err(unknown_argument_error.to_string()),
        "a dash-prefixed file:line selector must not be treated as a flag"
    );
    assert!(
        !matches!(&result, Err(message) if message.contains("unknown explain argument")),
        "unexpected unknown-argument rejection: {result:?}"
    );

    assert_eq!(
        explain(&args(&["--fromm", "artifact.json"])),
        Err(
            "unknown explain argument \"--fromm\". Did you mean `--from`? \
                 Run `ripr explain --help`."
                .to_string()
        )
    );
    Ok(())
}

/// Also pins that the `!value.starts_with('-')` guard on the positional
/// arm did not cost `explain` its selector: `probe:...` is still accepted
/// there, so the rejected token is the trailing `"extra"`. Were the guard
/// wrong, this error would name `probe:...` instead.
#[test]
fn explain_rejects_unexpected_argument_after_selector() {
    assert_eq!(
        explain(&args(&["probe:src_lib_rs:10:return_value", "extra"])),
        Err("unknown explain argument \"extra\". Run `ripr explain --help`.".to_string())
    );
}
#[test]
fn explain_requires_values_for_value_flags() {
    assert_eq!(
        explain(&args(&["--root"])),
        Err("missing value for --root; pass a value right after it".to_string())
    );
    assert_eq!(
        explain(&args(&["--base"])),
        Err("missing value for --base; pass a value right after it".to_string())
    );
    assert_eq!(
        explain(&args(&["--diff"])),
        Err("missing value for --diff; pass a value right after it".to_string())
    );
    assert_eq!(
        explain(&args(&["--perl-facts"])),
        Err("missing value for --perl-facts; pass a value right after it".to_string())
    );
    assert_eq!(
        explain(&args(&["--suppression-policy"])),
        Err("missing value for --suppression-policy; pass a value right after it".to_string())
    );
    assert_eq!(
        explain(&args(&["--path"])),
        Err("missing value for --path; pass a value right after it".to_string())
    );
    assert_eq!(
        explain(&args(&["--exclude"])),
        Err("missing value for --exclude; pass a value right after it".to_string())
    );
}

/// #9340: the printed `ripr explain --path/--exclude` line from a scoped
/// check must parse, and a pattern `check` would refuse must fail the
/// same way rather than as an unknown flag.
#[test]
fn explain_accepts_path_and_exclude_and_rejects_a_dotdot_pattern() {
    let unknown = "unknown explain argument \"--path\"";
    let missing_root = explain(&args(&[
        "--root",
        "missing-ripr-root-for-explain-scope",
        "--path",
        "src/lib.rs",
        "--exclude",
        "generated/**",
        "probe:src_lib.rs:error_path:abcd",
    ]));
    assert!(
        matches!(
            &missing_root,
            Err(message)
                if !message.contains(unknown)
                    && !message.contains("unknown explain argument \"--exclude\"")
                    && message.contains("missing-ripr-root-for-explain-scope")
        ),
        "`--path`/`--exclude` must parse and reach the root-dependent failure: {missing_root:?}"
    );
    let refusal = explain(&args(&[
        "--path",
        "../escape",
        "probe:src_lib.rs:error_path:abcd",
    ]));
    assert!(refusal.is_err(), "dot-dot --path must fail: {refusal:?}");
    let err = refusal.err().unwrap_or_default();
    assert!(
        err.contains("--path pattern \"../escape\"") && err.contains("`..` segment"),
        "explain must reuse check's pattern refusal, not an unknown-flag error: {err}"
    );
    assert!(
        !err.contains("unknown explain argument"),
        "dot-dot --path must not look like an unknown flag: {err}"
    );
}

/// #4319: the synopsis reads `[--base REV|--diff PATH]` — alternatives —
/// but the loader gives `--diff` precedence and never validates `--base`
/// beside it, so both flags on one command line silently analyzed the
/// diff while appearing to assert the base. The conflict must fail at
/// parse time (before any pipeline run), in either flag order, and before
/// the selector requirement. Message pinned verbatim.
#[test]
fn explain_rejects_base_and_diff_together_at_parse_time() {
    let expected = Err(
        "explain --base cannot be combined with --diff: --base and --diff are alternative diff sources; pass one"
            .to_string(),
    );
    assert_eq!(
        explain(&args(&[
            "--diff",
            "sample.diff",
            "--base",
            "refs/heads/nope",
            "probe:src_lib.rs:error_path:abcd",
        ])),
        expected
    );
    assert_eq!(
        explain(&args(&[
            "--base",
            "refs/heads/nope",
            "--diff",
            "sample.diff"
        ])),
        expected,
        "the conflict must not depend on flag order or selector presence"
    );
}

/// `--from` scope flags are assertions verified against the recording
/// (RIPR-SPEC-0140, `app/check_artifact.rs::verify_scope_assertions`),
/// not alternative diff sources, so the fresh-run conflict must not fire
/// on the reuse path. The parse proceeds past the gate and fails later,
/// on the missing artifact — never with the conflict message.
#[test]
fn explain_keeps_base_and_diff_as_from_artifact_assertions() {
    let result = explain(&args(&[
        "--from",
        "does-not-exist.json",
        "--diff",
        "sample.diff",
        "--base",
        "refs/heads/nope",
        "probe:src_lib.rs:error_path:abcd",
    ]));
    assert!(
        !matches!(&result, Err(message) if message.contains("cannot be combined with --diff")),
        "`--from` + `--base` + `--diff` is the reuse-verification path, not a diff-source conflict: {result:?}"
    );
}

pub(super) fn outcome_before_json() -> &'static str {
    r#"{
  "schema_version": "0.2",
  "scope": "repo",
  "seams": [
    {
      "seam_id": "seam-a",
      "kind": "predicate_boundary",
      "file": "src/pricing.rs",
      "line": 42,
      "grip_class": "weakly_gripped",
      "related_tests": [
        {"oracle_kind": "exact_value", "oracle_strength": "weak"}
      ],
      "observed_values": ["50"],
      "missing_discriminators": [
        {"value": "threshold equality", "reason": "not observed"}
      ]
    }
  ]
}"#
}

pub(super) fn outcome_after_json() -> &'static str {
    r#"{
  "schema_version": "0.2",
  "scope": "repo",
  "seams": [
    {
      "seam_id": "seam-a",
      "kind": "predicate_boundary",
      "file": "src/pricing.rs",
      "line": 42,
      "grip_class": "strongly_gripped",
      "related_tests": [
        {"oracle_kind": "exact_value", "oracle_strength": "strong"}
      ],
      "observed_values": ["50", "100"],
      "missing_discriminators": []
    }
  ]
}"#
}

fn calibration_repo_json() -> &'static str {
    r#"{
  "schema_version": "0.2",
  "scope": "repo",
  "seams": [
    {
      "seam_id": "seam-a",
      "kind": "predicate_boundary",
      "file": "src/pricing.rs",
      "line": 42,
      "grip_class": "weakly_gripped",
      "related_tests": [],
      "observed_values": [],
      "missing_discriminators": []
    }
  ]
}"#
}

fn calibration_mutants_json() -> &'static str {
    r#"[{"id":"m1","seam_id":"seam-a","outcome":"missed","operator":"replace"}]"#
}
