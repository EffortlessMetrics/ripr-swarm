#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::suppression_policy::{
    self, AppliedSuppressionPolicy, SETTINGS_RELATIVE, SuppressionPolicySource,
};
use super::*;
use serde_json::Value;

#[test]
fn options_default_to_the_current_directory() {
    assert_eq!(
        parse_ci_packet_options(&[]),
        Ok(CiPacketOptions {
            root: PathBuf::from("."),
            steps: Vec::new(),
            quiet: false,
            suppression_policy: None,
        })
    );
    assert_eq!(
        parse_ci_packet_options(&args(&["--root", "repo"])).map(|options| options.root),
        Ok(PathBuf::from("repo"))
    );
    assert_eq!(
        parse_ci_packet_options(&args(&[
            "--step",
            "Capture pull request diff",
            "--step",
            "Run RIPR PR guidance report"
        ]))
        .map(|options| options.steps),
        Ok(args(&[
            "Capture pull request diff",
            "Run RIPR PR guidance report"
        ]))
    );
    assert_eq!(
        parse_ci_packet_options(&args(&["--quiet", "--root", "repo"])).map(|options| (
            options.quiet,
            options.root,
            options.steps
        )),
        Ok((true, PathBuf::from("repo"), Vec::new()))
    );
    assert!(matches!(
        parse_ci_packet_options(&args(&["--base", "main"])),
        Err(err) if err.contains("--base")
    ));
    assert!(matches!(
        parse_ci_packet_options(&args(&["--root", " "])),
        Err(err) if err.contains("--root")
    ));
}

#[test]
fn event_facts_read_like_workflow_expressions() {
    let event = serde_json::json!({
        "number": 7,
        "repository": {"default_branch": "trunk"},
        "pull_request": {
            "number": 7,
            "head": {"repo": {"full_name": "fork/repo"}},
            "user": {"login": "dependabot[bot]"},
            "labels": [{"name": "ripr-waive"}, {"color": "red"}]
        }
    });
    let settings = CiSettings::from_event(&event);
    assert_eq!(settings.pr_number, "7");
    assert_eq!(settings.event_number, "7");
    assert_eq!(settings.default_branch, "trunk");
    assert_eq!(settings.head_repo, "fork/repo");
    assert_eq!(settings.pr_author, "dependabot[bot]");
    assert_eq!(
        settings.labels,
        Ok(vec![Value::from("ripr-waive"), Value::Null])
    );
    let manual = CiSettings::from_event(&serde_json::json!({"ref": "refs/heads/main"}));
    assert_eq!(manual.pr_number, "");
    assert_eq!(manual.labels, Ok(Vec::new()));
    let malformed = CiSettings::from_event(&serde_json::json!({"pull_request": {"labels": ["x"]}}));
    assert!(matches!(&malformed.labels, Err(err) if !err.is_empty()));
}

#[test]
fn gate_mode_decides_whether_gate_critical_stages_are_advisory() {
    let mut settings = CiSettings::default();
    assert!(settings.advisory());
    settings.gate_mode = "visible-only".to_string();
    assert!(settings.advisory());
    settings.gate_mode = "baseline-check".to_string();
    assert!(!settings.advisory());
}

