#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::super::tests::{args, unique_command_test_dir, unique_repo_relative_test_dir};
use super::*;
use crate::output::gate::{GATE_STATUS_BLOCKED, GATE_STATUS_CONFIG_ERROR};
use std::path::Path;

#[test]
fn gate_evaluate_exit_mapping_matches_the_typed_contract() {
    assert_eq!(
        gate_evaluate_exit_error(GATE_STATUS_CONFIG_ERROR, "config".to_string()).exit_code(),
        crate::cli::EXIT_COULD_NOT_COMPLETE
    );
    assert_eq!(
        gate_evaluate_exit_error(GATE_STATUS_BLOCKED, "blocked".to_string()).exit_code(),
        crate::cli::EXIT_DECISION_OR_REFUSAL
    );
    assert_eq!(
        gate_evaluate_exit_error(GATE_STATUS_CONFIG_ERROR, "config".to_string()),
        CommandError::Failure("config".to_string())
    );
    assert_eq!(
        gate_evaluate_exit_error(GATE_STATUS_BLOCKED, "blocked".to_string()),
        CommandError::Decision("blocked".to_string())
    );
    // Unknown failing statuses are could-not-complete, never a decision.
    assert_eq!(
        gate_evaluate_exit_error("future_unknown_status", "unknown".to_string()),
        CommandError::Failure("unknown".to_string())
    );
    assert_eq!(
        gate_evaluate_exit_error("future_unknown_status", "unknown".to_string()).exit_code(),
        crate::cli::EXIT_COULD_NOT_COMPLETE
    );
}

fn assert_gate_root_refusal(
    result: Result<(), CommandError>,
    root: &str,
    out: &Path,
) -> Result<(), CommandError> {
    let Err(error) = result else {
        return Err(CommandError::Failure(
            "expected a missing-root refusal, got Ok".to_string(),
        ));
    };
    if error.exit_code() != crate::cli::EXIT_COULD_NOT_COMPLETE {
        return Err(CommandError::Failure(format!(
            "expected exit 2, got {}: {error:?}",
            error.exit_code()
        )));
    }
    let CommandError::Failure(message) = &error else {
        return Err(CommandError::Failure(format!(
            "expected Failure, got {error:?}"
        )));
    };
    if !message.contains(root) {
        return Err(CommandError::Failure(format!(
            "refusal must name the root {root:?}: {message}"
        )));
    }
    if !message.contains("is not a directory") {
        return Err(CommandError::Failure(format!(
            "refusal must say the root is not a directory: {message}"
        )));
    }
    if message.contains("required PR guidance") || message.contains("not found") {
        return Err(CommandError::Failure(format!(
            "refusal must not look like a missing input file: {message}"
        )));
    }
    if out.exists() {
        return Err(CommandError::Failure(format!(
            "missing root must not write {}",
            out.display()
        )));
    }
    Ok(())
}