#[test]
fn top_seam_follows_the_retired_jq_query() {
    let seam = |text: &str| top_seam_id(text.as_bytes());
    assert_eq!(
        seam(r#"{"top_actionable_seams":[{"seam_id":"s1"},{"seam_id":"s2"}]}"#),
        Some("s1".to_string())
    );
    assert_eq!(seam(r#"{"top_actionable_seams":[]}"#), None);
    assert_eq!(seam(r#"{"top_actionable_seams":[{"seam_id":null}]}"#), None);
    assert_eq!(
        seam(r#"{"top_actionable_seams":[{"seam_id":"null"}]}"#),
        None
    );
    assert_eq!(seam(r#"{"top_actionable_seams":[{"seam_id":""}]}"#), None);
    assert_eq!(seam("not json"), None);
}

#[test]
fn recorded_labels_skip_empty_and_null() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-ci-packet-labels-{}-{}",
        std::process::id(),
        line!()
    ));
    fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let path = dir.join("labels.json");
    fs::write(&path, r#"{"labels":["ripr-waive",null,"","null","bug"]}"#)
        .map_err(|err| err.to_string())?;
    let labels = recorded_labels(&path);
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(labels, vec!["ripr-waive".to_string(), "bug".to_string()]);
    assert!(recorded_labels(&dir.join("absent.json")).is_empty());
    Ok(())
}

#[test]
fn recorded_packet_runs_each_step_with_its_present_inputs() -> Result<(), String> {
    let (packet, failed) = recorded_full_packet()?;
    assert!(failed.is_empty(), "{failed:?}");
    // Every command line, in the retired workflow's step order, with
    // every optional flag its input turns on.
    let expected = [
        "ripr pilot --root . --out target/ripr/pilot --mode ready --max-seams 5 --base origin/main",
        "ripr agent start --root . --seam-id seam-1 --out target/ripr/workflow",
        "ripr agent packet --root . --seam-id seam-1 --json > target/ripr/workflow/agent-packet.json.partial",
        "ripr reports gap-ledger --root . --repo-exposure target/ripr/reports/repo-exposure.json --out target/ripr/reports/gap-decision-ledger.json --out-md target/ripr/reports/gap-decision-ledger.md",
        "capture origin/main...HEAD > target/ripr/reports/pr.diff",
        "RIPR_CHECK_FINDINGS_BYTES=0 ripr check --root . --base origin/main --format json > target/ripr/pr/check.json",
        "ripr review-comments --root . --base origin/main --head HEAD --check-output target/ripr/pr/check.json --out target/ripr/review/comments.json",
        "ripr pr-comments plan --root . --pr-guidance target/ripr/review/comments.json --mode inline --event-name pull_request --pull-request 7 --head-repo owner/repo --base-repo owner/repo --out target/ripr/review/comment-publish-plan.json --out-md target/ripr/review/comment-publish-plan.md --existing-comments target/ripr/review/existing-comments.json --token-available --write-permission",
        "ripr check --root . --diff target/ripr/reports/pr.diff --format sarif > target/ripr/reports/ripr-findings.sarif",
        "ripr check --root . --mode ready --format repo-badge-json > target/ripr/reports/repo-ripr-badge.json",
        "ripr check --root . --mode ready --format repo-badge-shields > target/ripr/reports/repo-ripr-badge-shields.json",
        "ripr gate evaluate --root . --pr-guidance target/ripr/review/comments.json --mode acknowledgeable --out target/ripr/reports/gate-decision.json --out-md target/ripr/reports/gate-decision.md --repo-exposure target/ripr/reports/repo-exposure.json --labels-json target/ci/labels.json --sarif-policy target/ripr/reports/sarif-policy.json --agent-verify target/ripr/workflow/agent-verify.json --agent-receipt target/ripr/reports/agent-receipt.json --recommendation-calibration target/ripr/reports/recommendation-calibration.json --mutation-calibration target/ripr/reports/mutation-calibration.json --baseline .ripr/gate-baseline.json",
        "ripr baseline diff --baseline .ripr/gate-baseline.json --current target/ripr/reports/gate-decision.json --out target/ripr/reports/baseline-debt-delta.json --out-md target/ripr/reports/baseline-debt-delta.md",
        "ripr zero status --delta target/ripr/reports/baseline-debt-delta.json --out target/ripr/reports/ripr-zero-status.json --out-md target/ripr/reports/ripr-zero-status.md --baseline .ripr/gate-baseline.json --gate target/ripr/reports/gate-decision.json --pr-guidance target/ripr/review/comments.json --recommendation-calibration target/ripr/reports/recommendation-calibration.json",
        "ripr pr-ledger record --pr-number 7 --base origin/main --head HEAD --pr-guidance target/ripr/review/comments.json --out target/ripr/reports/pr-evidence-ledger.json --out-md target/ripr/reports/pr-evidence-ledger.md --gate target/ripr/reports/gate-decision.json --baseline-delta target/ripr/reports/baseline-debt-delta.json --zero-status target/ripr/reports/ripr-zero-status.json --recommendation-calibration target/ripr/reports/recommendation-calibration.json --agent-receipt target/ripr/reports/agent-receipt.json --coverage target/ripr/reports/coverage-summary.json --history .ripr/pr-evidence-ledger.jsonl --label ripr-waive",
        "ripr policy waiver-aging --root . --ledger target/ripr/reports/pr-evidence-ledger.json --out target/ripr/reports/waiver-aging.json --out-md target/ripr/reports/waiver-aging.md --history .ripr/pr-evidence-ledger.jsonl",
        "ripr policy suppression-health --root . --out target/ripr/reports/suppression-health.json --out-md target/ripr/reports/suppression-health.md",
        "ripr policy readiness --root . --out target/ripr/reports/policy-readiness.json --out-md target/ripr/reports/policy-readiness.md --gate-decision target/ripr/reports/gate-decision.json --baseline-delta target/ripr/reports/baseline-debt-delta.json --recommendation-calibration target/ripr/reports/recommendation-calibration.json --mutation-calibration target/ripr/reports/mutation-calibration.json --waiver-aging target/ripr/reports/waiver-aging.json --suppression-health target/ripr/reports/suppression-health.json",
        "ripr policy operations --root . --policy-readiness target/ripr/reports/policy-readiness.json --out target/ripr/reports/policy-operations.json --out-md target/ripr/reports/policy-operations.md --waiver-aging target/ripr/reports/waiver-aging.json --suppression-health target/ripr/reports/suppression-health.json --baseline-delta target/ripr/reports/baseline-debt-delta.json --gate-decision target/ripr/reports/gate-decision.json --recommendation-calibration target/ripr/reports/recommendation-calibration.json --mutation-calibration target/ripr/reports/mutation-calibration.json --preview-boundary target/ripr/reports/repo-exposure.json",
        "ripr policy history --root . --current target/ripr/reports/policy-operations.json --commit HEAD --out target/ripr/reports/policy-history.json --out-md target/ripr/reports/policy-history.md --history .ripr/policy-history.jsonl --pr-number 7",
        "ripr policy promote --to visible-only --operations target/ripr/reports/policy-operations.json --out target/ripr/reports/policy-promotion-visible-only.json --out-md target/ripr/reports/policy-promotion-visible-only.md --history target/ripr/reports/policy-history.json",
        "ripr policy promote --to acknowledgeable --operations target/ripr/reports/policy-operations.json --out target/ripr/reports/policy-promotion-acknowledgeable.json --out-md target/ripr/reports/policy-promotion-acknowledgeable.md --history target/ripr/reports/policy-history.json",
        "ripr policy promote --to baseline-check --operations target/ripr/reports/policy-operations.json --out target/ripr/reports/policy-promotion-baseline-check.json --out-md target/ripr/reports/policy-promotion-baseline-check.md --history target/ripr/reports/policy-history.json",
        "ripr policy promote --to calibrated-gate --operations target/ripr/reports/policy-operations.json --out target/ripr/reports/policy-promotion-calibrated-gate.json --out-md target/ripr/reports/policy-promotion-calibrated-gate.md --history target/ripr/reports/policy-history.json",
        "ripr assistant-loop proof --root . --pr-guidance target/ripr/review/comments.json --agent-packet target/ripr/workflow/agent-brief.json --before target/ripr/workflow/before.repo-exposure.json --after target/ripr/workflow/after.repo-exposure.json --receipt target/ripr/reports/agent-receipt.json --ledger target/ripr/reports/pr-evidence-ledger.json --out target/ripr/reports/test-oracle-assistant-proof.json --out-md target/ripr/reports/test-oracle-assistant-proof.md --coverage-frontier target/ripr/reports/coverage-grip-frontier.json --gate-decision target/ripr/reports/gate-decision.json",
        "ripr assistant-loop health --root . --proof target/ripr/reports/test-oracle-assistant-proof.json --out target/ripr/reports/assistant-loop-health.json --out-md target/ripr/reports/assistant-loop-health.md",
        "ripr first-action --root . --out target/ripr/reports/first-useful-action.json --out-md target/ripr/reports/first-useful-action.md --pr-guidance target/ripr/review/comments.json --assistant-proof target/ripr/reports/test-oracle-assistant-proof.json --gap-ledger target/ripr/reports/gap-decision-ledger.json --ledger target/ripr/reports/pr-evidence-ledger.json --baseline-delta target/ripr/reports/baseline-debt-delta.json --receipt target/ripr/reports/agent-receipt.json --gate-decision target/ripr/reports/gate-decision.json --coverage-frontier target/ripr/reports/coverage-grip-frontier.json --editor-context target/ripr/workflow/evidence-context.json --gap-base origin/main",
        "ripr pr-review front-panel --root . --out target/ripr/reports/pr-review-front-panel.json --out-md target/ripr/reports/pr-review-front-panel.md --pr-guidance target/ripr/review/comments.json --first-action target/ripr/reports/first-useful-action.json --assistant-proof target/ripr/reports/test-oracle-assistant-proof.json --assistant-health target/ripr/reports/assistant-loop-health.json --ledger target/ripr/reports/pr-evidence-ledger.json --baseline-delta target/ripr/reports/baseline-debt-delta.json --zero-status target/ripr/reports/ripr-zero-status.json --gate-decision target/ripr/reports/gate-decision.json --recommendation-calibration target/ripr/reports/recommendation-calibration.json --mutation-calibration target/ripr/reports/mutation-calibration.json --coverage-frontier target/ripr/reports/coverage-grip-frontier.json --receipt target/ripr/reports/agent-receipt.json",
        "ripr first-pr --root . --base origin/main --head HEAD --gap-ledger target/ripr/reports/gap-decision-ledger.json --first-action target/ripr/reports/first-useful-action.json --review-comments target/ripr/review/comments.json --agent-packet target/ripr/workflow/agent-packet.json --gate-decision target/ripr/reports/gate-decision.json --receipts-dir target/ripr/receipts --output-dir target/ripr/reports",
        "ripr reports index --root . --reports-dir target/ripr/reports --review-dir target/ripr/review --receipts-dir target/ripr/receipts --workflow-dir target/ripr/workflow --agent-dir target/ripr/agent --pilot-dir target/ripr/pilot --ci-dir target/ci --out target/ripr/reports/index.json --out-md target/ripr/reports/index.md",
        "ripr agent status --root . --json > target/ripr/workflow/agent-status.json",
        "ripr agent status --root . > target/ripr/workflow/agent-status.md",
        "ripr agent review-summary --root . --json > target/ripr/workflow/agent-review-summary.json",
        "ripr agent review-summary --root . > target/ripr/workflow/agent-review-summary.md",
    ];
    assert_eq!(packet.lines().collect::<Vec<_>>(), expected);
    Ok(())
}

/// #14081: a failing gate exit is worded from the decision the child
/// wrote, so the step's `::error` annotation states the verdict.
#[test]
fn a_failing_gate_step_states_the_decision_it_wrote() {
    let argv = args(&["gate", "evaluate", "--mode", "acknowledgeable"]);
    let fallback = |code: i32| {
        let pointer = if code == 3 {
            ": the gate blocked; see target/ripr/reports/gate-decision.md"
        } else {
            ""
        };
        Err(format!(
            "`ripr gate evaluate --mode acknowledgeable` exited {code}{pointer}"
        ))
    };
    let blocked = br#"{"status":"blocked","mode":"acknowledgeable","summary":{"blocking":1},"decisions":[{"decision":"blocking","gate_reason":"no label","placement":{"path":"src/a.rs","line":4}}]}"#;
    let config = br#"{"status":"config_error","mode":"acknowledgeable","config_errors":["labels are unreadable"]}"#;
    let result =
        |code, decision: Option<&[u8]>| gate_stage_result(code, &argv, "acknowledgeable", decision);

    assert_eq!(result(Some(0), Some(blocked)), Ok(()));
    assert_eq!(
        result(Some(3), Some(blocked)),
        Err("RIPR gate blocked this pull request under acknowledgeable mode: 1 blocking gap; first: no label [src/a.rs:4]. See the gate verdict at the top of the job summary, or gate-decision.md in the ripr-reports artifact.".to_string())
    );
    assert_eq!(
        result(Some(2), Some(config)),
        Err("RIPR gate could not evaluate this pull request under acknowledgeable mode (configuration error, not a finding about the code): labels are unreadable".to_string())
    );

    // A decision that is not this run's keeps the command line and exit
    // code: the status the exit code means must be the one written, the
    // mode must be this run's, and the document must be readable.
    assert_eq!(result(Some(2), Some(blocked)), fallback(2));
    assert_eq!(result(Some(3), Some(config)), fallback(3));
    assert_eq!(result(Some(1), Some(blocked)), fallback(1));
    assert_eq!(result(Some(3), None), fallback(3));
    assert_eq!(result(Some(3), Some(b"{not json")), fallback(3));
    assert_eq!(
        gate_stage_result(Some(3), &argv, "calibrated-gate", Some(blocked)),
        fallback(3)
    );
    assert_eq!(
        result(None, Some(blocked)),
        Err("`ripr gate evaluate --mode acknowledgeable` was terminated by a signal".to_string())
    );
}

/// #14081: an unknown `RIPR_GATE_MODE` fails the gate step with the
/// gate's own refusal and runs no gate command; the rest of the packet
/// still runs.
#[test]
fn an_unknown_gate_mode_fails_the_gate_step_without_running_it() -> Result<(), String> {
    let (packet, failed) = recorded_packet_with(
        CiSettings {
            gate_mode: "visible_only".to_string(),
            ..full_packet_settings()
        },
        None,
    )?;
    assert_eq!(failed, ["Evaluate RIPR gate decision"]);
    assert!(!packet.contains("ripr gate evaluate"), "{packet}");
    assert!(packet.contains("ripr pr-ledger record "), "{packet}");

    let (packet, failed) = recorded_full_packet()?;
    assert!(failed.is_empty(), "{failed:?}");
    assert!(packet.contains("ripr gate evaluate "), "{packet}");
    Ok(())
}

/// #11143 pin: the PR-guidance producer is the only packet child that
/// runs with the findings-array byte budget disabled, so a >1 MB check
/// document still reaches `review-comments` as a complete document while
/// every other stage keeps the ambient budget.
#[test]
fn only_pr_guidance_check_runs_without_the_findings_budget() -> Result<(), String> {
    let (packet, failed) = recorded_full_packet()?;
    assert!(failed.is_empty(), "{failed:?}");
    let override_prefix = format!("{CHECK_FINDINGS_BYTES_ENV}=0 ");
    let carrying: Vec<&str> = packet
        .lines()
        .filter(|line| line.contains(CHECK_FINDINGS_BYTES_ENV))
        .collect();
    assert_eq!(
        carrying,
        [format!("{override_prefix}ripr check --root . --base origin/main --format json > target/ripr/pr/check.json").as_str()],
        "exactly the PR-guidance producer carries the override: {carrying:?}"
    );
    Ok(())
}

/// Each expression the retired steps read stays bound to its own field:
/// the PR base and number for the guidance and PR ledger, `event.number`
/// for policy history, and the default branch for a manual run's
/// first-pr base (the full packet uses one value for each pair).
#[test]
fn each_step_reads_its_own_event_field() -> Result<(), String> {
    let line = |packet: &str, prefix: &str| -> String {
        packet
            .lines()
            .find(|line| line.starts_with(prefix))
            .unwrap_or_default()
            .to_string()
    };
    let (pr, failed) = recorded_packet_with(
        CiSettings {
            base_ref: "release".to_string(),
            default_branch: "trunk".to_string(),
            pr_number: "7".to_string(),
            event_number: "8".to_string(),
            ..full_packet_settings()
        },
        None,
    )?;
    assert!(failed.is_empty(), "{failed:?}");
    assert!(line(&pr, "ripr review-comments ").contains(" --base origin/release "));
    assert!(line(&pr, "ripr first-pr ").contains(" --base origin/release "));
    assert!(line(&pr, "ripr pr-ledger record ").contains(" --pr-number 7 "));
    assert!(line(&pr, "ripr pr-comments plan ").contains(" --pull-request 7 "));
    assert!(line(&pr, "ripr policy history ").ends_with(" --pr-number 8"));

    let (manual, failed) = recorded_packet_with(
        CiSettings {
            event_name: "workflow_dispatch".to_string(),
            base_ref: String::new(),
            default_branch: "trunk".to_string(),
            pr_number: String::new(),
            event_number: String::new(),
            ..full_packet_settings()
        },
        None,
    )?;
    assert!(failed.is_empty(), "{failed:?}");
    assert!(line(&manual, "ripr first-pr ").contains(" --base origin/trunk "));
    assert!(!manual.contains("ripr review-comments "), "{manual}");
    assert!(!line(&manual, "ripr policy history ").contains("--pr-number"));
    Ok(())
}

/// On a pull request the repo seam SARIF repeated the diff SARIF's alerts
/// on every changed line (a second code-scanning category over the same
/// lines), so it renders only on a manual run. The diff SARIF stays on
/// pull requests, and `RIPR_UPLOAD_SARIF=false` still turns both off.
#[test]
fn repo_seam_sarif_renders_on_manual_runs_only() -> Result<(), String> {
    const SEAMS: &str = "--format repo-sarif > target/ripr/reports/ripr-seams.sarif";
    const FINDINGS: &str = "--format sarif > target/ripr/reports/ripr-findings.sarif";
    let (pr, failed) = recorded_full_packet()?;
    assert!(failed.is_empty(), "{failed:?}");
    assert!(pr.contains(FINDINGS), "{pr}");
    assert!(!pr.contains(SEAMS), "{pr}");

    let manual_settings = || CiSettings {
        event_name: "workflow_dispatch".to_string(),
        base_ref: String::new(),
        pr_number: String::new(),
        event_number: String::new(),
        ..full_packet_settings()
    };
    let (manual, failed) = recorded_packet_with(manual_settings(), None)?;
    assert!(failed.is_empty(), "{failed:?}");
    assert!(manual.contains(SEAMS), "{manual}");
    assert!(!manual.contains(FINDINGS), "{manual}");

    let (off, failed) = recorded_packet_with(
        CiSettings {
            upload_sarif: "false".to_string(),
            ..manual_settings()
        },
        None,
    )?;
    assert!(failed.is_empty(), "{failed:?}");
    assert!(!off.contains(SEAMS), "{off}");
    Ok(())
}

/// #11146: an empty (or blank) `RIPR_COMMENT_MODE` means `off`, so the plan
/// stage must not run and fail with `unknown pr-comments plan mode ""`.
/// `plan` and an unknown value still plan (the unknown one fails loudly).
#[test]
fn empty_comment_mode_skips_the_inline_plan_like_off() -> Result<(), String> {
    let planned = |mode: &str| -> Result<bool, String> {
        let (packet, _failed) = recorded_packet_with(
            CiSettings {
                comment_mode: mode.to_string(),
                ..full_packet_settings()
            },
            None,
        )?;
        Ok(packet.contains("ripr pr-comments plan "))
    };
    assert!(planned("inline")?, "inline must plan");
    assert!(planned("plan")?, "plan must plan");
    assert!(
        planned("post")?,
        "an unknown mode must still reach the plan"
    );
    assert!(!planned("off")?, "off must not plan");
    assert!(!planned("")?, "empty must not plan");
    assert!(!planned("  ")?, "blank must not plan");
    // A padded value plans, and plans the trimmed mode (the summary reads
    // it the same way), never `--mode " inline"`.
    let (padded, _) = recorded_packet_with(
        CiSettings {
            comment_mode: " inline ".to_string(),
            ..full_packet_settings()
        },
        None,
    )?;
    let plan_line = padded
        .lines()
        .find(|line| line.starts_with("ripr pr-comments plan "))
        .unwrap_or_default();
    assert!(
        plan_line.contains(" --mode inline --event-name "),
        "{plan_line}"
    );
    Ok(())
}

#[test]
fn pilot_deadline_variable_reaches_the_pilot_step_only_when_set() -> Result<(), String> {
    // #11205: unset keeps pilot's default deadline and its automatic
    // cold-run extension; a set value is passed as an explicit hard limit.
    let pilot_line = |settings: CiSettings| -> Result<String, String> {
        let (packet, failed) = recorded_packet_with(settings, None)?;
        assert!(failed.is_empty(), "{failed:?}");
        packet
            .lines()
            .find(|line| line.starts_with("ripr pilot "))
            .map(str::to_string)
            .ok_or_else(|| format!("no pilot line in {packet}"))
    };
    assert_eq!(
        pilot_line(full_packet_settings())?,
        "ripr pilot --root . --out target/ripr/pilot --mode ready --max-seams 5 --base origin/main"
    );
    assert_eq!(
        pilot_line(CiSettings {
            pilot_timeout_ms: Some(900_000),
            ..full_packet_settings()
        })?,
        "ripr pilot --root . --out target/ripr/pilot --mode ready --max-seams 5 --base origin/main --timeout-ms 900000"
    );
    Ok(())
}

#[test]
fn pilot_deadline_is_a_distinct_argv_pair_with_the_exact_value() {
    let base = args(&[
        "pilot",
        "--root",
        ".",
        "--out",
        "target/ripr/pilot",
        "--mode",
        "ready",
        "--max-seams",
        "5",
    ]);
    assert_eq!(pilot_argv("", None), base);
    let mut with = base.clone();
    with.extend(args(&["--timeout-ms", "900000"]));
    assert_eq!(pilot_argv("", Some(900_000)), with);
    // #17423: a pull request's base reaches pilot as the same
    // `origin/<base_ref>` check and review-comments get.
    let mut on_pr = base;
    on_pr.extend(args(&["--base", "origin/release-1.2"]));
    assert_eq!(pilot_argv("release-1.2", None), on_pr);
}

#[test]
fn pilot_deadline_variable_is_a_positive_integer_or_refused() {
    assert_eq!(parse_pilot_timeout_ms(""), Ok(None));
    assert_eq!(parse_pilot_timeout_ms("  "), Ok(None));
    assert_eq!(parse_pilot_timeout_ms("900000"), Ok(Some(900_000)));
    assert_eq!(parse_pilot_timeout_ms(" 600000 "), Ok(Some(600_000)));
    for bad in ["0", "-5", "90s", "1.5", "abc"] {
        let refused = parse_pilot_timeout_ms(bad);
        assert!(
            matches!(&refused, Err(message) if message.contains("RIPR_PILOT_TIMEOUT_MS")
                && message.contains(bad)),
            "{bad:?} must be refused naming the variable: {refused:?}"
        );
    }
}

/// The YAML steps' `continue-on-error` and `always()`, as the packet
/// keeps them (#2009: SARIF and guidance producers block only when the
/// operator chose a blocking gate).
#[test]
fn stage_table_keeps_the_retired_step_semantics() {
    use Role::{Advisory, GateCritical, Required};
    use When::{Always, Success};
    let expected = [
        ("Generate RIPR pilot packet", Success, Advisory),
        ("Prepare RIPR editor-agent artifacts", Always, Advisory),
        ("Generate RIPR agent loop artifacts", Always, Advisory),
        ("Render RIPR gap decision ledger", Always, Advisory),
        ("Capture pull request diff", Success, Required),
        ("Run RIPR PR guidance report", Success, GateCritical),
        ("Plan RIPR inline comments", Always, Advisory),
        ("Capture RIPR gate labels", Always, Advisory),
        ("Render RIPR diff SARIF", Success, GateCritical),
        ("Render RIPR repo seam SARIF", Success, GateCritical),
        ("Render RIPR repo badge artifacts", Success, Advisory),
        ("Evaluate RIPR gate decision", Always, Required),
        ("Render RIPR baseline debt delta", Always, Advisory),
        ("Render RIPR Zero status", Always, Advisory),
        ("Render RIPR PR evidence ledger", Always, Advisory),
        ("Render RIPR waiver aging", Always, Advisory),
        ("Render RIPR suppression health", Always, Advisory),
        ("Render RIPR policy readiness", Always, Advisory),
        ("Render RIPR policy operations", Always, Advisory),
        ("Render RIPR policy history", Always, Advisory),
        ("Render RIPR policy promotion packets", Always, Advisory),
        ("Render RIPR preview promotion packets", Always, Advisory),
        ("Render RIPR test-oracle assistant proof", Always, Advisory),
        ("Render RIPR assistant loop health", Always, Advisory),
        ("Render RIPR first useful action", Always, Advisory),
        ("Render RIPR PR review front panel", Always, Advisory),
        ("Render RIPR first-pr start-here", Always, Advisory),
        ("Render RIPR report packet index", Always, Advisory),
        ("Render RIPR LLM work-loop summaries", Always, Advisory),
        ("Check RIPR advisory artifacts", Always, Advisory),
        ("Emit RIPR PR guidance annotations", Always, Advisory),
    ];
    let table = stage_table();
    let table: Vec<(&str, When, Role)> = table
        .iter()
        .map(|(name, when, role)| (name.as_str(), *when, *role))
        .collect();
    assert_eq!(table, expected);
}

/// `--step` alone runs the agent loop from the pilot summary's seam,
/// without the prepare step that sets it in a full run.
#[test]
fn the_agent_loop_runs_alone_with_step() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-ci-packet-agent-loop-{}-{}",
        std::process::id(),
        line!()
    ));
    fs::create_dir_all(root.join("target/ripr/pilot")).map_err(|err| err.to_string())?;
    fs::write(
        root.join("target/ripr/pilot/pilot-summary.json"),
        r#"{"top_actionable_seams":[{"seam_id":"seam-9"}]}"#,
    )
    .map_err(|err| err.to_string())?;
    // The recorded `agent start` writes nothing, so seed the brief it
    // would have written; the stage copies it for the editor.
    fs::create_dir_all(root.join("target/ripr/workflow")).map_err(|err| err.to_string())?;
    fs::write(root.join(WORKFLOW_AGENT_BRIEF_ARTIFACT), "brief").map_err(|err| err.to_string())?;
    let mut run = PacketRun {
        root: root.clone(),
        exe: PathBuf::from("ripr"),
        settings: CiSettings::default(),
        only: args(&["Generate RIPR agent loop artifacts"]),
        seen: Vec::new(),
        top_seam: None,
        failed: Vec::new(),
        gate_blocked: false,
        quiet: false,
        suppression_policy: None,
        recorded: Some(std::cell::RefCell::new(Vec::new())),
        suppression_settings_written: false,
        packet_materialized: false,
        suppression_policy_applied: false,
    };
    run.all_stages();
    let packet_copied = root.join(EDITOR_AGENT_PACKET_ARTIFACT).is_file();
    let brief_copied = root.join(EDITOR_AGENT_BRIEF_ARTIFACT).is_file();
    let _ = fs::remove_dir_all(&root);
    let commands = run
        .recorded
        .take()
        .map(std::cell::RefCell::into_inner)
        .unwrap_or_default();
    assert!(packet_copied && brief_copied, "{commands:?}");
    assert!(
        commands
            .iter()
            .any(|line| line
                == "ripr agent start --root . --seam-id seam-9 --out target/ripr/workflow"),
        "{commands:?}"
    );
    assert!(
        !commands.iter().any(|line| line.starts_with("ripr pilot")),
        "{commands:?}"
    );
    Ok(())
}

/// A FIFO at `pilot-summary.json` must not block the agent-loop `--step` path.
#[cfg(unix)]
#[test]
fn pilot_summary_fifo_does_not_block_ci_packet_agent_loop_step() -> Result<(), String> {
    use std::sync::mpsc;
    use std::time::Duration;

    let root = std::env::temp_dir().join(format!(
        "ripr-ci-packet-fifo-{}-{}",
        std::process::id(),
        line!()
    ));
    fs::create_dir_all(root.join("target/ripr/pilot")).map_err(|err| err.to_string())?;
    let summary = root.join("target/ripr/pilot/pilot-summary.json");
    let made = std::process::Command::new("mkfifo")
        .arg(&summary)
        .status()
        .map_err(|err| format!("mkfifo: {err}"))?;
    assert!(made.success(), "mkfifo failed");
    fs::create_dir_all(root.join("target/ripr/workflow")).map_err(|err| err.to_string())?;
    fs::write(root.join(WORKFLOW_AGENT_BRIEF_ARTIFACT), "brief").map_err(|err| err.to_string())?;
    let root_for_cleanup = root.clone();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut run = PacketRun {
            root,
            exe: PathBuf::from("ripr"),
            settings: CiSettings::default(),
            only: args(&["Generate RIPR agent loop artifacts"]),
            seen: Vec::new(),
            top_seam: None,
            failed: Vec::new(),
            gate_blocked: false,
            quiet: false,
            suppression_policy: None,
            recorded: Some(std::cell::RefCell::new(Vec::new())),
            suppression_settings_written: false,
            packet_materialized: false,
            suppression_policy_applied: false,
        };
        run.all_stages();
        let _ = tx.send(run.recorded.take().map(std::cell::RefCell::into_inner));
    });
    let commands = rx
        .recv_timeout(Duration::from_secs(10))
        .map_err(|err| format!("ci-packet agent loop blocked on fifo summary: {err}"))?
        .unwrap_or_default();
    assert!(
        !commands
            .iter()
            .any(|line| line.starts_with("ripr agent start --root . --seam-id")),
        "{commands:?}"
    );
    let _ = fs::remove_dir_all(&root_for_cleanup);
    Ok(())
}

/// A real child that exits `code` for `agent start`, so the stage's exit
/// handling (not the recorded seam) is what the tests exercise.
#[cfg(unix)]
fn agent_loop_after_start_exit(code: i32, tag: &str) -> Result<(bool, Result<(), String>), String> {
    use std::os::unix::fs::PermissionsExt;
    let root = std::env::temp_dir().join(format!(
        "ripr-ci-packet-start-exit-{tag}-{}",
        std::process::id()
    ));
    fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    let exe = root.join("fake-ripr.sh");
    fs::write(&exe, format!("#!/bin/sh\nexit {code}\n")).map_err(|err| err.to_string())?;
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).map_err(|err| err.to_string())?;
    let mut run = PacketRun {
        root: root.clone(),
        exe,
        settings: CiSettings::default(),
        only: Vec::new(),
        seen: Vec::new(),
        top_seam: None,
        failed: Vec::new(),
        gate_blocked: false,
        quiet: false,
        suppression_policy: None,
        recorded: None,
        suppression_settings_written: false,
        packet_materialized: false,
        suppression_policy_applied: false,
    };
    let result = run.agent_loop("seam-1");
    let wrote_brief = root.join(EDITOR_AGENT_BRIEF_ARTIFACT).exists();
    let _ = fs::remove_dir_all(&root);
    Ok((wrote_brief, result))
}

/// #11206: `ripr agent start` exiting 3 is a decline, not a failure.
#[cfg(unix)]
#[test]
fn agent_start_decline_is_not_a_failed_step() -> Result<(), String> {
    let (wrote_brief, result) = agent_loop_after_start_exit(3, "decline")?;
    assert_eq!(result, Ok(()));
    assert!(!wrote_brief, "a declined start writes no editor brief");
    Ok(())
}

/// Discriminating negative for the decline above: any other nonzero exit
/// from `agent start` stays a failure that names its exit code.
#[cfg(unix)]
#[test]
fn agent_start_operational_error_stays_a_failed_step() -> Result<(), String> {
    let (_, result) = agent_loop_after_start_exit(2, "error")?;
    let message = result.err().ok_or("exit 2 must remain an error")?;
    assert!(message.contains("exited 2"), "{message}");
    Ok(())
}

/// #7368: with neither `base_ref` nor `default_branch` in the event
/// payload, the first-pr stage must not compose the literal base
/// `origin/` (its recovery refspec is invalid); it skips and says why.
/// With a base available, the stage passes `origin/{base}` as before.
#[test]
fn first_pr_stage_fails_closed_when_no_base_is_derivable() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-ci-packet-first-pr-base-{}-{}",
        std::process::id(),
        line!()
    ));
    fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    // Seed stale start-here outputs from an earlier run so the skip must
    // clear them instead of leaving the earlier packet behind.
    fs::create_dir_all(root.join(REPORTS)).map_err(|err| err.to_string())?;
    for stale in ["start-here.json", "start-here.md"] {
        fs::write(root.join(REPORTS).join(stale), "stale").map_err(|err| err.to_string())?;
    }
    let mut empty_run = PacketRun {
        root: root.clone(),
        exe: PathBuf::from("ripr"),
        settings: CiSettings::default(),
        only: args(&["Render RIPR first-pr start-here"]),
        seen: Vec::new(),
        top_seam: None,
        failed: Vec::new(),
        gate_blocked: false,
        quiet: false,
        suppression_policy: None,
        recorded: Some(std::cell::RefCell::new(Vec::new())),
        suppression_settings_written: false,
        packet_materialized: false,
        suppression_policy_applied: false,
    };
    empty_run.all_stages();
    for stale in ["start-here.json", "start-here.md"] {
        assert!(
            !root.join(REPORTS).join(stale).exists(),
            "stale {stale} must be removed by the skip"
        );
    }
    let empty_commands = empty_run
        .recorded
        .take()
        .map(std::cell::RefCell::into_inner)
        .unwrap_or_default();
    assert!(
        !empty_commands.iter().any(|line| line.contains("first-pr")),
        "no first-pr command may run without a derivable base: {empty_commands:?}"
    );
    assert!(
        !empty_commands.iter().any(|line| line.contains("origin/")),
        "the literal origin/ base must never be composed: {empty_commands:?}"
    );

    let mut based_run = PacketRun {
        root: root.clone(),
        exe: PathBuf::from("ripr"),
        settings: CiSettings {
            base_ref: "trunk".to_string(),
            ..CiSettings::default()
        },
        only: args(&["Render RIPR first-pr start-here"]),
        seen: Vec::new(),
        top_seam: None,
        failed: Vec::new(),
        gate_blocked: false,
        quiet: false,
        suppression_policy: None,
        recorded: Some(std::cell::RefCell::new(Vec::new())),
        suppression_settings_written: false,
        packet_materialized: false,
        suppression_policy_applied: false,
    };
    based_run.all_stages();
    let _ = fs::remove_dir_all(&root);
    let based_commands = based_run
        .recorded
        .take()
        .map(std::cell::RefCell::into_inner)
        .unwrap_or_default();
    assert!(
        based_commands
            .iter()
            .any(|line| line.contains("first-pr") && line.contains("--base origin/trunk")),
        "a derivable base must keep producing the origin/<base> command: {based_commands:?}"
    );
    Ok(())
}