#[test]
fn gate_parses_full_option_surface() -> Result<(), String> {
    let root = unique_command_test_dir("gate-parse-root");
    std::fs::create_dir_all(&root).map_err(|err| format!("create parse root: {err}"))?;
    let root_arg = root.display().to_string();
    let options = parse_gate_options(&args(&[
        "--root",
        &root_arg,
        "--repo-exposure",
        "target/ripr/reports/repo-exposure.json",
        "--pr-guidance",
        "target/ripr/review/comments.json",
        "--gap-ledger",
        "target/ripr/reports/gap-decision-ledger.json",
        "--sarif-policy",
        "target/ripr/reports/sarif-policy.json",
        "--labels-json",
        "target/ci/labels.json",
        "--label",
        "ripr-waive",
        "--agent-verify",
        "target/ripr/workflow/agent-verify.json",
        "--agent-receipt",
        "target/ripr/reports/agent-receipt.json",
        "--recommendation-calibration",
        "target/ripr/reports/recommendation-calibration.json",
        "--mutation-calibration",
        "target/ripr/reports/mutation-calibration.json",
        "--baseline",
        "target/ripr/reports/gate-baseline.json",
        "--mode",
        "calibrated-gate",
        "--acknowledgement-label",
        "custom-waive",
        "--out",
        "target/ripr/reports/gate-decision.json",
    ]));

    assert_eq!(
        options,
        Ok(GateOptions {
            input: output::gate::GateEvaluateInput {
                root: root.clone(),
                repo_exposure: Some(PathBuf::from("target/ripr/reports/repo-exposure.json")),
                pr_guidance: Some(PathBuf::from("target/ripr/review/comments.json")),
                gap_ledger: Some(PathBuf::from(
                    "target/ripr/reports/gap-decision-ledger.json"
                )),
                sarif_policy: Some(PathBuf::from("target/ripr/reports/sarif-policy.json")),
                labels_json: Some(PathBuf::from("target/ci/labels.json")),
                labels: vec!["ripr-waive".to_string()],
                agent_verify: Some(PathBuf::from("target/ripr/workflow/agent-verify.json")),
                agent_receipt: Some(PathBuf::from("target/ripr/reports/agent-receipt.json")),
                recommendation_calibration: Some(PathBuf::from(
                    "target/ripr/reports/recommendation-calibration.json"
                )),
                mutation_calibration: Some(PathBuf::from(
                    "target/ripr/reports/mutation-calibration.json"
                )),
                baseline: Some(PathBuf::from("target/ripr/reports/gate-baseline.json")),
                mode: output::gate::GateMode::CalibratedGate,
                acknowledgement_labels: vec!["custom-waive".to_string()],
                exception_policy: None,
                acknowledgements: None,
            },
            out: PathBuf::from("target/ripr/reports/gate-decision.json"),
            out_md: PathBuf::from("target/ripr/reports/gate-decision.md"),
            mode_explicit: true,
        })
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove parse root: {err}"))?;
    Ok(())
}

#[test]
fn gate_rejects_bad_surface_and_unknown_args() {
    assert_eq!(gate(&args(&[])), Ok(()));
    assert_eq!(
        gate(&args(&["evaluate"])),
        Err(CommandError::Failure(
            "gate evaluate requires at least one of --pr-guidance <path> or --gap-ledger <path>; see `ripr gate --help` for all options"
                .to_string()
        ))
    );
    assert_eq!(
        gate(&args(&["inspect"])),
        Err(CommandError::Failure(
            "unknown gate subcommand \"inspect\". Accepted: evaluate, check.".to_string()
        ))
    );
    assert_eq!(
        gate(&args(&["foo"])),
        Err(CommandError::Failure(
            "unknown gate subcommand \"foo\". Accepted: evaluate, check.".to_string()
        ))
    );
    assert_eq!(
        parse_gate_options(&args(&["--mode", "strict"])),
        Err("unknown gate mode \"strict\". Accepted: visible-only, acknowledgeable, baseline-check, calibrated-gate.".to_string())
    );
    assert_eq!(
        parse_gate_options(&args(&["--out", ""])),
        Err("gate evaluate --out requires a non-empty value".to_string())
    );
    assert_eq!(
        parse_gate_options(&args(&["--bad"])),
        Err(
            "unknown gate evaluate argument \"--bad\". Run `ripr gate evaluate --help`."
                .to_string()
        )
    );
    // The implicit form (`ripr gate --bad`) keeps the spelling the caller typed.
    assert_eq!(
        parse_gate_options_for(&args(&["--bad"]), "gate"),
        Err("unknown gate argument \"--bad\". Run `ripr gate --help`.".to_string())
    );
    assert_eq!(
        parse_gate_options(&args(&[])),
        Ok(GateOptions {
            input: output::gate::GateEvaluateInput {
                root: PathBuf::from("."),
                repo_exposure: None,
                pr_guidance: None,
                gap_ledger: None,
                sarif_policy: None,
                labels_json: None,
                labels: Vec::new(),
                agent_verify: None,
                agent_receipt: None,
                recommendation_calibration: None,
                mutation_calibration: None,
                baseline: None,
                mode: output::gate::GateMode::VisibleOnly,
                acknowledgement_labels: Vec::new(),
                exception_policy: None,
                acknowledgements: None,
            },
            out: PathBuf::from(output::gate::DEFAULT_GATE_OUT),
            out_md: PathBuf::from("target/ripr/reports/gate-decision.md"),
            mode_explicit: false,
        })
    );
}

#[test]
fn unknown_gate_subcommand_suggests_evaluate_for_evalute() {
    assert_eq!(
        gate(&args(&["evalute"])),
        Err(CommandError::Failure(
            "unknown gate subcommand \"evalute\". Did you mean `evaluate`? Accepted: evaluate, check."
                .to_string()
        ))
    );
}

#[test]
fn gate_leading_flags_dispatch_to_evaluate() -> Result<(), CommandError> {
    // `ripr gate --pr-guidance <path> --mode visible-only` must imply
    // evaluate (#7740), not treat `--pr-guidance` as a subcommand. The
    // missing-guidance config_error path is enough to bind dispatch without
    // depending on a successful producer.
    let dir = unique_command_test_dir("gate-leading-flags");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create gate dir: {err}"))?;
    let missing = dir.join("missing-guidance.json");
    let out = dir.join("gate-decision.json");
    let root = dir.display().to_string();
    let missing_arg = missing.display().to_string();
    let out_arg = out.display().to_string();
    let flag_argv = args(&[
        "--pr-guidance",
        &missing_arg,
        "--mode",
        "visible-only",
        "--root",
        &root,
        "--out",
        &out_arg,
    ]);
    let mut evaluate_argv = vec!["evaluate".to_string()];
    evaluate_argv.extend(flag_argv.iter().cloned());
    let flag_result = gate(&flag_argv);
    let evaluate_result = gate(&evaluate_argv);
    assert_ne!(
        flag_result,
        Err(CommandError::Failure(
            "unknown gate subcommand \"--pr-guidance\". Accepted: evaluate, check.".to_string()
        )),
        "leading --pr-guidance must not be a subcommand"
    );
    assert_eq!(
        flag_result, evaluate_result,
        "leading flags must dispatch like an explicit evaluate subcommand"
    );
    let Err(error) = flag_result else {
        return Err(CommandError::Failure(
            "expected a config_error failure, got Ok".to_string(),
        ));
    };
    assert!(
        matches!(&error, CommandError::Failure(message) if message.contains(GATE_STATUS_CONFIG_ERROR)),
        "config_error must carry the Failure variant: {error:?}"
    );
    assert_eq!(error.exit_code(), crate::cli::EXIT_COULD_NOT_COMPLETE);
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove gate dir: {err}"))?;
    Ok(())
}

#[test]
fn gate_evaluate_missing_input_acknowledges_received_baseline() {
    // `--baseline` is parsed, then rejected as a non-candidate source.
    // The error must name that flag instead of listing only the three
    // candidate inputs as if nothing was passed (#7654). Missing-input
    // returns before writing reports, so these cases must not delete
    // shared default paths.
    for argv in [
        args(&[
            "evaluate",
            "--baseline",
            "target/ripr/reports/gate-baseline.json",
        ]),
        args(&[
            "evaluate",
            "--baseline",
            "target/ripr/reports/gate-baseline.json",
            "--mode",
            "baseline-check",
        ]),
    ] {
        let result = gate(&argv);
        assert_eq!(
            result,
            Err(CommandError::Failure(
                "gate evaluate received --baseline but it is not a candidate source; gate evaluate requires at least one of --pr-guidance <path> or --gap-ledger <path>; see `ripr gate --help` for all options"
                    .to_string()
            )),
            "argv={argv:?}"
        );
    }
}

#[test]
fn gate_evaluate_missing_input_without_baseline_does_not_claim_baseline_was_received() {
    // Discriminator: a message that always mentions a received
    // `--baseline` would fail this `--mode baseline-check` case (#7654).
    let result = gate(&args(&["evaluate", "--mode", "baseline-check"]));
    assert_eq!(
        result,
        Err(CommandError::Failure(
            "gate evaluate requires at least one of --pr-guidance <path> or --gap-ledger <path>; see `ripr gate --help` for all options"
                .to_string()
        ))
    );
    if let Err(CommandError::Failure(message)) = &result {
        assert!(
            !message.contains("received --baseline"),
            "absent --baseline must not be acknowledged as received: {message}"
        );
    }
}

#[test]
fn gate_evaluate_refuses_repo_exposure_only_up_front() -> Result<(), CommandError> {
    // `--repo-exposure` is advisory context, never a candidate source: the
    // producer only feeds candidates from `--pr-guidance`/`--gap-ledger`,
    // so a repo-exposure-only run always ended as a config_error after
    // writing reports. The argv layer must refuse it up front, name the
    // received flags (including `--baseline` in the combined case), name
    // the inputs that actually feed candidates, and write no reports
    // (#7741).
    let dir = unique_command_test_dir("gate-repo-exposure-only");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create gate dir: {err}"))?;
    let exposure = dir.join("repo-exposure.json");
    std::fs::write(&exposure, b"{\"seams\":[]}")
        .map_err(|err| format!("write repo exposure: {err}"))?;
    let out = dir.join("gate-decision.json");
    let out_md = dir.join("gate-decision.md");
    for argv in [
        args(&[
            "evaluate",
            "--root",
            &dir.display().to_string(),
            "--repo-exposure",
            &exposure.display().to_string(),
            "--out",
            &out.display().to_string(),
            "--out-md",
            &out_md.display().to_string(),
        ]),
        args(&[
            "evaluate",
            "--root",
            &dir.display().to_string(),
            "--repo-exposure",
            &exposure.display().to_string(),
            "--baseline",
            "target/ripr/reports/gate-baseline.json",
            "--out",
            &out.display().to_string(),
            "--out-md",
            &out_md.display().to_string(),
        ]),
    ] {
        // Flag-specific received-clause oracle: the combined case must
        // keep naming `--baseline`, so a wording regression that reuses
        // the repo-exposure-only clause there fails this assertion.
        let expected_receipt = if argv.iter().any(|arg| arg == "--baseline") {
            "received --baseline and --repo-exposure but neither is a candidate source"
        } else {
            "received --repo-exposure but it is not a candidate source"
        };
        let result = gate(&argv);
        let Err(CommandError::Failure(message)) = result else {
            return Err(CommandError::Failure(format!(
                "expected a repo-exposure-only refusal, got {result:?} for argv={argv:?}"
            )));
        };
        assert!(
            message.contains("--repo-exposure") && message.contains("candidate source"),
            "refusal must name --repo-exposure as a non-candidate source: {message}"
        );
        assert!(
            message.contains(expected_receipt),
            "refusal must state the received flags precisely: {message}"
        );
        assert!(
            message.contains("--pr-guidance") && message.contains("--gap-ledger"),
            "refusal must name the inputs that feed candidates: {message}"
        );
        assert!(
            !message.contains(GATE_STATUS_CONFIG_ERROR),
            "up-front refusal must not look like a producer config_error: {message}"
        );
        assert_eq!(
            CommandError::Failure(message.clone()).exit_code(),
            crate::cli::EXIT_COULD_NOT_COMPLETE
        );
        for report in [&out, &out_md] {
            assert!(
                !report.exists(),
                "up-front refusal must not write {}",
                report.display()
            );
        }
    }
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove gate dir: {err}"))?;
    Ok(())
}

#[test]
fn gate_evaluate_pr_guidance_with_repo_exposure_still_evaluates() -> Result<(), CommandError> {
    // Positive control for the #7741 guard: `--repo-exposure` alongside a
    // candidate-feeding input must flow to evaluation, not the up-front
    // refusal. Advisory visible-only decision, reports written.
    let fixture = crate::testing::fixture_workspace::hermetic_gate_fixture_root()?;
    let dir = unique_command_test_dir("gate-guidance-plus-exposure");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create gate dir: {err}"))?;
    let exposure = dir.join("repo-exposure.json");
    std::fs::write(&exposure, b"{\"seams\":[]}")
        .map_err(|err| format!("write repo exposure: {err}"))?;
    let out = dir.join("gate-decision.json");
    let out_md = dir.join("gate-decision.md");
    gate(&args(&[
        "evaluate",
        "--root",
        &fixture.path().display().to_string(),
        "--pr-guidance",
        "fixtures/boundary_gap/expected/pr-guidance/exact-line/comments.json",
        "--repo-exposure",
        &exposure.display().to_string(),
        "--out",
        &out.display().to_string(),
        "--out-md",
        &out_md.display().to_string(),
    ]))?;

    let json_text =
        std::fs::read_to_string(&out).map_err(|err| format!("read gate json: {err}"))?;
    assert!(json_text.contains("\"status\": \"advisory\""));
    assert!(out_md.exists(), "evaluation must write the markdown report");
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove gate dir: {err}"))?;
    Ok(())
}

#[test]
fn default_visible_only_warning_says_findings_never_block_but_exception_policy_still_can() {
    assert!(
        DEFAULT_VISIBLE_ONLY_WARNING.contains("never blocks on findings"),
        "visible-only warning must qualify that findings do not block: {DEFAULT_VISIBLE_ONLY_WARNING}"
    );
    assert!(
        DEFAULT_VISIBLE_ONLY_WARNING.contains("exception-policy violations still can"),
        "visible-only warning must disclose that exception-policy can still block: {DEFAULT_VISIBLE_ONLY_WARNING}"
    );
    assert!(
        !DEFAULT_VISIBLE_ONLY_WARNING.contains("and never blocks."),
        "unqualified 'never blocks' contradicts exception-policy blocking in visible-only: {DEFAULT_VISIBLE_ONLY_WARNING}"
    );
}

#[test]
fn default_visible_only_warning_requires_omitted_mode_and_non_interactive_use() {
    assert_eq!(
        default_visible_only_warning(false, true),
        Some(DEFAULT_VISIBLE_ONLY_WARNING)
    );
    assert_eq!(default_visible_only_warning(false, false), None);
    assert_eq!(default_visible_only_warning(true, true), None);
    assert_eq!(
        default_visible_only_warning_for_completed_report(false, true, GATE_STATUS_CONFIG_ERROR),
        None
    );
    assert_eq!(
        default_visible_only_warning_for_completed_report(false, true, "advisory"),
        Some(DEFAULT_VISIBLE_ONLY_WARNING)
    );
    assert_eq!(
        default_visible_only_warning_for_completed_report(false, true, GATE_STATUS_BLOCKED),
        Some(DEFAULT_VISIBLE_ONLY_WARNING)
    );
    assert_eq!(
        parse_gate_options(&args(&["--label", "--mode"])).map(|options| options.mode_explicit),
        Ok(false)
    );
    assert_eq!(
        parse_gate_options(&args(&["--pr-guidance", "--mode"]))
            .map(|options| options.mode_explicit),
        Ok(false)
    );
}

#[test]
fn gate_command_writes_visible_only_reports() -> Result<(), CommandError> {
    let fixture = crate::testing::fixture_workspace::hermetic_gate_fixture_root()?;
    let dir = unique_command_test_dir("gate-visible");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create gate dir: {err}"))?;
    let out = dir.join("gate-decision.json");
    let out_md = dir.join("gate-decision.md");
    gate(&args(&[
        "evaluate",
        "--root",
        &fixture.path().display().to_string(),
        "--pr-guidance",
        "fixtures/boundary_gap/expected/pr-guidance/exact-line/comments.json",
        "--out",
        &out.display().to_string(),
        "--out-md",
        &out_md.display().to_string(),
    ]))?;

    let json_text =
        std::fs::read_to_string(&out).map_err(|err| format!("read gate json: {err}"))?;
    let md_text = std::fs::read_to_string(&out_md).map_err(|err| format!("read gate md: {err}"))?;
    assert!(json_text.contains("\"status\": \"advisory\""));
    assert!(json_text.contains("\"mode\": \"visible-only\""));
    assert!(md_text.contains("# RIPR Gate Decision"));
    assert!(md_text.contains("Decision: advisory"));
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove gate dir: {err}"))?;
    Ok(())
}

#[test]
fn gate_command_writes_blocked_report_before_error() -> Result<(), CommandError> {
    let fixture = crate::testing::fixture_workspace::hermetic_gate_fixture_root()?;
    let dir = unique_command_test_dir("gate-blocked");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create gate dir: {err}"))?;
    let out = dir.join("gate-decision.json");
    let result = gate(&args(&[
        "evaluate",
        "--root",
        &fixture.path().display().to_string(),
        "--pr-guidance",
        "fixtures/boundary_gap/expected/pr-guidance/exact-line/comments.json",
        "--mode",
        "acknowledgeable",
        "--out",
        &out.display().to_string(),
    ]));

    // A blocked gate decision is a successful evaluation reaching its
    // blocking decision: it maps to the decision exit code 3, not the
    // could-not-complete code 2.
    let Err(decision) = result else {
        return Err(CommandError::Failure(
            "expected a blocked gate decision error, got Ok".to_string(),
        ));
    };
    assert!(
        matches!(&decision, CommandError::Decision(message) if message.contains("blocked")),
        "blocked decision must carry the Decision variant: {decision:?}"
    );
    assert_eq!(decision.exit_code(), 3);
    let json_text =
        std::fs::read_to_string(&out).map_err(|err| format!("read gate json: {err}"))?;
    assert!(json_text.contains(&format!("\"status\": \"{GATE_STATUS_BLOCKED}\"")));
    assert!(json_text.contains("\"decision\": \"blocking\""));
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove gate dir: {err}"))?;
    Ok(())
}

#[test]
fn gate_command_maps_producer_config_error_to_failure() -> Result<(), CommandError> {
    let dir = unique_command_test_dir("gate-config-error");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create gate dir: {err}"))?;
    let out = dir.join("gate-decision.json");
    let missing = dir.join("missing-guidance.json");
    let result = gate(&args(&[
        "evaluate",
        "--root",
        &dir.display().to_string(),
        "--pr-guidance",
        &missing.display().to_string(),
        "--out",
        &out.display().to_string(),
    ]));

    let Err(error) = result else {
        return Err(CommandError::Failure(
            "expected a config_error failure, got Ok".to_string(),
        ));
    };
    assert!(
        matches!(&error, CommandError::Failure(message) if message.contains(GATE_STATUS_CONFIG_ERROR)),
        "config_error must carry the Failure variant: {error:?}"
    );
    assert_eq!(error.exit_code(), crate::cli::EXIT_COULD_NOT_COMPLETE);
    let json_text =
        std::fs::read_to_string(&out).map_err(|err| format!("read gate json: {err}"))?;
    assert!(json_text.contains(&format!("\"status\": \"{GATE_STATUS_CONFIG_ERROR}\"")));
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove gate dir: {err}"))?;
    Ok(())
}

const CLEAN_PR_GUIDANCE_JSON: &str = r#"{
  "schema_version": "0.1",
  "tool": "ripr",
  "status": "advisory",
  "summary": {"unchanged_tests": true},
  "comments": [],
  "summary_only": [],
  "suppressed": []
}"#;