/// Runs the real gate stage against a child that exits `code`, optionally
/// after another required step failed, and returns the packet outcome.
/// A freshly written script can hit `ETXTBSY` ("Text file busy", os error
/// 26) when another test thread forks while the write handle is still
/// inherited; that spawn error is retried a few times, never an exit code.
#[cfg(unix)]
fn gate_stage_outcome(
    code: i32,
    earlier_required_failure: bool,
    tag: &str,
) -> Result<(Vec<String>, Result<(), CommandError>), String> {
    use std::os::unix::fs::PermissionsExt;
    let root = std::env::temp_dir().join(format!(
        "ripr-ci-packet-gate-exit-{tag}-{}",
        std::process::id()
    ));
    fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    let exe = root.join("fake-ripr.sh");
    fs::write(&exe, format!("#!/bin/sh\nexit {code}\n")).map_err(|err| err.to_string())?;
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).map_err(|err| err.to_string())?;
    let mut attempt = 0;
    let result = loop {
        attempt += 1;
        let mut run = PacketRun {
            root: root.clone(),
            exe: exe.clone(),
            settings: CiSettings {
                gate_mode: "baseline-check".to_string(),
                ..CiSettings::default()
            },
            only: Vec::new(),
            seen: Vec::new(),
            top_seam: None,
            failed: Vec::new(),
            gate_blocked: false,
            quiet: false,
            suppression_policy: None,
            recorded: None,
            suppression_settings_written: false,
            packet_materialized: false,
            suppression_policy_applied: false,
        };
        if earlier_required_failure {
            run.stage(
                "Capture pull request diff",
                When::Always,
                Role::Required,
                true,
                |_| Err("diff capture failed".to_string()),
            );
        }
        let mut text_file_busy = false;
        run.stage(GATE_STAGE, When::Always, Role::Required, true, |run| {
            let result = run.evaluate_gate();
            text_file_busy = matches!(&result, Err(err) if err.contains("(os error 26)"));
            result
        });
        if text_file_busy && attempt < 5 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            continue;
        }
        break Ok((run.failed.clone(), run.outcome()));
    };
    let _ = fs::remove_dir_all(&root);
    result
}