#[test]
fn gate_evaluate_refuses_missing_root() -> Result<(), CommandError> {
    let missing = unique_command_test_dir("gate-missing-root");
    if missing.exists() {
        return Err(CommandError::Failure(format!(
            "precondition: {} must not exist",
            missing.display()
        )));
    }
    let scratch = unique_command_test_dir("gate-missing-root-scratch");
    std::fs::create_dir_all(&scratch)
        .map_err(|err| format!("create missing-root scratch: {err}"))?;
    let guidance = scratch.join("guidance.json");
    std::fs::write(&guidance, CLEAN_PR_GUIDANCE_JSON)
        .map_err(|err| format!("write absolute guidance: {err}"))?;
    let out = scratch.join("gate-decision.json");
    let root = missing.display().to_string();
    let result = gate(&args(&[
        "evaluate",
        "--root",
        &root,
        "--pr-guidance",
        &guidance.display().to_string(),
        "--out",
        &out.display().to_string(),
    ]));
    assert_gate_root_refusal(result, &root, &out)?;
    std::fs::remove_dir_all(&scratch)
        .map_err(|err| format!("remove missing-root scratch: {err}"))?;
    Ok(())
}

#[test]
fn gate_evaluate_refuses_file_root() -> Result<(), CommandError> {
    let dir = unique_command_test_dir("gate-file-root");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create file-root dir: {err}"))?;
    let file = dir.join("not-a-directory");
    std::fs::write(&file, b"not a directory").map_err(|err| format!("write file root: {err}"))?;
    let guidance = dir.join("guidance.json");
    std::fs::write(&guidance, CLEAN_PR_GUIDANCE_JSON)
        .map_err(|err| format!("write absolute guidance: {err}"))?;
    let out = dir.join("gate-decision.json");
    let root = file.display().to_string();
    let result = gate(&args(&[
        "evaluate",
        "--root",
        &root,
        "--pr-guidance",
        &guidance.display().to_string(),
        "--out",
        &out.display().to_string(),
    ]));
    assert_gate_root_refusal(result, &root, &out)?;
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove file-root dir: {err}"))?;
    Ok(())
}

#[test]
fn gate_evaluate_refuses_relative_missing_root() -> Result<(), CommandError> {
    let relative = unique_repo_relative_test_dir("gate-rel-missing");
    if relative.exists() {
        return Err(CommandError::Failure(format!(
            "precondition: {} must not exist",
            relative.display()
        )));
    }
    if relative.is_absolute() {
        return Err(CommandError::Failure(format!(
            "precondition: {} must stay relative",
            relative.display()
        )));
    }
    let out = unique_command_test_dir("gate-rel-missing-out").join("gate-decision.json");
    let root = relative.display().to_string();
    let result = gate(&args(&[
        "evaluate",
        "--root",
        &root,
        "--pr-guidance",
        "guidance.json",
        "--out",
        &out.display().to_string(),
    ]));
    assert_gate_root_refusal(result, &root, &out)
}

#[cfg(unix)]
#[test]
fn gate_evaluate_refuses_a_target_ripr_review_link() -> Result<(), String> {
    let base = unique_command_test_dir("gate-review-link");
    let root = base.join("root");
    let external = base.join("external");
    std::fs::create_dir_all(root.join("target/ripr")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&external).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(&external, root.join("target/ripr/review"))
        .map_err(|e| e.to_string())?;
    let result = gate(&args(&["evaluate", "--root", &root.display().to_string()]));
    let leaked = std::fs::read_dir(&external)
        .map_err(|e| e.to_string())?
        .count();
    let _ = std::fs::remove_dir_all(&base);
    let message = result.err().map(|e| e.to_string()).unwrap_or_default();
    assert!(
        message.contains("refusing to write ripr output"),
        "{message}"
    );
    assert_eq!(leaked, 0);
    Ok(())
}