/// A blocked gate (child exit 3) is the packet's decision exit 3, not the
/// could-not-complete exit 2 an operational failure gets.
#[cfg(unix)]
#[test]
fn blocked_gate_makes_the_packet_exit_3() -> Result<(), String> {
    let (failed, outcome) = gate_stage_outcome(3, false, "blocked")?;
    assert_eq!(failed, vec![GATE_STAGE.to_string()]);
    let error = outcome.err().ok_or("a blocked gate must fail the packet")?;
    assert_eq!(error.exit_code(), 3, "{}", error.message());
    assert!(
        error.message().contains("gate-decision.md"),
        "{}",
        error.message()
    );
    Ok(())
}

/// Discriminating negative: a gate that could not complete (exit 2) stays
/// a could-not-complete packet failure.
#[cfg(unix)]
#[test]
fn gate_config_error_keeps_the_packet_at_exit_2() -> Result<(), String> {
    let (failed, outcome) = gate_stage_outcome(2, false, "config-error")?;
    assert_eq!(failed, vec![GATE_STAGE.to_string()]);
    let error = outcome.err().ok_or("a failed gate must fail the packet")?;
    assert_eq!(error.exit_code(), 2, "{}", error.message());
    assert!(error.message().contains(GATE_STAGE), "{}", error.message());
    Ok(())
}

/// A blocked gate never hides an operational failure: when another
/// required step failed too, the packet could not complete (exit 2).
#[cfg(unix)]
#[test]
fn blocked_gate_after_a_failed_required_step_exits_2() -> Result<(), String> {
    let (failed, outcome) = gate_stage_outcome(3, true, "blocked-and-failed")?;
    assert_eq!(
        failed,
        vec![
            "Capture pull request diff".to_string(),
            GATE_STAGE.to_string()
        ]
    );
    let error = outcome.err().ok_or("the packet must fail")?;
    assert_eq!(error.exit_code(), 2, "{}", error.message());
    Ok(())
}