// ── gate check (RIPR-SPEC-0435) ──────────────────────────────────────────

#[test]
fn gate_check_plan_defaults_to_acknowledgeable_over_fresh_guidance() -> Result<(), String> {
    let plan = parse_gate_check_plan(&args(&[
        "--base",
        "origin/main",
        "--label",
        "ripr-waive",
        "--labels-json",
        "target/ci/labels.json",
    ]))?;
    assert_eq!(
        plan.review_comments_args,
        args(&[
            "--base",
            "origin/main",
            "--head",
            "HEAD",
            "--out",
            DEFAULT_GATE_CHECK_GUIDANCE,
        ])
    );
    assert_eq!(
        plan.guidance_out,
        PathBuf::from(DEFAULT_GATE_CHECK_GUIDANCE)
    );
    assert_eq!(
        plan.gate.input.pr_guidance,
        Some(PathBuf::from(DEFAULT_GATE_CHECK_GUIDANCE))
    );
    assert_eq!(
        plan.gate.input.mode,
        output::gate::GateMode::Acknowledgeable
    );
    assert!(plan.gate.mode_explicit, "gate check always names its mode");
    assert_eq!(plan.gate.input.labels, vec!["ripr-waive".to_string()]);
    assert_eq!(
        plan.gate.input.labels_json,
        Some(PathBuf::from("target/ci/labels.json"))
    );
    assert_eq!(plan.gate.input.gap_ledger, None);
    assert_eq!(plan.gate.out, PathBuf::from(output::gate::DEFAULT_GATE_OUT));
    Ok(())
}

#[test]
fn gate_check_forwards_suppression_policy_to_the_producer_only() -> Result<(), String> {
    // #13895: suppressions are applied by review-comments, so the gate
    // sees a suppressed seam as non-blocking without its own flag.
    let plan = parse_gate_check_plan(&args(&[
        "--base",
        "origin/main",
        "--suppression-policy",
        ".ripr/suppressions.toml",
    ]))?;
    assert_eq!(
        plan.review_comments_args,
        args(&[
            "--suppression-policy",
            ".ripr/suppressions.toml",
            "--base",
            "origin/main",
            "--head",
            "HEAD",
            "--out",
            DEFAULT_GATE_CHECK_GUIDANCE,
        ])
    );
    let missing = parse_gate_check_plan(&args(&["--base", "x", "--suppression-policy"]));
    assert!(
        missing.is_err(),
        "a bare --suppression-policy is a usage error"
    );
    Ok(())
}

#[test]
fn gate_check_plan_routes_producer_and_gate_flags_to_their_owner() -> Result<(), String> {
    let root = unique_command_test_dir("gate-check-plan-root");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let root_arg = root.display().to_string();
    let plan = parse_gate_check_plan(&args(&[
        "--root",
        &root_arg,
        "--base",
        "abc123",
        "--head",
        "def456",
        "--timeout-ms",
        "5000",
        "--guidance-out",
        "target/gc/comments.json",
        "--mode",
        "baseline-check",
        "--baseline",
        ".ripr/gate-baseline.json",
        "--acknowledgement-label",
        "ripr-accept",
        "--out",
        "target/gc/gate.json",
    ]))?;
    assert_eq!(
        plan.review_comments_args,
        args(&[
            "--root",
            &root_arg,
            "--timeout-ms",
            "5000",
            "--base",
            "abc123",
            "--head",
            "def456",
            "--out",
            "target/gc/comments.json",
        ])
    );
    assert_eq!(plan.gate.input.root, root);
    assert_eq!(plan.gate.input.mode, output::gate::GateMode::BaselineCheck);
    assert_eq!(
        plan.gate.input.baseline,
        Some(PathBuf::from(".ripr/gate-baseline.json"))
    );
    assert_eq!(
        plan.gate.input.acknowledgement_labels,
        vec!["ripr-accept".to_string()]
    );
    // With a named root the gate gets the absolute guidance path, because
    // review-comments writes relative to the invoking directory.
    let expected =
        std::path::absolute("target/gc/comments.json").map_err(|err| format!("absolute: {err}"))?;
    assert_eq!(plan.gate.input.pr_guidance, Some(expected));
    assert_eq!(plan.gate.out_md, PathBuf::from("target/gc/gate.md"));
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn gate_check_refuses_bad_surface_before_analysis() {
    let missing_base = parse_gate_check_plan(&args(&["--head", "HEAD"]));
    assert!(
        matches!(&missing_base, Err(message) if message.contains("gate check requires --base <rev>")),
        "{missing_base:?}"
    );
    // Candidate inputs belong to gate check itself; a caller cannot point
    // it at a different (possibly stale) guidance document.
    for flag in [
        "--pr-guidance",
        "--gap-ledger",
        "--repo-exposure",
        "--format",
    ] {
        let result = parse_gate_check_plan(&args(&["--base", "main", flag, "x"]));
        assert!(
            matches!(&result, Err(message) if message.contains(flag)),
            "{flag} must be refused: {result:?}"
        );
    }
    let bad_mode = parse_gate_check_plan(&args(&["--base", "main", "--mode", "strict"]));
    assert!(bad_mode.is_err(), "unknown mode must refuse: {bad_mode:?}");
    let empty_base = parse_gate_check_plan(&args(&["--base", " "]));
    assert!(
        empty_base.is_err(),
        "blank base must refuse: {empty_base:?}"
    );
    for budget in ["0", "abc"] {
        let result = parse_gate_check_plan(&args(&["--base", "main", "--timeout-ms", budget]));
        assert!(
            matches!(&result, Err(message) if message.contains("--timeout-ms")),
            "--timeout-ms {budget} must be a usage error before analysis: {result:?}"
        );
    }
    let unknown = gate(&args(&["chekc"]));
    assert!(
        matches!(&unknown, Err(CommandError::Failure(message)) if message.contains("check")),
        "unknown subcommand must suggest check: {unknown:?}"
    );
}

#[test]
fn gate_check_producer_failure_removes_stale_guidance_and_fails_closed() -> Result<(), CommandError>
{
    // A base that resolves nowhere: review-comments cannot load a diff,
    // whether or not the temp directory sits inside a git checkout. A clean guidance document from an earlier run sits at
    // the guidance path. Control: evaluating that stale document alone
    // passes, so a gate check that reused it would wrongly pass.
    let dir = unique_command_test_dir("gate-check-stale");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create dir: {err}"))?;
    let guidance = dir.join("comments.json");
    let out = dir.join("gate-decision.json");
    std::fs::write(&guidance, CLEAN_PR_GUIDANCE_JSON)
        .map_err(|err| format!("write stale guidance: {err}"))?;
    let dir_arg = dir.display().to_string();
    let guidance_arg = guidance.display().to_string();
    let out_arg = out.display().to_string();
    gate(&args(&[
        "evaluate",
        "--root",
        &dir_arg,
        "--pr-guidance",
        &guidance_arg,
        "--mode",
        "acknowledgeable",
        "--out",
        &out_arg,
    ]))?;

    let result = gate(&args(&[
        "check",
        "--root",
        &dir_arg,
        "--base",
        "ripr-gate-check-no-such-base",
        "--guidance-out",
        &guidance_arg,
        "--out",
        &out_arg,
    ]));
    let Err(error) = result else {
        return Err(CommandError::Failure(
            "gate check must fail closed when review-comments cannot run".to_string(),
        ));
    };
    assert_eq!(error.exit_code(), crate::cli::EXIT_COULD_NOT_COMPLETE);
    assert!(
        matches!(&error, CommandError::Failure(message) if message.contains(GATE_STATUS_CONFIG_ERROR)),
        "{error:?}"
    );
    assert!(
        !guidance.exists(),
        "the stale guidance document must not survive a failed producer run"
    );
    let json_text =
        std::fs::read_to_string(&out).map_err(|err| format!("read gate json: {err}"))?;
    assert!(json_text.contains(&format!("\"status\": \"{GATE_STATUS_CONFIG_ERROR}\"")));
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove dir: {err}"))?;
    Ok(())
}

#[test]
fn gate_check_refuses_overlapping_guidance_and_report_paths() {
    let markdown = parse_gate_check_plan(&args(&[
        "--base",
        "main",
        "--guidance-out",
        "target/gc/guidance.md",
    ]));
    assert!(
        matches!(&markdown, Err(message) if message.contains("names a Markdown path")),
        "a .md guidance path collides with its Markdown companion: {markdown:?}"
    );
    for (guidance, out) in [
        ("target/gc/x.json", "target/gc/x.json"),
        ("target/gc/x.json", "./target/gc/x.json"),
        ("target/gc/x.json", "target/gc/other/../x.json"),
    ] {
        let result = parse_gate_check_plan(&args(&[
            "--base",
            "main",
            "--guidance-out",
            guidance,
            "--out",
            out,
        ]));
        assert!(
            matches!(&result, Err(message) if message.contains("name the same file")),
            "--guidance-out {guidance} with --out {out} must refuse: {result:?}"
        );
    }
    let md_collision = parse_gate_check_plan(&args(&[
        "--base",
        "main",
        "--guidance-out",
        "target/gc/x.json",
        "--out",
        "target/gc/gate.json",
        "--out-md",
        "target/gc/x.md",
    ]));
    assert!(
        matches!(&md_collision, Err(message) if message.contains("name the same file")),
        "{md_collision:?}"
    );
    let distinct = parse_gate_check_plan(&args(&[
        "--base",
        "main",
        "--guidance-out",
        "target/gc/comments.json",
        "--out",
        "target/gc/gate.json",
    ]));
    assert!(distinct.is_ok(), "{distinct:?}");
}

#[cfg(unix)]
#[test]
fn gate_check_refuses_a_guidance_directory_that_escapes_through_a_symlink() -> Result<(), String> {
    // Relative guidance paths resolve against the current directory. A
    // repository-relative link to a directory outside must be refused
    // before anything is deleted.
    let outside = unique_command_test_dir("gate-check-outside");
    std::fs::create_dir_all(&outside).map_err(|err| format!("create outside: {err}"))?;
    let victim = outside.join("comments.json");
    std::fs::write(&victim, "{}").map_err(|err| format!("write victim: {err}"))?;
    // Under `target/` but not `target/ripr/`, so the shared report guard
    // that other tests run concurrently never enumerates this link.
    let link = PathBuf::from("target").join(
        unique_command_test_dir("gate-check-escape-link")
            .file_name()
            .map(std::ffi::OsStr::to_os_string)
            .unwrap_or_default(),
    );
    if let Some(parent) = link.parent() {
        std::fs::create_dir_all(parent).map_err(|err| format!("create parent: {err}"))?;
    }
    std::os::unix::fs::symlink(&outside, &link).map_err(|err| format!("symlink: {err}"))?;
    let guidance = link.join("comments.json");
    let result = ensure_guidance_parent_contained(&guidance);
    let inside = ensure_guidance_parent_contained(Path::new("target/gate-check-new-dir/x.json"));
    std::fs::remove_file(&link).map_err(|err| format!("remove link: {err}"))?;
    assert!(
        matches!(&result, Err(message) if message.contains("resolves outside")),
        "{result:?}"
    );
    assert!(victim.exists(), "the outside file must not be touched");
    assert_eq!(inside, Ok(()));
    std::fs::remove_dir_all(&outside).map_err(|err| format!("remove outside: {err}"))?;
    Ok(())
}

#[test]
fn gate_check_producer_that_writes_then_fails_still_fails_closed() -> Result<(), CommandError> {
    // review-comments can write a complete-looking document and only then
    // fail (deadline, Markdown or receipt write). That document passes on
    // its own; gate check must not evaluate it.
    let dir = unique_command_test_dir("gate-check-late-failure");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create dir: {err}"))?;
    let guidance = dir.join("comments.json");
    let guidance_md = dir.join("comments.md");
    let out = dir.join("gate-decision.json");
    let dir_arg = dir.display().to_string();
    let guidance_arg = guidance.display().to_string();
    let out_arg = out.display().to_string();
    let argv = args(&[
        "--root",
        &dir_arg,
        "--base",
        "main",
        "--guidance-out",
        &guidance_arg,
        "--out",
        &out_arg,
    ]);

    let mut produced_args = Vec::new();
    let result = gate_check_with_producer(&argv, &mut Vec::new(), |producer_args| {
        produced_args = producer_args.to_vec();
        std::fs::write(&guidance, CLEAN_PR_GUIDANCE_JSON)
            .map_err(|err| format!("write guidance: {err}"))?;
        std::fs::write(&guidance_md, "# guidance\n")
            .map_err(|err| format!("write guidance md: {err}"))?;
        Err("review-comments exceeded --timeout-ms during artifact_io".to_string())
    });
    assert!(
        produced_args
            .windows(2)
            .any(|pair| pair[0] == "--out" && pair[1] == guidance_arg),
        "producer must write the guidance path: {produced_args:?}"
    );
    let Err(error) = result else {
        return Err(CommandError::Failure(
            "a producer error must never let gate check pass".to_string(),
        ));
    };
    assert_eq!(error.exit_code(), crate::cli::EXIT_COULD_NOT_COMPLETE);
    assert!(!guidance.exists() && !guidance_md.exists());
    // #20358: both reports name the failure, not the file it left missing.
    for report in [out.clone(), out.with_extension("md")] {
        let text = std::fs::read_to_string(&report)
            .map_err(|err| format!("read {}: {err}", report.display()))?;
        assert!(
            text.contains("exceeded --timeout-ms during artifact_io"),
            "{text}"
        );
        // This failure names no repair of its own, so the report must.
        assert!(
            text.contains("rerun `ripr gate check --base <rev>`"),
            "{text}"
        );
        assert!(!text.contains("failed: not found"), "{text}");
    }

    // Control: the same producer returning Ok lets the gate evaluate its
    // document, so the failure above comes from the producer error alone.
    let ok = gate_check_with_producer(&argv, &mut Vec::new(), |_| {
        std::fs::write(&guidance, CLEAN_PR_GUIDANCE_JSON)
            .map_err(|err| format!("write guidance: {err}"))
    });
    assert_eq!(ok, Ok(()));
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove dir: {err}"))?;
    Ok(())
}

/// #15378: with a named root and no explicit destinations, the guidance
/// and the gate report land under the root, where `reports ci-summary
/// --root` and the report's own hints read them.
#[test]
fn gate_check_plan_puts_default_outputs_under_a_named_root() -> Result<(), String> {
    let root = unique_command_test_dir("gate-check-plan-default-root");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let root_arg = root.display().to_string();
    let plan = parse_gate_check_plan(&args(&["--root", &root_arg, "--base", "abc123"]))?;
    let guidance = root.join(DEFAULT_GATE_CHECK_GUIDANCE);
    assert_eq!(plan.guidance_out, guidance);
    assert!(
        !plan.guidance_explicit,
        "a defaulted guidance path is guarded by the root's containment"
    );
    assert_eq!(
        plan.review_comments_args.last(),
        Some(&guidance.display().to_string()),
        "review-comments must write the root-relative default: {:?}",
        plan.review_comments_args
    );
    let absolute_guidance =
        std::path::absolute(&guidance).map_err(|err| format!("absolute: {err}"))?;
    assert_eq!(plan.gate.input.pr_guidance, Some(absolute_guidance));
    assert_eq!(plan.gate.out, root.join(output::gate::DEFAULT_GATE_OUT));
    assert_eq!(
        plan.gate.out_md,
        root.join("target/ripr/reports/gate-decision.md")
    );
    // An explicit relative destination keeps its invoking-directory meaning.
    let explicit = parse_gate_check_plan(&args(&[
        "--root",
        &root_arg,
        "--base",
        "abc123",
        "--guidance-out",
        "target/gc/comments.json",
        "--out",
        "target/gc/gate.json",
    ]))?;
    assert_eq!(
        explicit.guidance_out,
        PathBuf::from("target/gc/comments.json")
    );
    assert!(explicit.guidance_explicit);
    assert_eq!(explicit.gate.out, PathBuf::from("target/gc/gate.json"));
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// #15378 end to end: `gate check --root <dir>` without destinations
/// writes the guidance and the decision under `<dir>/target/ripr`.
#[test]
fn gate_check_with_a_named_root_writes_default_reports_under_it() -> Result<(), String> {
    use crate::testing::fixture_git::{fixture_git_ok, remove_fixture_tree};
    let root = unique_command_test_dir("gate-check-default-root");
    std::fs::create_dir_all(root.join("src")).map_err(|err| format!("create src: {err}"))?;
    fixture_git_ok(&root, &["init", "-q", "--initial-branch=main"])?;
    for (key, value) in [
        ("user.name", "Gate Check"),
        ("user.email", "gate-check@example.com"),
        ("commit.gpgsign", "false"),
    ] {
        fixture_git_ok(&root, &["config", "--local", key, value])?;
    }
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|err| format!("write {path}: {err}"))
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"gatecheckroot\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(
        "src/lib.rs",
        "pub fn is_large(n: u32) -> bool {\n    n > 10\n}\n",
    )?;
    fixture_git_ok(&root, &["add", "."])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    write(
        "src/lib.rs",
        "pub fn is_large(n: u32) -> bool {\n    n >= 10\n}\n",
    )?;
    fixture_git_ok(&root, &["commit", "-q", "-am", "change"])?;

    let root_arg = root.display().to_string();
    let result = gate(&args(&[
        "check",
        "--root",
        &root_arg,
        "--base",
        "HEAD~1",
        "--mode",
        "visible-only",
    ]));
    assert_eq!(result, Ok(()), "visible-only never blocks on findings");
    for report in [
        "target/ripr/review/comments.json",
        "target/ripr/review/comments.md",
        "target/ripr/reports/gate-decision.json",
        "target/ripr/reports/gate-decision.md",
    ] {
        assert!(
            root.join(report).is_file(),
            "default report must land under --root: {report}"
        );
    }
    remove_fixture_tree(&root)
}