/// A step without `always()` is skipped after a required step fails,
/// as GitHub skipped it; `always()` steps still run.
#[test]
fn a_required_failure_skips_only_the_success_steps() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-ci-packet-skip-{}-{}",
        std::process::id(),
        line!()
    ));
    fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    let mut run = PacketRun {
        root: root.clone(),
        exe: PathBuf::from("ripr"),
        settings: CiSettings {
            upload_sarif: "true".to_string(),
            ..CiSettings::default()
        },
        only: Vec::new(),
        seen: Vec::new(),
        top_seam: None,
        failed: Vec::new(),
        gate_blocked: false,
        quiet: false,
        suppression_policy: None,
        recorded: Some(std::cell::RefCell::new(Vec::new())),
        suppression_settings_written: false,
        packet_materialized: false,
        suppression_policy_applied: false,
    };
    run.stage("Required", When::Always, Role::Required, true, |_| {
        Err("boom".to_string())
    });
    let mut ran = Vec::new();
    run.stage(
        "Advisory after",
        When::Success,
        Role::Advisory,
        true,
        |_| {
            ran.push("success");
            Ok(())
        },
    );
    run.stage("Always after", When::Always, Role::Advisory, true, |_| {
        ran.push("always");
        Ok(())
    });
    run.stage(
        "Advisory failure",
        When::Always,
        Role::Advisory,
        true,
        |_| Err("soft".to_string()),
    );
    run.stage("Gate input", When::Always, Role::GateCritical, true, |_| {
        Err("gate input".to_string())
    });
    let _ = fs::remove_dir_all(&root);
    assert_eq!(ran, vec!["always"]);
    // Advisory gate mode: the gate input failure is advisory too.
    assert_eq!(run.failed, vec!["Required".to_string()]);
    run.settings.gate_mode = "baseline-check".to_string();
    run.stage("Gate input", When::Always, Role::GateCritical, true, |_| {
        Err("gate input".to_string())
    });
    assert_eq!(
        run.failed,
        vec!["Required".to_string(), "Gate input".to_string()]
    );
    Ok(())
}

fn recording_run(root: &Path) -> PacketRun {
    PacketRun {
        root: root.to_path_buf(),
        exe: PathBuf::from("ripr"),
        settings: CiSettings::default(),
        only: Vec::new(),
        seen: Vec::new(),
        top_seam: None,
        failed: Vec::new(),
        gate_blocked: false,
        quiet: false,
        suppression_policy: None,
        recorded: Some(std::cell::RefCell::new(Vec::new())),
        suppression_settings_written: false,
        packet_materialized: false,
        suppression_policy_applied: false,
    }
}

#[cfg(unix)]
fn link_scratch(label: &str) -> Result<(PathBuf, PathBuf, PathBuf), String> {
    let base = std::env::temp_dir().join(format!(
        "ripr-ci-packet-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0)
    ));
    let root = base.join("root");
    fs::create_dir_all(root.join("target/ripr/reports")).map_err(|e| e.to_string())?;
    fs::create_dir_all(root.join("target/ci")).map_err(|e| e.to_string())?;
    let sentinel = base.join("outside.txt");
    fs::write(&sentinel, "ORIG").map_err(|e| e.to_string())?;
    Ok((base, root, sentinel))
}

#[cfg(unix)]
#[test]
fn ripr_to_refuses_a_planted_leaf_link_and_truncates_a_regular_file() -> Result<(), String> {
    let (base, root, sentinel) = link_scratch("ripr-to")?;
    let mut run = recording_run(&root);
    // Positive control: a regular file is truncated and recreated.
    fs::write(root.join("target/ripr/reports/out.json"), "stale").map_err(|e| e.to_string())?;
    run.ripr_to(&[], "target/ripr/reports/out.json")?;
    let control = fs::read(root.join("target/ripr/reports/out.json")).map_err(|e| e.to_string());
    // Hostile: a planted leaf link.
    std::os::unix::fs::symlink(&sentinel, root.join("target/ripr/reports/link.json"))
        .map_err(|e| e.to_string())?;
    let refused = run.ripr_to(&[], "target/ripr/reports/link.json");
    let kept = fs::read_to_string(&sentinel).map_err(|e| e.to_string());
    let _ = fs::remove_dir_all(&base);
    assert_eq!(control?, b"".to_vec());
    assert!(refused.is_err(), "planted link was followed");
    assert_eq!(kept?, "ORIG");
    Ok(())
}

#[cfg(unix)]
#[test]
fn copy_refuses_a_planted_destination_link() -> Result<(), String> {
    let (base, root, sentinel) = link_scratch("copy")?;
    let mut run = recording_run(&root);
    fs::write(root.join("target/ripr/reports/src.json"), "NEW").map_err(|e| e.to_string())?;
    // Positive control.
    run.copy(
        "target/ripr/reports/src.json",
        "target/ripr/reports/dst.json",
    )?;
    let control =
        fs::read_to_string(root.join("target/ripr/reports/dst.json")).map_err(|e| e.to_string());
    std::os::unix::fs::symlink(&sentinel, root.join("target/ripr/reports/link.json"))
        .map_err(|e| e.to_string())?;
    let refused = run.copy(
        "target/ripr/reports/src.json",
        "target/ripr/reports/link.json",
    );
    let kept = fs::read_to_string(&sentinel).map_err(|e| e.to_string());
    let _ = fs::remove_dir_all(&base);
    assert_eq!(control?, "NEW");
    assert!(refused.is_err(), "planted link was followed");
    assert_eq!(kept?, "ORIG");
    Ok(())
}

#[cfg(unix)]
#[test]
fn labels_write_refuses_a_planted_leaf_link() -> Result<(), String> {
    let (base, root, sentinel) = link_scratch("labels")?;
    let mut run = recording_run(&root);
    run.settings.labels = Ok(Vec::new());
    std::os::unix::fs::symlink(&sentinel, root.join(LABELS_JSON)).map_err(|e| e.to_string())?;
    let refused = run.capture_labels();
    let kept = fs::read_to_string(&sentinel).map_err(|e| e.to_string());
    let _ = fs::remove_dir_all(&base);
    assert!(refused.is_err(), "planted link was followed");
    assert_eq!(kept?, "ORIG");
    Ok(())
}

/// `pr.diff` and its receipt are both written through the advisory writer.
#[cfg(unix)]
#[test]
fn pr_diff_and_receipt_refuse_planted_leaf_links() -> Result<(), String> {
    for planted in ["pr.diff", "pr-diff.receipt.json"] {
        let (base, root, sentinel) = link_scratch("pr-diff")?;
        let run_git = |args: &[&str]| -> Result<String, String> {
            crate::git::run_git(&root, args).map_err(|err| err.to_string())
        };
        run_git(&["init", "--initial-branch=main"])?;
        run_git(&["config", "user.email", "ripr@example.invalid"])?;
        run_git(&["config", "user.name", "ripr test"])?;
        run_git(&["config", "commit.gpgSign", "false"])?;
        fs::write(root.join("a.txt"), "one\n").map_err(|e| e.to_string())?;
        run_git(&["add", "a.txt"])?;
        run_git(&["commit", "-m", "base"])?;
        let base_sha = run_git(&["rev-parse", "HEAD"])?;
        run_git(&["update-ref", "refs/remotes/origin/main", &base_sha])?;
        fs::write(root.join("a.txt"), "two\n").map_err(|e| e.to_string())?;
        run_git(&["commit", "-am", "change"])?;
        std::os::unix::fs::symlink(&sentinel, root.join("target/ripr/reports").join(planted))
            .map_err(|e| e.to_string())?;
        let mut run = recording_run(&root);
        run.recorded = None;
        run.settings.base_ref = "main".to_string();
        let refused = run.capture_pull_request_diff();
        let kept = fs::read_to_string(&sentinel).map_err(|e| e.to_string());
        let _ = fs::remove_dir_all(&base);
        assert!(refused.is_err(), "{planted}: planted link was followed");
        assert_eq!(kept?, "ORIG", "{planted}");
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn ripr_to_and_copy_preserve_file_modes() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let (base, root, _sentinel) = link_scratch("modes")?;
    let mut run = recording_run(&root);
    let mode_of = |rel: &str| -> Result<u32, String> {
        fs::metadata(root.join(rel))
            .map(|meta| meta.permissions().mode() & 0o777)
            .map_err(|e| e.to_string())
    };
    let out = root.join("target/ripr/reports/out.json");
    fs::write(&out, "stale").map_err(|e| e.to_string())?;
    fs::set_permissions(&out, fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    run.ripr_to(&[], "target/ripr/reports/out.json")?;
    let redirected = mode_of("target/ripr/reports/out.json");
    let src = root.join("target/ripr/reports/src.json");
    fs::write(&src, "x").map_err(|e| e.to_string())?;
    fs::set_permissions(&src, fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    run.copy(
        "target/ripr/reports/src.json",
        "target/ripr/reports/dst.json",
    )?;
    let copied = mode_of("target/ripr/reports/dst.json");
    let _ = fs::remove_dir_all(&base);
    assert_eq!(redirected?, 0o600);
    assert_eq!(copied?, 0o600);
    Ok(())
}

#[cfg(unix)]
#[test]
fn ci_packet_refuses_target_ripr_review_and_target_ci_links() -> Result<(), String> {
    for link in ["target/ripr/review", "target/ci"] {
        let (base, root, _sentinel) = link_scratch("guard")?;
        let external = base.join("external");
        fs::create_dir_all(&external).map_err(|e| e.to_string())?;
        fs::create_dir_all(root.join("target/ripr")).map_err(|e| e.to_string())?;
        let link_path = root.join(link);
        let _ = fs::remove_dir_all(&link_path);
        std::os::unix::fs::symlink(&external, &link_path).map_err(|e| e.to_string())?;
        let result = ci_packet(&["--root".to_string(), root.display().to_string()]);
        let leaked = fs::read_dir(&external).map_err(|e| e.to_string())?.count();
        let _ = fs::remove_dir_all(&base);
        assert!(
            result.is_err_and(|err| err.contains("refusing to write ripr output")),
            "{link}"
        );
        assert_eq!(leaked, 0, "{link}");
    }
    Ok(())
}

/// `diff.ignoreSubmodules=all` in the repository config must not empty
/// the captured pull-request diff for a gitlink-only change.
#[test]
fn captured_pr_diff_keeps_a_gitlink_bump_under_ignore_submodules_all() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-ci-packet-gitlink-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0)
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    let run_git = |args: &[&str]| -> Result<String, String> {
        crate::git::run_git(&root, args).map_err(|err| err.to_string())
    };
    run_git(&["init", "--initial-branch=main"])?;
    run_git(&["config", "user.email", "ripr@example.invalid"])?;
    run_git(&["config", "user.name", "ripr test"])?;
    run_git(&["config", "commit.gpgSign", "false"])?;
    // Older Git treats a gitlink-only commit as empty under ignoreSubmodules=all.
    run_git(&["config", "diff.ignoreSubmodules", "none"])?;
    let first = "1111111111111111111111111111111111111111";
    let second = "2222222222222222222222222222222222222222";
    run_git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        &format!("160000,{first},vendor/lib"),
    ])?;
    run_git(&["commit", "-m", "base"])?;
    let base = run_git(&["rev-parse", "HEAD"])?;
    run_git(&["update-ref", "refs/remotes/origin/main", &base])?;
    run_git(&[
        "update-index",
        "--cacheinfo",
        &format!("160000,{second},vendor/lib"),
    ])?;
    run_git(&["commit", "-m", "bump"])?;
    run_git(&["config", "diff.ignoreSubmodules", "all"])?;
    let mut run = PacketRun {
        root: root.clone(),
        exe: PathBuf::from("ripr"),
        settings: CiSettings {
            base_ref: "main".to_string(),
            ..CiSettings::default()
        },
        only: Vec::new(),
        seen: Vec::new(),
        top_seam: None,
        failed: Vec::new(),
        gate_blocked: false,
        quiet: false,
        suppression_policy: None,
        recorded: None,
        suppression_settings_written: false,
        packet_materialized: false,
        suppression_policy_applied: false,
    };
    let result = run.capture_pull_request_diff();
    let diff = fs::read(root.join("target/ripr/reports/pr.diff")).map_err(|e| e.to_string());
    let _ = fs::remove_dir_all(&root);
    result?;
    let diff = String::from_utf8_lossy(&diff?).to_string();
    assert!(
        diff.contains("vendor/lib"),
        "gitlink bump was hidden: {diff:?}"
    );
    Ok(())
}

/// Build a two-commit repository, then a depth-1 clone of it: what a
/// default `actions/checkout` produces. Returns `(scratch, full, shallow)`.
fn full_and_shallow_clone(label: &str) -> Result<(PathBuf, PathBuf, PathBuf), String> {
    let scratch = std::env::temp_dir().join(format!(
        "ripr-ci-packet-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0)
    ));
    let full = scratch.join("full");
    fs::create_dir_all(&full).map_err(|e| e.to_string())?;
    let git = |root: &Path, args: &[&str]| -> Result<String, String> {
        crate::git::run_git(root, args).map_err(|err| err.to_string())
    };
    git(&full, &["init", "--initial-branch=main"])?;
    git(&full, &["config", "user.email", "ripr@example.invalid"])?;
    git(&full, &["config", "user.name", "ripr test"])?;
    git(&full, &["config", "commit.gpgSign", "false"])?;
    fs::write(full.join("a.txt"), "one\n").map_err(|e| e.to_string())?;
    git(&full, &["add", "a.txt"])?;
    git(&full, &["commit", "-m", "base"])?;
    fs::write(full.join("a.txt"), "two\n").map_err(|e| e.to_string())?;
    git(&full, &["commit", "-am", "change"])?;
    // A pull request checkout fetches the head branch only, so the base
    // branch (`main`) never exists as `origin/main` in the clone.
    git(&full, &["checkout", "--quiet", "-b", "feature"])?;
    let url = format!("file://{}", full.display());
    // Fixture setup: the trusted fixture runner allows the `file` transport
    // that ripr's own git calls refuse (#17489).
    crate::testing::fixture_git::fixture_git_ok(
        &scratch,
        &[
            "clone", "--quiet", "--depth", "1", "--branch", "feature", &url, "shallow",
        ],
    )?;
    let shallow = scratch.join("shallow");
    Ok((scratch, full, shallow))
}

fn capture_error(root: &Path, base_ref: &str) -> String {
    let mut run = recording_run(root);
    run.recorded = None;
    run.settings.base_ref = base_ref.to_string();
    run.capture_pull_request_diff().err().unwrap_or_default()
}

/// The default `actions/checkout` is a depth-1 clone with no base branch.
/// The failing step must name that cause and the `fetch-depth: 0` repair,
/// not Git's raw `Needed a single revision` (the `ripr check` wording).
#[test]
fn missing_base_in_a_shallow_checkout_names_fetch_depth() -> Result<(), String> {
    let (scratch, _full, shallow) = full_and_shallow_clone("shallow-base")?;
    let message = capture_error(&shallow, "main");
    let _ = fs::remove_dir_all(&scratch);
    assert!(
        message.contains("`origin/main` is not in this checkout"),
        "{message}"
    );
    assert!(message.contains("most likely a shallow clone"), "{message}");
    assert!(message.contains("`fetch-depth: 0`"), "{message}");
    // The refspec is quoted for the host shell (single quotes on Unix,
    // double quotes on the Windows console).
    let refspec = shell_arg(&base_fetch_refspec("main"));
    assert!(
        refspec.contains("+refs/heads/main:refs/remotes/origin/main"),
        "{refspec}"
    );
    assert!(
        message.contains(&format!("fetch --unshallow origin {refspec}")),
        "{message}"
    );
    assert!(
        !message.contains("git fetch origin main"),
        "a shallow clone is repaired by fetch-depth, not a one-branch fetch: {message}"
    );
    Ok(())
}

/// An empty `GITHUB_BASE_REF` makes the base `origin/`; advice must not
/// tell the reader to `git fetch origin ` with no branch.
#[test]
fn empty_base_ref_names_the_missing_event_not_a_blank_branch() -> Result<(), String> {
    let (scratch, full, shallow) = full_and_shallow_clone("empty-base")?;
    let messages = [capture_error(&full, ""), capture_error(&shallow, "")];
    let _ = fs::remove_dir_all(&scratch);
    for message in messages {
        assert!(message.contains("GITHUB_BASE_REF is empty"), "{message}");
        assert!(!message.contains("git fetch origin "), "{message}");
        assert!(!message.contains("refs/heads/:"), "{message}");
    }
    Ok(())
}

/// Discriminating negative: a complete repository with a mistyped base is
/// not a shallow clone, so it must get the fetch advice and never the
/// shallow diagnosis.
#[test]
fn missing_base_in_a_full_checkout_names_the_fetch_not_a_shallow_clone() -> Result<(), String> {
    let (scratch, full, _shallow) = full_and_shallow_clone("full-base")?;
    let message = capture_error(&full, "no-such-branch");
    let _ = fs::remove_dir_all(&scratch);
    assert!(
        message.contains("`origin/no-such-branch` is not in this checkout"),
        "{message}"
    );
    let refspec = shell_arg(&base_fetch_refspec("no-such-branch"));
    assert!(
        message.contains(&format!("git fetch origin {refspec}")),
        "{message}"
    );
    assert!(
        refspec.contains("+refs/heads/no-such-branch:refs/remotes/origin/no-such-branch"),
        "{refspec}"
    );
    assert!(!message.contains("shallow clone"), "{message}");
    Ok(())
}

/// The branch comes from the event payload; an apostrophe must not close
/// the quoted refspec and leave the rest as shell syntax.
#[test]
fn missing_base_with_an_awkward_branch_name_is_shell_escaped() -> Result<(), String> {
    let (scratch, full, _shallow) = full_and_shallow_clone("quote-base")?;
    let message = capture_error(&full, "feat/it's");
    let _ = fs::remove_dir_all(&scratch);
    let escaped = shell_arg(&base_fetch_refspec("feat/it's"));
    assert_ne!(
        escaped, "'+refs/heads/feat/it's:refs/remotes/origin/feat/it's'",
        "escaping must change a branch containing an apostrophe"
    );
    assert!(
        message.contains(&format!("git fetch origin {escaped}")),
        "{message}"
    );
    assert!(
        !message.contains("origin '+refs/heads/feat/it's:"),
        "unescaped apostrophe: {message}"
    );
    Ok(())
}