#[test]
fn gate_check_blocks_a_weak_boundary_test_and_passes_waived_or_fixed() -> Result<(), String> {
    use crate::testing::fixture_git::{fixture_git_ok, remove_fixture_tree};
    let root = unique_command_test_dir("gate-check-e2e");
    std::fs::create_dir_all(root.join("src")).map_err(|err| format!("create src: {err}"))?;
    fixture_git_ok(&root, &["init", "-q", "--initial-branch=main"])?;
    for (key, value) in [
        ("user.name", "Gate Check"),
        ("user.email", "gate-check@example.com"),
        ("commit.gpgsign", "false"),
    ] {
        fixture_git_ok(&root, &["config", "--local", key, value])?;
    }
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|err| format!("write {path}: {err}"))
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"gatecheck\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(
        "src/lib.rs",
        "pub fn is_large(n: u32) -> bool {\n    n > 10\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn large() {\n        assert!(is_large(50));\n    }\n}\n",
    )?;
    fixture_git_ok(&root, &["add", "."])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    write(
        "src/lib.rs",
        "pub fn is_large(n: u32) -> bool {\n    n >= 10\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn large() {\n        assert!(is_large(50));\n    }\n}\n",
    )?;
    fixture_git_ok(&root, &["commit", "-q", "-am", "weak"])?;

    let root_arg = root.display().to_string();
    let guidance_arg = root.join("out/comments.json").display().to_string();
    let out_arg = root.join("out/gate-decision.json").display().to_string();
    std::fs::create_dir_all(root.join("out")).map_err(|err| format!("create out: {err}"))?;
    let run = |extra: &[&str]| {
        let mut argv = vec![
            "check",
            "--root",
            &root_arg,
            "--base",
            "HEAD~1",
            "--guidance-out",
            &guidance_arg,
            "--out",
            &out_arg,
        ];
        argv.extend_from_slice(extra);
        gate(&args(&argv))
    };

    let weak = run(&[]);
    assert!(
        matches!(&weak, Err(CommandError::Decision(message)) if message.contains(GATE_STATUS_BLOCKED)),
        "a weak boundary test must block with exit 3: {weak:?}"
    );
    let waived = run(&["--label", "ripr-waive"]);
    assert_eq!(waived, Ok(()), "the waiver label must acknowledge the gap");
    let advisory = run(&["--mode", "visible-only"]);
    assert_eq!(advisory, Ok(()), "visible-only never blocks on findings");

    write(
        "src/lib.rs",
        "pub fn is_large(n: u32) -> bool {\n    n >= 10\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn large() {\n        assert!(is_large(50));\n        assert!(is_large(10));\n        assert!(!is_large(9));\n    }\n}\n",
    )?;
    fixture_git_ok(&root, &["commit", "-q", "-am", "boundary"])?;
    let fixed = gate(&args(&[
        "check",
        "--root",
        &root_arg,
        "--base",
        "HEAD~2",
        "--guidance-out",
        &guidance_arg,
        "--out",
        &out_arg,
    ]));
    assert_eq!(fixed, Ok(()), "a boundary-discriminating test must pass");
    remove_fixture_tree(&root)
}

/// #21223: a run that ends before it decides must not leave the decision of
/// an earlier run, and must remove nothing but a gate report.
#[test]
fn a_gate_run_that_ends_early_leaves_no_older_decision() -> Result<(), String> {
    let dir = unique_command_test_dir("gate-older-decision");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create dir: {err}"))?;
    let guidance = dir.join("comments.json");
    std::fs::write(&guidance, CLEAN_PR_GUIDANCE_JSON).map_err(|err| format!("write: {err}"))?;
    let (dir_arg, guidance_arg) = (dir.display().to_string(), guidance.display().to_string());
    let out = dir.join(output::gate::DEFAULT_GATE_OUT);
    let out_md = output::gate::markdown_path_for(&out);
    let evaluate = |extra: &[&str]| {
        let mut argv = vec![
            "evaluate",
            "--root",
            &dir_arg,
            "--pr-guidance",
            &guidance_arg,
        ];
        argv.extend(extra);
        gate(&args(&argv))
    };
    let early: [&[&str]; 3] = [
        &[
            "check", "--root", &dir_arg, "--base", "main", "--mode", "bogus",
        ],
        // The guidance path is a directory, so it cannot be cleared.
        &[
            "check",
            "--root",
            &dir_arg,
            "--base",
            "main",
            "--guidance-out",
            &dir_arg,
        ],
        &["evaluate", "--root", &dir_arg],
    ];
    for argv in early {
        evaluate(&[]).map_err(|err| format!("{err:?}"))?;
        assert!(out.is_file() && out_md.is_file());
        assert!(gate(&args(argv)).is_err(), "{argv:?}");
        assert!(!out.exists() && !out_md.exists(), "{argv:?}");
    }

    // A completed config_error keeps the report it wrote over the old one.
    evaluate(&[]).map_err(|err| format!("{err:?}"))?;
    std::fs::write(&guidance, "not json").map_err(|err| format!("write: {err}"))?;
    assert!(evaluate(&[]).is_err());
    let written = std::fs::read_to_string(&out).map_err(|err| format!("read: {err}"))?;
    assert!(written.contains("config_error"), "{written}");
    // Also when both runs write the same text within one tick of the clock.
    for _ in 0..3 {
        assert!(evaluate(&[]).is_err());
        assert!(out.is_file() && out_md.is_file());
    }

    // Any other file the arguments name stays.
    let other = dir.join("notes.json");
    std::fs::write(&other, "{\"tool\":\"ripr\"}").map_err(|err| format!("write: {err}"))?;
    let other_arg = other.display().to_string();
    assert!(gate(&args(&["check", "--out", &other_arg, "--mode", "bogus"])).is_err());
    assert!(other.is_file());
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove dir: {err}"))
}

/// #21941: `gate check` must not block on a weak boundary in a file `ripr check`
/// already leaves out through `.gitattributes` `linguist-generated`.
#[test]
fn gate_check_leaves_out_linguist_generated_changed_files() -> Result<(), String> {
    use crate::testing::fixture_git::{fixture_git_ok, remove_fixture_tree};
    let root = unique_command_test_dir("gate-check-linguist-generated");
    std::fs::create_dir_all(root.join("src")).map_err(|err| format!("create src: {err}"))?;
    fixture_git_ok(&root, &["init", "-q", "--initial-branch=main"])?;
    for (key, value) in [
        ("user.name", "Gate Check"),
        ("user.email", "gate-check@example.com"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
    ] {
        fixture_git_ok(&root, &["config", "--local", key, value])?;
    }
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|err| format!("write {path}: {err}"))
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"gatecheck_linguist\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(
        "src/lib.rs",
        "pub fn is_large(n: u32) -> bool {\n    n > 10\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn large() {\n        assert!(is_large(50));\n    }\n}\n",
    )?;
    write(".gitattributes", "src/lib.rs linguist-generated\n")?;
    fixture_git_ok(&root, &["add", "."])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    write(
        "src/lib.rs",
        "pub fn is_large(n: u32) -> bool {\n    n >= 10\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn large() {\n        assert!(is_large(50));\n    }\n}\n",
    )?;
    fixture_git_ok(&root, &["commit", "-q", "-am", "weak"])?;

    let root_arg = root.display().to_string();
    let guidance_arg = root.join("out/comments.json").display().to_string();
    let out_arg = root.join("out/gate-decision.json").display().to_string();
    std::fs::create_dir_all(root.join("out")).map_err(|err| format!("create out: {err}"))?;
    let result = gate(&args(&[
        "check",
        "--root",
        &root_arg,
        "--base",
        "HEAD~1",
        "--guidance-out",
        &guidance_arg,
        "--out",
        &out_arg,
    ]));
    assert_eq!(
        result,
        Ok(()),
        "linguist-generated weak boundary must not block"
    );
    let text = std::fs::read_to_string(root.join("out/gate-decision.json"))
        .map_err(|err| format!("read gate decision: {err}"))?;
    let document: serde_json::Value =
        serde_json::from_str(&text).map_err(|err| format!("parse gate decision: {err}"))?;
    assert!(
        document["warnings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_str)
            .any(|warning| warning.contains("gitattributes_excluded_files")),
        "{document}"
    );
    remove_fixture_tree(&root)
}