/// The PR-guidance step's commands for a pull request whose base/head
/// report is `report`, recorded over the full packet's inputs.
fn recorded_pr_guidance_with_report(report: &Value) -> Result<Vec<String>, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-ci-packet-preview-route-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|err| err.to_string())?
            .as_nanos()
    ));
    for input in EVERY_OPTIONAL_INPUT {
        let path = root.join(input);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        fs::write(&path, "{\"comments\":[]}").map_err(|err| err.to_string())?;
    }
    fs::write(root.join(COMMENTS_JSON), report.to_string()).map_err(|err| err.to_string())?;
    let (commands, failed) = recorded_commands(&root, full_packet_settings(), None);
    let _ = fs::remove_dir_all(&root);
    assert!(failed.is_empty(), "{failed:?}");
    let start = commands
        .iter()
        .position(|line| line.starts_with("ripr review-comments "))
        .ok_or("no review-comments command was recorded")?;
    let end = commands
        .iter()
        .position(|line| line.starts_with("ripr pr-comments plan "))
        .ok_or("no inline-comment plan was recorded")?;
    Ok(commands[start..end].to_vec())
}

fn base_head_report(changed_production_files: &[&str], warning: &str) -> Value {
    serde_json::json!({
        "analysis_scope": {"changed_production_files": changed_production_files},
        "comments": [],
        "warnings": [{"kind": "other", "message": warning}],
    })
}

const SEAM_ROUTE: &str = "ripr review-comments --root . --base origin/main --head HEAD --check-output target/ripr/pr/check.json --out target/ripr/review/comments.json";

/// #17926: a pull request that changed only preview-language files gets
/// its review comments from its own `check --base` result through the
/// gap-ledger route, written apart from the repository gap ledger.
#[test]
fn preview_only_pull_request_takes_the_gap_ledger_route() -> Result<(), String> {
    let report = base_head_report(
        &[],
        "preview_language_findings_not_projected: the base/head review-comments path is seam-scoped (Rust); ...",
    );
    assert!(preview_only_seam_report(&report));
    assert_eq!(
        recorded_pr_guidance_with_report(&report)?,
        [
            SEAM_ROUTE,
            "ripr reports gap-ledger --root . --check-output target/ripr/pr/check.json --out target/ripr/pr/gap-decision-ledger.json --out-md target/ripr/pr/gap-decision-ledger.md",
            "ripr review-comments --root . --base origin/main --head HEAD --gap-ledger target/ripr/pr/gap-decision-ledger.json --out target/ripr/review/comments.json",
        ]
    );
    Ok(())
}

/// A pull request that also changed Rust keeps the base/head report, and
/// a report without the producer's warning is never rerouted.
#[test]
fn rust_or_unwarned_pull_requests_keep_the_base_head_route() -> Result<(), String> {
    let warning = format!(
        "{}: the base/head review-comments path is seam-scoped (Rust); ...",
        crate::output::review_comments::digest::PREVIEW_NOT_PROJECTED
    );
    let mixed = base_head_report(&["src/lib.rs"], &warning);
    let unwarned = base_head_report(&[], "No seams matched the requested scope");
    let quoted = base_head_report(&[], &format!("see {warning}"));
    for report in [&mixed, &unwarned, &quoted] {
        assert!(!preview_only_seam_report(report), "{report}");
        assert_eq!(recorded_pr_guidance_with_report(report)?, [SEAM_ROUTE]);
    }
    // A report with no scope cannot show it had no Rust to judge.
    let mut unscoped = base_head_report(&[], &warning);
    unscoped["analysis_scope"] = Value::Null;
    assert!(!preview_only_seam_report(&unscoped));
    Ok(())
}

/// #21851: settings record `applied: true` once a producer receives the policy.
#[test]
fn suppression_settings_mark_applied_when_producers_run() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-ci-packet-settings-applied-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|err| err.to_string())?
            .as_nanos()
    ));
    for input in EVERY_OPTIONAL_INPUT {
        let path = root.join(input);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        fs::write(&path, "{\"comments\":[]}").map_err(|err| err.to_string())?;
    }
    fs::write(
        root.join("target/ripr/pilot/pilot-summary.json"),
        r#"{"top_actionable_seams":[{"seam_id":"seam-1"}]}"#,
    )
    .map_err(|err| err.to_string())?;
    let policy = AppliedSuppressionPolicy {
        argv_path: ".ripr/suppressions.toml".to_string(),
        source: SuppressionPolicySource::Cli,
    };
    let (_, failed) = recorded_commands(&root, full_packet_settings(), Some(policy));
    assert!(failed.is_empty(), "{failed:?}");
    let text = fs::read_to_string(root.join(SETTINGS_RELATIVE)).map_err(|err| err.to_string())?;
    let document: Value = serde_json::from_str(&text).map_err(|err| err.to_string())?;
    assert_eq!(
        document.pointer("/suppression_policy/applied"),
        Some(&Value::Bool(true)),
        "{document}"
    );
    assert_eq!(
        document.pointer("/suppression_policy/selected"),
        Some(&Value::Bool(true)),
        "{document}"
    );
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

/// #21851: the packet forwards one resolved policy to every producer that
/// accepts `--suppression-policy`.
#[test]
fn suppression_policy_forwards_to_check_review_comments_and_sarif() -> Result<(), String> {
    let policy = AppliedSuppressionPolicy {
        argv_path: ".ripr/suppressions.toml".to_string(),
        source: SuppressionPolicySource::Config,
    };
    let (packet, failed) = recorded_packet_with_policy(full_packet_settings(), Some(policy))?;
    assert!(failed.is_empty(), "{failed:?}");
    let check = format!(
        "{CHECK_FINDINGS_BYTES_ENV}=0 ripr check --root . --base origin/main --format json --suppression-policy .ripr/suppressions.toml > target/ripr/pr/check.json"
    );
    assert_eq!(
        packet
            .lines()
            .find(|line| line.contains("check --root"))
            .map(str::to_string),
        Some(check.clone())
    );
    for line in packet.lines() {
        if line.contains("review-comments ") {
            if line.contains("--gap-ledger") {
                assert!(
                    !line.contains("--suppression-policy"),
                    "gap-ledger route rejects the flag: {line}"
                );
            } else {
                assert!(
                    line.contains("--suppression-policy .ripr/suppressions.toml"),
                    "{line}"
                );
            }
        }
        if line.contains("--diff") && line.contains("--format sarif") {
            assert!(
                line.contains("--suppression-policy .ripr/suppressions.toml"),
                "{line}"
            );
        }
        if line.contains("--format repo-sarif") {
            assert!(
                !line.contains("--suppression-policy"),
                "repo SARIF refuses the flag: {line}"
            );
        }
    }
    Ok(())
}

#[test]
fn missing_explicit_suppression_policy_refuses_before_steps() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-ci-packet-bad-policy-{}-{}",
        std::process::id(),
        line!()
    ));
    std::fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    let err = ci_packet(&[
        "--root".to_string(),
        root.display().to_string(),
        "--suppression-policy".to_string(),
        "missing.toml".to_string(),
    ])
    .err()
    .ok_or("invalid explicit policy must fail closed")?;
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        err.contains("missing or invalid") || err.contains("not a regular file"),
        "{err}"
    );
    Ok(())
}

#[test]
fn unknown_step_with_suppression_policy_writes_no_settings() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-ci-packet-unknown-step-{}-{}",
        std::process::id(),
        line!()
    ));
    std::fs::create_dir_all(root.join("policy")).map_err(|err| err.to_string())?;
    std::fs::write(
        root.join("policy/ok.toml"),
        "schema_version = 1\n\n[[suppressions]]\nkind = \"exposure_gap\"\npath = \"src/lib.rs\"\nfunction = \"discount\"\nreason = \"Known.\"\nowner = \"shop\"\n",
    )
    .map_err(|err| err.to_string())?;
    let err = ci_packet(&[
        "--root".to_string(),
        root.display().to_string(),
        "--suppression-policy".to_string(),
        "policy/ok.toml".to_string(),
        "--step".to_string(),
        "no-such-step".to_string(),
    ])
    .err()
    .ok_or("unknown --step must fail")?;
    assert!(err.contains("unknown --step"), "{err}");
    assert!(
        !root.join(suppression_policy::SETTINGS_RELATIVE).exists(),
        "unknown --step alone must not write settings"
    );
    assert!(
        !root.join("target/ripr").exists(),
        "unknown --step alone must not create target/ripr"
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn no_suppression_policy_keeps_recorded_producers_unchanged() -> Result<(), String> {
    let (packet, failed) = recorded_full_packet()?;
    assert!(failed.is_empty(), "{failed:?}");
    assert!(
        !packet.contains("--suppression-policy"),
        "without a resolved policy the argv stays unchanged: {packet}"
    );
    Ok(())
}
