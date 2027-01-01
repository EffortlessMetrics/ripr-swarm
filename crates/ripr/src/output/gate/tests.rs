#![cfg(not(ripr_lib_test_skip = "output"))]
use super::baseline_match::baseline_index_from_value;
use super::*;
use crate::testing::fixture_workspace::{HermeticGateFixture, hermetic_gate_fixture_root};
use sha2::{Digest, Sha256};
use std::sync::Arc;

/// Best-effort temp-dir teardown. The `io::Result` is matched with `if let`
/// so a `#[must_use]` cleanup failure is an explicit ignore.
fn ignore_remove_dir_all(path: impl AsRef<Path>) {
    if let Ok(()) = fs::remove_dir_all(path) {}
}

/// #5263: gate-decision.json must bind the decision to the build that
/// produced it and to the exact input bytes it consumed, copying the input
/// document's own producer receipt when it carries one. Without this block a
/// stale gate receipt (older binary, changed guidance document at the same
/// path) is byte-indistinguishable from a fresh one.
#[test]
fn gate_decision_records_subject_identity_of_build_and_inputs() -> Result<(), String> {
    let root = temp_dir("gate-subject")?;
    fs::create_dir_all(&root).map_err(|err| format!("create temp root: {err}"))?;
    let guidance_path = root.join("comments.json");
    let write_guidance = |receipt: Value| -> Result<(), String> {
        let mut document = serde_json::json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "status": "advisory",
            "root": ".",
            "base": "main",
            "head": "HEAD",
            "comments": [],
            "summary_only": [],
            "suppressed": [],
            "warnings": []
        });
        if !receipt.is_null() {
            document["run_receipt"] = receipt;
        }
        fs::write(
            &guidance_path,
            serde_json::to_string_pretty(&document)
                .map_err(|err| format!("serialize guidance: {err}"))?,
        )
        .map_err(|err| format!("write guidance: {err}"))
    };
    let input = |root: &Path| -> GateEvaluateInput {
        GateEvaluateInput {
            root: root.to_path_buf(),
            repo_exposure: None,
            pr_guidance: Some(PathBuf::from("comments.json")),
            gap_ledger: None,
            sarif_policy: None,
            labels_json: None,
            labels: Vec::new(),
            agent_verify: None,
            agent_receipt: None,
            recommendation_calibration: None,
            mutation_calibration: None,
            baseline: None,
            mode: GateMode::VisibleOnly,
            acknowledgement_labels: Vec::new(),
            exception_policy: None,
            acknowledgements: None,
        }
    };

    write_guidance(serde_json::json!({
        "schema_version": "0.1",
        "status": "complete",
        "root_identity": "//example/checkout",
        "base_sha": "1111111111111111111111111111111111111111",
        "head_sha": "2222222222222222222222222222222222222222",
        "reusable_cache_identity": "sha256:producer-cache-identity"
    }))?;
    let report = build_gate_decision_report(&input(&root))?;
    let value: Value = serde_json::from_str(&render_gate_decision_json(&report)?)
        .map_err(|err| format!("gate decision JSON should parse: {err}"))?;

    assert_eq!(
        value["subject"]["analyzer_version"],
        crate::build_identity::cache_identity(),
        "the subject must stamp the build identity of the writing binary"
    );
    let expected_hash = format!(
        "sha256:{:x}",
        Sha256::digest(fs::read(&guidance_path).map_err(|err| format!("read guidance: {err}"))?)
    );
    assert_eq!(
        value["subject"]["inputs"]["pr_guidance"]["content_hash"], expected_hash,
        "the subject must hash the exact bytes consumed"
    );
    let producer = &value["subject"]["inputs"]["pr_guidance"]["producer_subject"];
    assert_eq!(
        producer["base_sha"],
        "1111111111111111111111111111111111111111"
    );
    assert_eq!(
        producer["head_sha"],
        "2222222222222222222222222222222222222222"
    );
    assert_eq!(producer["root_identity"], "//example/checkout");
    assert_eq!(
        producer["reusable_cache_identity"],
        "sha256:producer-cache-identity"
    );

    // Rewriting the guidance document in place at the same path must change
    // the recorded content hash: a receipt regenerated against different
    // bytes is no longer indistinguishable from the original.
    write_guidance(serde_json::json!({
        "schema_version": "0.1",
        "status": "complete",
        "root_identity": "//example/checkout",
        "base_sha": "3333333333333333333333333333333333333333",
        "head_sha": "4444444444444444444444444444444444444444",
        "reusable_cache_identity": "sha256:producer-cache-identity-2"
    }))?;
    let report = build_gate_decision_report(&input(&root))?;
    let value: Value = serde_json::from_str(&render_gate_decision_json(&report)?)
        .map_err(|err| format!("gate decision JSON should parse: {err}"))?;
    assert_ne!(
        value["subject"]["inputs"]["pr_guidance"]["content_hash"], expected_hash,
        "changed input bytes at the same path must change the recorded hash"
    );
    assert_eq!(
        value["subject"]["inputs"]["pr_guidance"]["producer_subject"]["base_sha"],
        "3333333333333333333333333333333333333333"
    );

    // A guidance document without a producer receipt renders the content
    // hash but no producer subject: nothing is invented.
    write_guidance(Value::Null)?;
    let report = build_gate_decision_report(&input(&root))?;
    let value: Value = serde_json::from_str(&render_gate_decision_json(&report)?)
        .map_err(|err| format!("gate decision JSON should parse: {err}"))?;
    assert!(
        value
            .pointer("/subject/inputs/pr_guidance/producer_subject")
            .is_none(),
        "no run_receipt means no producer subject"
    );
    assert_eq!(
        value["subject"]["inputs"]["pr_guidance"]["content_hash"],
        format!(
            "sha256:{:x}",
            Sha256::digest(
                fs::read(&guidance_path).map_err(|err| format!("read guidance: {err}"))?
            )
        )
    );

    // Decision-changing inputs beyond the candidate source are covered too:
    // a baseline file and CLI labels each bind their own identity (review
    // round 1), and absent inputs stay absent.
    let baseline_path = root.join("baseline.json");
    fs::write(&baseline_path, r#"{"schema_version":"0.1","decisions":[]}"#)
        .map_err(|err| format!("write baseline: {err}"))?;
    let mut input = input(&root);
    input.baseline = Some(PathBuf::from("baseline.json"));
    input.labels = vec!["ripr-waive".to_string()];
    let report = build_gate_decision_report(&input)?;
    let value: Value = serde_json::from_str(&render_gate_decision_json(&report)?)
        .map_err(|err| format!("gate decision JSON should parse: {err}"))?;
    assert_eq!(
        value["subject"]["inputs"]["baseline"]["content_hash"],
        format!(
            "sha256:{:x}",
            Sha256::digest(
                fs::read(&baseline_path).map_err(|err| format!("read baseline: {err}"))?
            )
        )
    );
    assert_eq!(
        value["subject"]["labels_sha256"],
        format!("sha256:{:x}", Sha256::digest(b"ripr-waive\0"))
    );
    assert!(
        value.pointer("/subject/inputs/repo_exposure").is_none(),
        "unsupplied inputs carry no subject entry"
    );

    ignore_remove_dir_all(&root);
    Ok(())
}

#[test]
fn gate_visible_only_records_pr_guidance_without_blocking() -> Result<(), String> {
    let (_fixture_input, input) = fixture_input(GateMode::VisibleOnly)?;
    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "advisory");
    assert_eq!(report.summary.evaluated, 1);
    assert_eq!(report.summary.advisory, 1);
    assert!(!gate_decision_should_fail(&report));
    let json_text = render_gate_decision_json(&report)?;
    let value: Value = serde_json::from_str(&json_text)
        .map_err(|err| format!("gate decision JSON should parse: {err}"))?;
    assert_eq!(value["schema_version"], SCHEMA_VERSION);
    assert_eq!(value["status"], "advisory");
    assert_eq!(value["decisions"][0]["decision"], "advisory");
    assert_eq!(
        value["decisions"][0]["evidence"]["recommended_test"],
        "tests/pricing.rs::above_threshold_gets_discount"
    );
    let markdown = render_gate_decision_markdown(&report);
    assert!(markdown.contains("# RIPR Gate Decision"));
    assert!(markdown.contains("Decision: advisory"));
    assert!(markdown.contains("visible-only mode records evidence without blocking"));
    Ok(())
}

#[test]
fn gate_unknown_status_fails_closed() -> Result<(), String> {
    // Fail closed: an unknown producer status must never read as a pass.
    let (_fixture_input, input) = fixture_input(GateMode::VisibleOnly)?;
    let mut report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "advisory");
    assert!(!gate_decision_should_fail(&report));
    report.status = "future_unknown_status".to_string();
    assert!(gate_decision_should_fail(&report));
    report.status = "pass".to_string();
    assert!(!gate_decision_should_fail(&report));
    Ok(())
}

#[test]
fn gate_acknowledgeable_blocks_policy_candidate_without_label() -> Result<(), String> {
    let (_fixture_input, input) = fixture_input(GateMode::Acknowledgeable)?;
    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "blocked");
    assert_eq!(report.summary.blocking, 1);
    assert!(gate_decision_should_fail(&report));
    assert_eq!(report.decisions[0].decision, "blocking");
    // #2640: the reason names the label that would have acknowledged the gap.
    assert_eq!(
        report.decisions[0].gate_reason,
        "policy-eligible gap blocks under acknowledgeable mode without a matching acknowledgement label (expected: `ripr-waive`)"
    );
    Ok(())
}

#[test]
fn gate_inline_failure_detail_names_seam_location_and_next_command() -> Result<(), String> {
    // #1440: at the point of failure the inline detail must name the exact
    // seam location and the producer-owned next command so consumers do not
    // need artifact archaeology to act on a correct signal. #3906: that
    // command is the repair start when the card carries one, else the
    // inspection brief.
    let (_fixture_input, input) = fixture_input(GateMode::Acknowledgeable)?;
    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "blocked");
    let inline = gate_decision_inline_detail(&report);
    let decision = &report.decisions[0];
    let missing = decision
        .repair_route
        .missing_discriminator
        .as_deref()
        .ok_or_else(|| "fixture must provide the missing discriminator".to_owned())?;
    let static_class = decision
        .static_class
        .as_deref()
        .ok_or_else(|| "fixture must provide the static classification".to_owned())?;
    assert!(
        inline.contains(&format!(" ({static_class})")),
        "inline detail missing static classification: {inline}"
    );
    assert!(
        inline.contains(missing),
        "inline detail missing exact repair discriminator: {inline}"
    );
    assert!(
        inline.contains("1 blocking gap(s); first:"),
        "inline detail lost the blocking summary: {inline}"
    );
    assert!(
        inline.contains("[src/pricing.rs:88]"),
        "inline detail missing seam location: {inline}"
    );
    // #3906: the fixture seam passes the repair-packet flip, so the blocked
    // gate names the repair transaction's start, not the inspection brief.
    assert!(
        inline.contains(
            "; start the repair with `ripr agent repair --root . --seam-id 8f7fa8644fd12280 --phase before`",
        ),
        "inline detail missing the repair start: {inline}"
    );
    assert!(
        !inline.contains("inspect with"),
        "inline detail must offer one route: {inline}"
    );

    // Without a carried repair start the inspection brief stays the route.
    let mut without_repair = report.clone();
    without_repair.decisions[0].repair_route.repair_command = None;
    let inline = gate_decision_inline_detail(&without_repair);
    assert!(
        inline.contains(
            "; inspect with `ripr agent brief --root . --seam-id 8f7fa8644fd12280 --json > target/ripr/workflow/agent-brief.json`",
        ),
        "inline detail missing inspection command: {inline}"
    );
    Ok(())
}

#[test]
fn gate_inline_failure_detail_preserves_line_only_anchor() -> Result<(), String> {
    let (_fixture_input, input) = fixture_input(GateMode::Acknowledgeable)?;
    let mut report = build_gate_decision_report(&input)?;
    report.decisions[0].placement.path = None;
    report.decisions[0].placement.line = Some(88);
    let inline = gate_decision_inline_detail(&report);
    assert!(
        inline.contains("[(no file anchor):88]"),
        "inline detail dropped line-only anchor: {inline}"
    );
    Ok(())
}

#[test]
fn gate_acknowledgeable_keeps_waived_candidate_visible() -> Result<(), String> {
    let (_fixture_input, mut input) = fixture_input(GateMode::Acknowledgeable)?;
    input.labels.push("ripr-waive".to_string());
    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "acknowledged");
    assert_eq!(report.summary.acknowledged, 1);
    assert!(!gate_decision_should_fail(&report));
    assert_eq!(
        report.decisions[0].policy.acknowledgement_label,
        Some("ripr-waive".to_string())
    );
    assert_eq!(
        report.decisions[0].policy.acknowledgement_global_scope,
        Some(true)
    );
    assert_eq!(
        report.decisions[0]
            .policy
            .acknowledgement_match_kind
            .as_deref(),
        Some(structured_acknowledgements::MATCH_KIND_LEGACY_LABEL)
    );
    Ok(())
}

#[test]
fn gate_structured_acknowledgement_scopes_to_matching_canonical_gap() -> Result<(), String> {
    // Concurrent tests share one hermetic root, so each ledger file name is unique to its test.
    let (_fixture, mut input) = fixture_input(GateMode::Acknowledgeable)?;
    let root = input.root.clone();
    let ledger_path = root.join("scoped-match-acknowledgements.toml");
    if let Some(parent) = ledger_path.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("create policy dir: {err}"))?;
    }
    fs::write(
        &ledger_path,
        r#"
schema_version = 1
[[acknowledgements]]
acknowledgement_id = "ack-pricing-threshold"
canonical_gap_id = "gap:dedf923a13a00573"
reason = "accepted for this PR"
actor = "reviewer"
created_at = "2026-01-01"
"#,
    )
    .map_err(|err| format!("write acknowledgements ledger: {err}"))?;
    input.acknowledgements = Some(PathBuf::from("scoped-match-acknowledgements.toml"));
    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "acknowledged");
    assert_eq!(report.summary.acknowledged, 1);
    assert_eq!(report.summary.blocking, 0);
    assert_eq!(
        report.decisions[0].policy.acknowledgement_id.as_deref(),
        Some("ack-pricing-threshold")
    );
    assert_eq!(
        report.decisions[0].policy.acknowledgement_global_scope,
        Some(false)
    );
    Ok(())
}

#[test]
fn gate_structured_acknowledgement_does_not_ack_unrelated_canonical_gap() -> Result<(), String> {
    let (_fixture, mut input) = fixture_input(GateMode::Acknowledgeable)?;
    let root = input.root.clone();
    let ledger_path = root.join("unrelated-gap-acknowledgements.toml");
    fs::write(
        &ledger_path,
        r#"
schema_version = 1
[[acknowledgements]]
acknowledgement_id = "ack-other"
canonical_gap_id = "gap:unrelated"
reason = "wrong target"
actor = "reviewer"
created_at = "2026-01-01"
"#,
    )
    .map_err(|err| format!("write acknowledgements ledger: {err}"))?;
    input.acknowledgements = Some(PathBuf::from("unrelated-gap-acknowledgements.toml"));
    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "blocked");
    assert_eq!(report.summary.blocking, 1);
    assert_eq!(report.summary.acknowledged, 0);
    Ok(())
}

/// #21201: a row past its review date still applies, but the run says so, and a
/// row that names the blocking gap without matching it is named with the reason.
#[test]
fn gate_acknowledgement_rows_that_need_attention_are_named_in_warnings() -> Result<(), String> {
    let row = |extra: &str| {
        format!(
            r#"
schema_version = 1
[[acknowledgements]]
acknowledgement_id = "ack-pricing-threshold"
canonical_gap_id = "gap:dedf923a13a00573"
reason = "accepted for this PR"
actor = "reviewer"
created_at = "2026-01-01"
{extra}
"#
        )
    };
    let today = crate::output::suppressions::current_iso_date();
    let run = |extra: &str| -> Result<(String, Vec<String>), String> {
        let (_fixture, mut input) = fixture_input(GateMode::Acknowledgeable)?;
        let name = "rows-needing-attention-acknowledgements.toml";
        fs::write(input.root.join(name), row(extra))
            .map_err(|err| format!("write acknowledgements ledger: {err}"))?;
        input.acknowledgements = Some(PathBuf::from(name));
        let report = build_gate_decision_report(&input)?;
        let named = report
            .warnings
            .into_iter()
            .filter(|warning| warning.contains("`ack-pricing-threshold`"))
            .collect();
        Ok((report.status, named))
    };

    for due in ["2020-01-01", today.as_str()] {
        let (status, named) = run(&format!("review_after = \"{due}\""))?;
        assert_eq!(status, "acknowledged", "{named:?}");
        assert!(
            named.len() == 1 && named[0].contains(&format!("due for review on {due}")),
            "{named:?}"
        );
    }
    let (status, named) = run("review_after = \"2999-01-01\"")?;
    assert_eq!(
        (status.as_str(), named.len()),
        ("acknowledged", 0),
        "{named:?}"
    );

    for (extra, reason) in [
        ("seam_id = \"deadbeef\"", "its `seam_id` is `deadbeef`"),
        (
            "repository = \"/elsewhere\"",
            "its `repository` is `/elsewhere`",
        ),
    ] {
        let (status, named) = run(extra)?;
        assert_eq!(status, "blocked", "{named:?}");
        assert!(
            named.len() == 1 && named[0].contains("was not applied") && named[0].contains(reason),
            "{named:?}"
        );
    }
    Ok(())
}

#[test]
fn gate_malformed_structured_acknowledgement_is_config_error() -> Result<(), String> {
    let (_fixture, mut input) = fixture_input(GateMode::Acknowledgeable)?;
    let root = input.root.clone();
    let ledger_path = root.join("bad-acknowledgements.toml");
    fs::write(&ledger_path, "not valid toml [[")
        .map_err(|err| format!("write bad ledger: {err}"))?;
    input.acknowledgements = Some(PathBuf::from("bad-acknowledgements.toml"));
    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "config_error");
    assert!(
        report
            .config_errors
            .iter()
            .any(|error| error.contains("structured acknowledgements")),
        "expected structured acknowledgement load failure, got {:?}",
        report.config_errors
    );
    Ok(())
}

/// #11206: a baseline-check run with no baseline is the first-time-team
/// misconfiguration; the config error must say how to proceed.
#[test]
fn gate_baseline_mode_without_baseline_names_the_way_forward() -> Result<(), String> {
    let (_fixture_input, input) = fixture_input(GateMode::BaselineCheck)?;
    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "config_error");
    let error = report
        .config_errors
        .iter()
        .find(|error| error.contains("requires an explicit --baseline"))
        .ok_or("missing baseline config error")?;
    assert!(error.contains("ripr baseline create --from"), "{error}");
    assert!(error.contains("--mode visible-only"), "{error}");
    assert!(error.contains("BASELINE_LEDGER_WORKFLOW.md"), "{error}");
    Ok(())
}

/// Discriminating negative: a required baseline that is named but missing
/// gets the same pointer, while an unrelated config error (a gap ledger that
/// cannot be read) does not borrow the baseline advice.
#[test]
fn gate_baseline_hint_is_only_on_baseline_errors() -> Result<(), String> {
    let (_fixture_input, mut input) = fixture_input(GateMode::BaselineCheck)?;
    input.baseline = Some(PathBuf::from("no-such-baseline.json"));
    input.gap_ledger = Some(PathBuf::from("no-such-ledger.json"));
    let report = build_gate_decision_report(&input)?;
    let baseline_error = report
        .config_errors
        .iter()
        .find(|error| error.contains("required baseline"))
        .ok_or("missing required-baseline config error")?;
    assert!(
        baseline_error.contains("ripr baseline create --from"),
        "{baseline_error}"
    );
    let ledger_error = report
        .config_errors
        .iter()
        .find(|error| error.contains("gap decision ledger input"))
        .ok_or("missing ledger config error")?;
    assert!(
        !ledger_error.contains("ripr baseline create"),
        "{ledger_error}"
    );
    Ok(())
}

/// #20359: guidance in a format this binary does not know is refused, like a
/// baseline is, instead of being read as if it were the supported one.
#[test]
fn gate_refuses_guidance_with_an_unsupported_schema_version() -> Result<(), String> {
    let dir = temp_dir("gate-guidance-schema")?;
    let (_fixture_input, mut input) = fixture_input(GateMode::Acknowledgeable)?;
    for (version, status) in [
        (serde_json::json!("0.1"), "pass"),
        (serde_json::json!("9.9"), "config_error"),
    ] {
        let document = serde_json::json!({
            "schema_version": version, "tool": "ripr", "status": "advisory", "comments": []
        });
        input.pr_guidance = Some(write_temp_json(
            &dir,
            "comments.json",
            &document.to_string(),
        )?);
        let report = build_gate_decision_report(&input)?;
        assert_eq!(
            report.status, status,
            "{version}: {:?}",
            report.config_errors
        );
        if status == "config_error" {
            assert!(
                report
                    .config_errors
                    .iter()
                    .any(|error| error
                        .contains("unsupported schema_version \"9.9\"; expected \"0.1\"")),
                "{:?}",
                report.config_errors
            );
        }
    }
    ignore_remove_dir_all(dir);
    Ok(())
}

/// #11206: a repo-exposure report passed as `--gap-ledger` names the inputs
/// the gate accepts; a document that is not a repo-exposure report does not
/// claim to be one.
#[test]
fn gate_gap_ledger_that_is_not_a_ledger_names_accepted_sources() -> Result<(), String> {
    let dir = temp_dir("gate-gap-ledger-hint")?;
    let exposure = write_temp_json(&dir, "repo-exposure.json", r#"{"seams": []}"#)?;
    let other = write_temp_json(&dir, "other.json", r#"{"unknown_key": []}"#)?;
    let (_fixture_input, mut input) = fixture_input(GateMode::VisibleOnly)?;
    input.pr_guidance = None;

    input.gap_ledger = Some(exposure);
    let report = build_gate_decision_report(&input)?;
    let error = report
        .config_errors
        .first()
        .ok_or("repo-exposure ledger must be a config error")?;
    assert!(error.contains("repo-exposure report"), "{error}");
    assert!(error.contains("--pr-guidance"), "{error}");
    assert!(
        error.contains("ripr reports gap-ledger --repo-exposure"),
        "{error}"
    );
    assert!(!error.contains("--check-output"), "{error}");

    // #20554: a live report stamps its own schema version, so it stops at the
    // schema check and needs the same way out.
    input.gap_ledger = Some(write_temp_json(
        &dir,
        "stamped-exposure.json",
        r#"{"schema_version": "0.5", "seams": []}"#,
    )?);
    let report = build_gate_decision_report(&input)?;
    let error = report
        .config_errors
        .first()
        .ok_or("stamped repo-exposure ledger must be a config error")?;
    assert!(error.contains("[unsupported_schema]"), "{error}");
    assert!(error.contains("repo-exposure report"), "{error}");
    assert!(error.contains("ripr gate check --base"), "{error}");

    input.gap_ledger = Some(other);
    let report = build_gate_decision_report(&input)?;
    let error = report
        .config_errors
        .first()
        .ok_or("unknown ledger must be a config error")?;
    assert!(error.contains("not a gap decision ledger"), "{error}");
    assert!(!error.contains("repo-exposure report"), "{error}");
    ignore_remove_dir_all(dir);
    Ok(())
}

/// #20554: a check-output ledger that dropped every finding is not a clean
/// result. One whose report had nothing to record still is.
#[test]
fn gate_refuses_a_check_output_ledger_that_dropped_its_findings() -> Result<(), String> {
    use crate::output::gap_decision_ledger::{
        GapDecisionLedgerInput, GapDecisionLedgerSourceKind, build_gap_decision_ledger_report,
        render_gap_decision_ledger_json,
    };
    let dir = temp_dir("gate-gap-ledger-unprojected")?;
    let (_fixture_input, mut input) = fixture_input(GateMode::Acknowledgeable)?;
    input.pr_guidance = None;
    let finding = serde_json::json!({"id": "f1", "language": "rust"});
    let deleted = serde_json::json!({
        "id": "f2", "language": "rust", "source_currentness": "base_deleted"
    });
    for (findings, status) in [
        (vec![finding], "config_error"),
        (vec![deleted], "pass"),
        (Vec::new(), "pass"),
    ] {
        let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
            root: ".".to_string(),
            generated_at: "0".to_string(),
            records_path: "check.json".to_string(),
            records_json: Ok(serde_json::json!({ "findings": findings }).to_string()),
            source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        });
        let ledger = render_gap_decision_ledger_json(&report)?;
        input.gap_ledger = Some(write_temp_json(&dir, "ledger.json", &ledger)?);
        let report = build_gate_decision_report(&input)?;
        assert_eq!(report.status, status, "{:?}", report.config_errors);
        if status == "config_error" {
            let error = report.config_errors.first().ok_or("missing error")?;
            assert!(error.contains("contained 1 finding"), "{error}");
            assert!(error.contains("ripr gate check --base"), "{error}");
        }
    }
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_rejects_a_future_gap_ledger_schema_before_reading_records() -> Result<(), String> {
    let dir = temp_dir("gate-gap-ledger-schema")?;
    let ledger = write_temp_json(
        &dir,
        "gap-decision-ledger.json",
        r#"{"schema_version":"0.2","kind":"gap_decision_ledger","records":[{"gap_id":"gap:future"}]}"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::VisibleOnly)?;
    input.pr_guidance = None;
    input.gap_ledger = Some(ledger);

    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "config_error");
    let error = report
        .config_errors
        .iter()
        .find(|error| error.contains("gap decision ledger input"))
        .ok_or("missing gap-ledger schema config error")?;
    assert!(error.contains("[unsupported_schema]"), "{error}");
    assert!(error.contains("0.2"), "{error}");
    assert!(error.contains("supports `0.1`"), "{error}");
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_calibrated_mode_requires_explicit_baseline() -> Result<(), String> {
    let (_fixture_input, input) = fixture_input(GateMode::CalibratedGate)?;
    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "config_error");
    assert_eq!(report.summary.evaluated, 0);
    assert!(gate_decision_should_fail(&report));
    assert!(
        report
            .config_errors
            .iter()
            .any(|error| error.contains("requires an explicit --baseline"))
    );
    // The adoption tail names the mode that was requested, not baseline-check.
    let error = report
        .config_errors
        .iter()
        .find(|error| error.contains("requires an explicit --baseline"))
        .ok_or("missing baseline config error")?;
    assert!(error.contains("To adopt calibrated-gate,"), "{error}");
    assert!(!error.contains("baseline-check"), "{error}");
    Ok(())
}

#[test]
fn gate_fails_closed_on_limited_partial_scope_pr_guidance() -> Result<(), String> {
    // RIPR-PROP-0019 decision 5: a structurally valid guidance document that
    // discloses a `limited_partial_scope` producer run is a partial
    // denominator, never a gate input — fail closed like a malformed document.
    let dir = temp_dir("gate-partial-pr-guidance")?;
    let guidance = write_temp_json(
        &dir,
        "comments.json",
        r#"{
          "schema_version": "0.1",
          "tool": "ripr",
          "status": "advisory",
          "comments": [],
          "analysis_scope": {
            "run_status": "limited_partial_scope",
            "gate_eligibility": "ineligible"
          }
        }"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::VisibleOnly)?;
    input.pr_guidance = Some(guidance);

    let report = build_gate_decision_report(&input)?;

    assert_eq!(report.status, "config_error");
    assert!(gate_decision_should_fail(&report));
    assert_eq!(
        report.summary.evaluated, 0,
        "a partial denominator must not be evaluated as a complete input"
    );
    assert!(
        report
            .config_errors
            .iter()
            .any(|error| error.contains("limited_partial_scope")),
        "config error must name the partial run state: {:?}",
        report.config_errors
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_fails_closed_on_typed_incomplete_analysis_outcome() -> Result<(), String> {
    let dir = temp_dir("gate-typed-incomplete-outcome")?;
    let guidance = write_temp_json(
        &dir,
        "comments.json",
        r#"{
          "schema_version": "0.1",
          "tool": "ripr",
          "status": "advisory",
          "comments": [],
          "analysis_outcome": {
            "analysis_complete": false,
            "outcome": {
              "kind": "unsupported_input",
              "limitations": [
                {
                  "kind": "unresolved_conflict_markers",
                  "recovery": {"kind": "resolve_conflicts"}
                }
              ]
            }
          }
        }"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::VisibleOnly)?;
    input.pr_guidance = Some(guidance);

    let report = build_gate_decision_report(&input)?;

    assert_eq!(report.status, "config_error");
    assert!(gate_decision_should_fail(&report));
    assert_eq!(report.summary.evaluated, 0);
    assert!(
        report
            .config_errors
            .iter()
            .any(|error| { error.contains("unsupported_input") && error.contains("incomplete") })
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_gap_ledger_and_baseline_rejections_name_typed_outcome_kind() -> Result<(), String> {
    let dir = temp_dir("gate-typed-incomplete-consumers")?;
    let envelope = r#"{
      "analysis_outcome": {
        "analysis_complete": false,
        "outcome": {"kind": "unsupported_input"}
      }
    }"#;

    let gap_ledger = write_temp_json(&dir, "gap-ledger.json", envelope)?;
    let (_fixture_gap_input, mut gap_input) = fixture_input(GateMode::VisibleOnly)?;
    gap_input.pr_guidance = None;
    gap_input.gap_ledger = Some(gap_ledger);
    let gap_report = build_gate_decision_report(&gap_input)?;
    assert_eq!(gap_report.status, "config_error");
    assert!(
        gap_report
            .config_errors
            .iter()
            .any(|error| error.contains("gap decision ledger")
                && error.contains("unsupported_input")),
        "gap-ledger rejection must name the typed outcome kind: {:?}",
        gap_report.config_errors
    );

    let baseline = write_temp_json(&dir, "baseline.json", envelope)?;
    let (_fixture_baseline_input, mut baseline_input) = fixture_input(GateMode::CalibratedGate)?;
    baseline_input.pr_guidance = None;
    baseline_input.baseline = Some(baseline);
    let baseline_report = build_gate_decision_report(&baseline_input)?;
    assert_eq!(baseline_report.status, "config_error");
    assert!(
        baseline_report
            .config_errors
            .iter()
            .any(|error| error.contains("baseline") && error.contains("unsupported_input")),
        "baseline rejection must name the typed outcome kind: {:?}",
        baseline_report.config_errors
    );

    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn check_output_gap_ledger_preserves_incomplete_outcome_for_gate_consumers() -> Result<(), String> {
    let dir = temp_dir("gate-check-output-typed-outcome")?;
    let check_output = serde_json::json!({
        "findings": [],
        "analysis_outcome": {
            "analysis_complete": false,
            "outcome": {"kind": "unsupported_input"}
        }
    });
    let source = serde_json::to_string(&check_output)
        .map_err(|error| format!("serialize check output failed: {error}"))?;
    let ledger = crate::output::gap_decision_ledger::build_gap_decision_ledger_report(
        crate::output::gap_decision_ledger::GapDecisionLedgerInput {
            root: dir.display().to_string(),
            generated_at: "test".to_string(),
            source_kind:
                crate::output::gap_decision_ledger::GapDecisionLedgerSourceKind::CheckOutput,
            records_path: "check-output.json".to_string(),
            records_json: Ok(source),
        },
    );
    let ledger_json = crate::output::gap_decision_ledger::render_gap_decision_ledger_json(&ledger)?;
    assert!(
        ledger_json.contains("\"analysis_outcome\""),
        "check-output ledger must retain the producer outcome: {ledger_json}"
    );
    let ledger_path = write_temp_json(&dir, "gap-ledger.json", &ledger_json)?;

    let (_fixture_gate_input, mut gate_input) = fixture_input(GateMode::VisibleOnly)?;
    gate_input.pr_guidance = None;
    gate_input.gap_ledger = Some(ledger_path);
    let report = build_gate_decision_report(&gate_input)?;

    assert_eq!(report.status, "config_error");
    assert_eq!(report.summary.evaluated, 0);
    assert!(
        report
            .config_errors
            .iter()
            .any(|error| error.contains("unsupported_input")),
        "gate must reject the real check-output ledger with its typed kind: {:?}",
        report.config_errors
    );

    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_refuses_ledger_generated_from_findings_bounded_check_output() -> Result<(), String> {
    // #5203 follow-up to the Codex P1 on #5271: a ledger generated from a
    // findings-bounded check document must carry the bound marker, or the
    // gate evaluates a truncated prefix as a complete denominator. The
    // fixture renders 1 of 2 findings (the alignment covers the rendered
    // prefix only, exactly like the bounded producer); the gate must refuse
    // the generated ledger, not evaluate the prefix.
    let dir = temp_dir("gate-findings-bound-generated-ledger")?;
    let check_output = serde_json::json!({
        "schema_version": "0.2",
        "findings": [
            {"id": "rendered-prefix-finding", "classification": "reachable_unrevealed"}
        ],
        "summary": {"findings": 2},
        "finding_alignment": {
            "items": [
                {"evidence_class": "presentation_text", "gap_state": "unknown"}
            ]
        },
        "run_limitations": [
            {
                "category": "limited_findings_bound",
                "run_status": "limited_findings_bound",
                "basis": "check_findings_byte_budget",
                "downstream_consumable": false,
                "message": "rendered 1 of 2 findings within the findings-array byte budget (RIPR_CHECK_FINDINGS_BYTES=1; raise it or set =0 for the full set)",
                "repair_route": "output/check-findings-budget"
            }
        ]
    });
    let source = serde_json::to_string(&check_output)
        .map_err(|error| format!("serialize check output failed: {error}"))?;
    let ledger = crate::output::gap_decision_ledger::build_gap_decision_ledger_report(
        crate::output::gap_decision_ledger::GapDecisionLedgerInput {
            root: dir.display().to_string(),
            generated_at: "test".to_string(),
            source_kind:
                crate::output::gap_decision_ledger::GapDecisionLedgerSourceKind::CheckOutput,
            records_path: "check-output.json".to_string(),
            records_json: Ok(source),
        },
    );
    let ledger_json = crate::output::gap_decision_ledger::render_gap_decision_ledger_json(&ledger)?;
    assert!(
        ledger_json.contains("limited_findings_bound"),
        "generated ledger must propagate the bound marker: {ledger_json}"
    );
    let ledger_path = write_temp_json(&dir, "gap-ledger.json", &ledger_json)?;

    let (_fixture_gate_input, mut gate_input) = fixture_input(GateMode::VisibleOnly)?;
    gate_input.pr_guidance = None;
    gate_input.gap_ledger = Some(ledger_path);
    let report = build_gate_decision_report(&gate_input)?;

    assert_eq!(
        report.status, "config_error",
        "gate must refuse a ledger generated from a bounded run"
    );
    assert_eq!(report.summary.evaluated, 0);
    assert!(
        report
            .config_errors
            .iter()
            .any(|error| error.contains("limited_findings_bound")
                && error.contains("RIPR_CHECK_FINDINGS_BYTES")),
        "refusal must name the bound run state and the budget repair: {:?}",
        report.config_errors
    );

    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_fails_closed_on_limited_partial_scope_gap_ledger() -> Result<(), String> {
    let dir = temp_dir("gate-partial-gap-ledger")?;
    let ledger = write_temp_json(
        &dir,
        "ledger.json",
        r#"{
          "schema_version": "0.1",
          "records": [],
          "run_limitations": [
            {"category": "limited_partial_scope", "run_status": "limited_partial_scope"}
          ]
        }"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::VisibleOnly)?;
    input.pr_guidance = None;
    input.gap_ledger = Some(ledger);

    let report = build_gate_decision_report(&input)?;

    assert_eq!(report.status, "config_error");
    assert!(gate_decision_should_fail(&report));
    assert!(
        report
            .config_errors
            .iter()
            .any(|error| error.contains("limited_partial_scope")),
        "config error must name the partial run state: {:?}",
        report.config_errors
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_fails_closed_on_limited_partial_scope_baseline() -> Result<(), String> {
    let dir = temp_dir("gate-partial-baseline")?;
    let baseline = write_temp_json(
        &dir,
        "baseline.json",
        r#"{
          "schema_version": "0.1",
          "decisions": [],
          "analysis_scope": {"run_status": "limited_partial_scope"}
        }"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::CalibratedGate)?;
    input.baseline = Some(baseline);

    let report = build_gate_decision_report(&input)?;

    assert_eq!(report.status, "config_error");
    assert!(gate_decision_should_fail(&report));
    assert!(
        report
            .config_errors
            .iter()
            .any(|error| error.contains("limited_partial_scope")),
        "config error must name the partial run state: {:?}",
        report.config_errors
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn limited_partial_scope_detection_covers_run_state_vocabulary() {
    let run_status = crate::analysis::PartialDiffScope::RUN_STATUS;
    assert!(discloses_limited_partial_scope(&json!({
        "run_status": run_status
    })));
    assert!(discloses_limited_partial_scope(&json!({
        "analysis_scope": {"run_status": run_status}
    })));
    assert!(discloses_limited_partial_scope(&json!({
        "run_limitations": [{"category": run_status}]
    })));
    assert!(discloses_limited_partial_scope(&json!({
        "run_limitations": [{"run_status": run_status}]
    })));
    assert!(discloses_limited_partial_scope(&json!({
        "language_runs": [{"language": "rust", "status": "partial"}]
    })));
    assert!(!discloses_limited_partial_scope(&json!({
        "schema_version": "0.1",
        "status": "advisory",
        "comments": []
    })));
    assert!(!discloses_limited_partial_scope(&json!({
        "analysis_scope": {"run_status": "diff_scope_oversized"}
    })));
}

#[test]
fn limited_findings_bound_detection_covers_disclosed_position() {
    let run_status = crate::output::json::FINDINGS_BOUND_RUN_STATUS;
    assert!(discloses_limited_findings_bound(&json!({
        "run_limitations": [{"run_status": run_status}]
    })));
    assert!(discloses_limited_findings_bound(&json!({
        "run_limitations": [{"category": run_status}]
    })));
    assert!(!discloses_limited_findings_bound(&json!({
        "schema_version": "0.2",
        "findings": []
    })));
    assert!(!discloses_limited_findings_bound(&json!({
        "run_limitations": [{"run_status": "diff_scope_oversized"}]
    })));
    // The two limited states are independent predicates: a partial-scope
    // disclosure must not trip the findings-bound refusal and vice versa.
    assert!(!discloses_limited_findings_bound(&json!({
        "analysis_scope": {"run_status": "limited_partial_scope"}
    })));
    assert!(!discloses_limited_partial_scope(&json!({
        "run_limitations": [{"run_status": run_status}]
    })));
}

#[test]
fn gate_fails_closed_on_limited_findings_bound_pr_guidance() -> Result<(), String> {
    // #5203: a structurally valid guidance document that discloses a
    // `limited_findings_bound` producer run is a bounded denominator, never
    // a gate input — fail closed like a malformed document.
    let dir = temp_dir("gate-findings-bound-pr-guidance")?;
    let guidance = write_temp_json(
        &dir,
        "comments.json",
        r#"{
          "schema_version": "0.1",
          "tool": "ripr",
          "status": "advisory",
          "comments": [],
          "run_limitations": [
            {
              "category": "limited_findings_bound",
              "run_status": "limited_findings_bound",
              "basis": "check_findings_byte_budget",
              "downstream_consumable": false,
              "message": "rendered 1 of 61 findings within the findings-array byte budget",
              "repair_route": "output/check-findings-budget"
            }
          ]
        }"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::VisibleOnly)?;
    input.pr_guidance = Some(guidance);

    let report = build_gate_decision_report(&input)?;

    assert_eq!(report.status, "config_error");
    assert!(gate_decision_should_fail(&report));
    assert_eq!(
        report.summary.evaluated, 0,
        "a bounded denominator must not be evaluated as a complete input"
    );
    assert!(
        report
            .config_errors
            .iter()
            .any(|error| error.contains("limited_findings_bound")
                && error.contains("RIPR_CHECK_FINDINGS_BYTES")),
        "config error must name the bound run state and the repair: {:?}",
        report.config_errors
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_gap_ledger_and_baseline_refuse_limited_findings_bound() -> Result<(), String> {
    // #5203: the ledger and baseline enforcement points refuse the same
    // vocabulary as the pr-guidance point.
    let dir = temp_dir("gate-findings-bound-consumers")?;
    let envelope = r#"{
      "run_limitations": [
        {
          "category": "limited_findings_bound",
          "run_status": "limited_findings_bound",
          "basis": "check_findings_byte_budget",
          "downstream_consumable": false,
          "message": "rendered 1 of 61 findings within the findings-array byte budget",
          "repair_route": "output/check-findings-budget"
        }
      ]
    }"#;

    let gap_ledger = write_temp_json(&dir, "gap-ledger.json", envelope)?;
    let (_fixture_gap_input, mut gap_input) = fixture_input(GateMode::VisibleOnly)?;
    gap_input.pr_guidance = None;
    gap_input.gap_ledger = Some(gap_ledger);
    let gap_report = build_gate_decision_report(&gap_input)?;
    assert_eq!(gap_report.status, "config_error");
    assert!(
        gap_report
            .config_errors
            .iter()
            .any(|error| error.contains("limited_findings_bound")),
        "ledger refusal must name the bound run state: {:?}",
        gap_report.config_errors
    );

    let baseline = write_temp_json(&dir, "baseline.json", envelope)?;
    let (_fixture_baseline_input, mut baseline_input) = fixture_input(GateMode::BaselineCheck)?;
    baseline_input.baseline = Some(baseline);
    let baseline_report = build_gate_decision_report(&baseline_input)?;
    assert_eq!(baseline_report.status, "config_error");
    assert!(
        baseline_report
            .config_errors
            .iter()
            .any(|error| error.contains("limited_findings_bound")),
        "baseline refusal must name the bound run state: {:?}",
        baseline_report.config_errors
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

/// #10733 repro, end to end at the cheapest level: the exact refusal envelope
/// `render_diff_scope_limited_check_json` emits (exit 2, empty findings,
/// `downstream_consumable: false`) is saved through the gap-ledger report and
/// then read back as the gate's `--gap-ledger` input. The gate must refuse it
/// with a config error naming the typed refusal — not pass on an empty
/// denominator.
#[test]
fn gate_refuses_saved_refusal_ledger_with_named_reason() -> Result<(), String> {
    let dir = temp_dir("gate-saved-refusal-ledger")?;
    let refusal = serde_json::json!({
        "schema_version": "0.2",
        "tool": "ripr",
        "mode": "fast",
        "root": ".",
        "summary": {
            "changed_rust_files": 0,
            "probes": 0,
            "findings": 0,
            "exposed": 0,
            "weakly_exposed": 0,
            "reachable_unrevealed": 0,
            "no_static_path": 0,
            "infection_unknown": 0,
            "propagation_unknown": 0,
            "static_unknown": 0,
            "changed_files_by_language": []
        },
        "findings": [],
        "analysis_scope": {
            "scope": "diff",
            "run_status": "diff_scope_oversized",
            "basis": "rust_diff_scope_budget",
            "downstream_consumable": false,
            "limitation": "diff_scope_oversized",
            "repair_route": "analysis/diff-scope-budget"
        },
        "run_limitations": [
            {
                "category": "diff_scope_oversized",
                "run_status": "diff_scope_oversized",
                "basis": "rust_diff_scope_budget",
                "downstream_consumable": false,
                "message": "diff_scope_oversized: changed Rust exceeds the diff scope budget",
                "repair_route": "analysis/diff-scope-budget"
            }
        ]
    });
    let ledger = crate::output::gap_decision_ledger::build_gap_decision_ledger_report(
        crate::output::gap_decision_ledger::GapDecisionLedgerInput {
            root: ".".to_string(),
            generated_at: "test".to_string(),
            source_kind:
                crate::output::gap_decision_ledger::GapDecisionLedgerSourceKind::CheckOutput,
            records_path: "check.json".to_string(),
            records_json: Ok(refusal.to_string()),
        },
    );
    let rendered = crate::output::gap_decision_ledger::render_gap_decision_ledger_json(&ledger)
        .map_err(|error| format!("render saved refusal ledger: {error}"))?;
    let ledger_path = dir.join("gap-ledger.json");
    fs::write(&ledger_path, rendered)
        .map_err(|error| format!("write saved refusal ledger: {error}"))?;

    let (_fixture_input, mut input) = fixture_input(GateMode::VisibleOnly)?;
    input.pr_guidance = None;
    input.gap_ledger = Some(ledger_path);
    let report = build_gate_decision_report(&input)?;

    assert_eq!(report.status, "config_error");
    assert!(gate_decision_should_fail(&report));
    assert!(
        report
            .config_errors
            .iter()
            .any(|error| error.contains("diff_scope_oversized")
                && error.contains("downstream_consumable")),
        "saved-refusal rejection must name the typed run status and the consumable flag: {:?}",
        report.config_errors
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn producer_refusal_detection_covers_run_state_vocabulary() {
    assert_eq!(
        refusal_run_status(&json!({"run_status": "diff_scope_oversized"})),
        Some("diff_scope_oversized")
    );
    assert_eq!(
        refusal_run_status(&json!({
            "analysis_scope": {"run_status": "repo_scope_oversized"}
        })),
        Some("repo_scope_oversized")
    );
    assert_eq!(
        refusal_run_status(&json!({
            "run_limitations": [{"category": "diff_scope_oversized"}]
        })),
        Some("diff_scope_oversized")
    );
    assert_eq!(
        refusal_run_status(&json!({
            "run_limitations": [{"run_status": "repo_scope_oversized"}]
        })),
        Some("repo_scope_oversized")
    );
    // Refusal is independent from the older limited states: complete, partial
    // and findings-bounded documents are not producer refusals.
    assert_eq!(refusal_run_status(&json!({"run_status": "complete"})), None);
    assert_eq!(
        refusal_run_status(&json!({
            "analysis_scope": {"run_status": "limited_partial_scope"}
        })),
        None
    );
    assert_eq!(
        refusal_run_status(&json!({
            "run_limitations": [{"run_status": "limited_findings_bound"}]
        })),
        None
    );
    // No disclosure at all is not a refusal.
    assert_eq!(
        refusal_run_status(&json!({"schema_version": "0.2", "findings": []})),
        None
    );
}

#[test]
fn non_consumable_record_detection_requires_explicit_false() {
    assert!(discloses_non_consumable_record(&json!({
        "run_limitations": [{"downstream_consumable": false}]
    })));
    assert!(discloses_non_consumable_record(&json!({
        "analysis_scope": {"downstream_consumable": false}
    })));
    // Explicitly consumable or absent members are not refusals; a malformed
    // member does not establish an explicit refusal either.
    assert!(!discloses_non_consumable_record(&json!({
        "run_limitations": [{"downstream_consumable": true}]
    })));
    assert!(!discloses_non_consumable_record(&json!({
        "run_limitations": [{"run_status": "limited_findings_bound"}]
    })));
    assert!(!discloses_non_consumable_record(&json!({
        "run_limitations": [{"downstream_consumable": "false"}]
    })));
    assert!(!discloses_non_consumable_record(&json!({"findings": []})));
}

#[test]
fn refusal_input_error_requires_explicit_consumable_false() -> Result<(), String> {
    // #10733 review repair (RIPR-SPEC-0362 identity): a known refusal status
    // requires an EXPLICIT `downstream_consumable: false` alongside it. A
    // known status without the flag is the healthy complete shape (the
    // producer never writes the member on a complete run) and must be
    // admitted, not refused; the document does not disclose a refusal.
    let path = Path::new("input.json");
    for document in [
        json!({"run_status": "diff_scope_oversized"}),
        json!({"analysis_scope": {"run_status": "repo_scope_oversized"}}),
        json!({
            "run_limitations": [{"category": "diff_scope_oversized", "run_status": "diff_scope_oversized"}]
        }),
        // A malformed flag member does not establish an explicit refusal.
        json!({
            "run_status": "diff_scope_oversized",
            "run_limitations": [{"downstream_consumable": "false"}]
        }),
    ] {
        assert_eq!(
            refusal_input_error(&document, path, "gate input"),
            None,
            "a known refusal status without an explicit false flag is admitted as \
             the healthy complete shape, not refused: {document}"
        );
    }
    // The explicit flag in EITHER position still establishes the refusal and
    // names the typed status.
    for document in [
        json!({
            "run_status": "diff_scope_oversized",
            "run_limitations": [{"downstream_consumable": false}]
        }),
        json!({
            "run_status": "diff_scope_oversized",
            "analysis_scope": {"downstream_consumable": false}
        }),
    ] {
        let error = refusal_input_error(&document, path, "gate input")
            .ok_or_else(|| format!("explicit false flag must establish the refusal: {document}"))?;
        assert!(
            error.contains("diff_scope_oversized"),
            "typed refusal must name the run status: {error}"
        );
    }
    Ok(())
}

#[test]
fn producer_refusal_pairs_message_and_route_from_one_record() -> Result<(), String> {
    // #11161 review: an unrelated earlier limitation must not lend its message
    // to the refusal-bearing record's route.
    let multi = json!({
        "run_limitations": [
            {
                "category": "note",
                "message": "unrelated advisory note",
                "repair_route": "analysis/unrelated"
            },
            {
                "run_status": "diff_scope_oversized",
                "downstream_consumable": false,
                "message": "diff_scope_oversized: analysis was not run.",
                "repair_route": "analysis/diff-scope-budget"
            }
        ]
    });
    let named = producer_refusal(&multi).ok_or_else(|| "refusal must be named".to_string())?;
    assert_eq!(named.message, "diff_scope_oversized: analysis was not run.");
    assert_eq!(named.repair_route, "analysis/diff-scope-budget");
    Ok(())
}

#[test]
fn producer_refusal_names_status_message_and_repair_route() -> Result<(), String> {
    // #11161: the shared refusal reader names the typed run status when the
    // document carries a known one, the producer's own first limitation
    // message, and its repair route. It fires only for an explicit
    // non-consumable record — a complete, absent, or malformed document, or
    // a consumable envelope without an outcome, yields `None` and keeps its
    // downstream generic handling. Literals only (no mutation helpers) so
    // the test stays off the panic-family allowlist.
    let refusal = json!({
        "analysis_scope": {
            "scope": "diff",
            "run_status": "diff_scope_oversized",
            "downstream_consumable": false,
            "repair_route": "analysis/diff-scope-budget"
        },
        "run_limitations": [{
            "category": "diff_scope_oversized",
            "run_status": "diff_scope_oversized",
            "downstream_consumable": false,
            "message": "diff_scope_oversized: 2878 changed Rust lines across 11 Rust files exceed the limit (2000); analysis was not run.",
            "repair_route": "analysis/diff-scope-budget"
        }]
    });
    let named = producer_refusal(&refusal).ok_or_else(|| "refusal must be named".to_string())?;
    assert_eq!(named.status.as_deref(), Some("diff_scope_oversized"));
    assert!(
        named.message.contains("2878 changed Rust lines"),
        "unexpected message: {}",
        named.message
    );
    assert_eq!(named.repair_route, "analysis/diff-scope-budget");
    // An untyped refusal still yields the message and route with no status.
    let untyped = json!({
        "analysis_scope": {
            "scope": "diff",
            "downstream_consumable": false,
            "repair_route": "analysis/diff-scope-budget"
        },
        "run_limitations": [{
            "downstream_consumable": false,
            "message": "diff_scope_oversized: 2878 changed Rust lines across 11 Rust files exceed the limit (2000); analysis was not run.",
            "repair_route": "analysis/diff-scope-budget"
        }]
    });
    let untyped =
        producer_refusal(&untyped).ok_or_else(|| "untyped refusal must be named".to_string())?;
    assert_eq!(untyped.status, None);
    assert!(untyped.message.contains("2878 changed Rust lines"));
    assert_eq!(untyped.repair_route, "analysis/diff-scope-budget");
    // Complete, consumable-without-outcome, malformed-shape, and
    // explicitly-consumable documents all yield `None`.
    assert_eq!(producer_refusal(&json!({"findings": []})), None);
    assert_eq!(
        producer_refusal(&json!({"schema_version": "0.2", "findings": []})),
        None
    );
    assert_eq!(
        producer_refusal(&json!({
            "run_status": "diff_scope_oversized",
            "run_limitations": [{"downstream_consumable": true}]
        })),
        None
    );
    assert_eq!(
        producer_refusal(&json!({
            "run_status": "diff_scope_oversized",
            "run_limitations": [{"downstream_consumable": "false"}]
        })),
        None
    );
    Ok(())
}

#[test]
fn gate_admits_consumable_document_with_known_refusal_status() -> Result<(), String> {
    // #10733 review repair: a document carrying a known refusal run status
    // but NO explicit `downstream_consumable: false` discloses no refusal;
    // the gate must admit it instead of reporting a config_error both
    // surfaces refuse without the document disclosing one.
    let dir = temp_dir("gate-status-without-flag-admitted")?;
    let ledger = write_temp_json(
        &dir,
        "gap-ledger.json",
        r#"{
          "schema_version": "0.1",
          "kind": "gap_decision_ledger",
          "status": "no_records",
          "records": [],
          "run_status": "diff_scope_oversized"
        }"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::Acknowledgeable)?;
    input.pr_guidance = None;
    input.gap_ledger = Some(ledger);
    let report = build_gate_decision_report(&input)?;
    assert_eq!(
        report.status, "pass",
        "a known refusal status without the explicit false flag is the healthy \
         complete shape and must pass, not config_error: {:?}",
        report.config_errors
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_refuses_a_blocked_gap_ledger_and_admits_an_empty_clean_one() -> Result<(), String> {
    // #19575: `reports gap-ledger` writes this `blocked` shape (no records,
    // no refusal marker) when its source cannot be used, then exits 2. The
    // gate must not read it as zero gaps and pass.
    let dir = temp_dir("gate-blocked-gap-ledger")?;
    let blocked = write_temp_json(
        &dir,
        "blocked.json",
        r#"{
          "schema_version": "0.1",
          "tool": "ripr",
          "kind": "gap_decision_ledger",
          "status": "blocked",
          "inputs": {"source_kind": "records", "records": "not-json.txt"},
          "records": []
        }"#,
    )?;
    for mode in [GateMode::Acknowledgeable, GateMode::VisibleOnly] {
        let (_fixture_input, mut input) = fixture_input(mode)?;
        input.pr_guidance = None;
        input.gap_ledger = Some(blocked.clone());
        let report = build_gate_decision_report(&input)?;
        assert_eq!(report.status, "config_error", "{:?}", report.config_errors);
        assert!(
            report
                .config_errors
                .iter()
                .any(|error| error.contains("`blocked` ledger") && error.contains("blocked.json")),
            "the refusal names the blocked ledger: {:?}",
            report.config_errors
        );
    }
    // The same document with the clean empty status is admitted.
    let empty = write_temp_json(
        &dir,
        "empty.json",
        r#"{
          "schema_version": "0.1",
          "tool": "ripr",
          "kind": "gap_decision_ledger",
          "status": "no_records",
          "records": []
        }"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::Acknowledgeable)?;
    input.pr_guidance = None;
    input.gap_ledger = Some(empty);
    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "pass", "{:?}", report.config_errors);
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_gap_ledger_refuses_generic_non_consumable_record() -> Result<(), String> {
    // #10733: a document whose disclosed run_limitations entry is explicitly
    // non-consumable under an unknown typed status is still a refusal, caught
    // by the generic `downstream_consumable: false` check.
    let dir = temp_dir("gate-generic-non-consumable-ledger")?;
    let ledger = write_temp_json(
        &dir,
        "gap-ledger.json",
        r#"{
          "schema_version": "0.1",
          "kind": "gap_decision_ledger",
          "status": "advisory",
          "records": [],
          "run_limitations": [
            {
              "category": "some_future_guard",
              "run_status": "some_future_guard",
              "downstream_consumable": false,
              "repair_route": "analysis/future-guard"
            }
          ]
        }"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::VisibleOnly)?;
    input.pr_guidance = None;
    input.gap_ledger = Some(ledger);
    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "config_error");
    assert!(
        report
            .config_errors
            .iter()
            .any(|error| error.contains("downstream_consumable: false")),
        "generic non-consumable refusal must name the consumable flag: {:?}",
        report.config_errors
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_baseline_refuses_producer_refusal_envelope() -> Result<(), String> {
    // #10733: the baseline reader applies the same shared refusal admission
    // as the gap-ledger reader.
    let dir = temp_dir("gate-refusal-baseline")?;
    let baseline = write_temp_json(
        &dir,
        "baseline.json",
        r#"{
          "run_limitations": [
            {
              "category": "diff_scope_oversized",
              "run_status": "diff_scope_oversized",
              "basis": "rust_diff_scope_budget",
              "downstream_consumable": false,
              "repair_route": "analysis/diff-scope-budget"
            }
          ]
        }"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::BaselineCheck)?;
    input.baseline = Some(baseline);
    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "config_error");
    assert!(
        report
            .config_errors
            .iter()
            .any(|error| error.contains("diff_scope_oversized")),
        "baseline refusal must name the typed run status: {:?}",
        report.config_errors
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_pr_guidance_refuses_producer_refusal_run() -> Result<(), String> {
    // #10733: a review-comments-shaped document that discloses a producer
    // refusal run is refused at the pr-guidance position with the same named
    // reason, rather than passing on its (empty) comment set.
    let dir = temp_dir("gate-refusal-pr-guidance")?;
    let guidance = write_temp_json(
        &dir,
        "comments.json",
        r#"{
          "schema_version": "0.1",
          "tool": "ripr",
          "status": "advisory",
          "comments": [],
          "run_limitations": [
            {
              "category": "repo_scope_oversized",
              "run_status": "repo_scope_oversized",
              "basis": "rust_repo_scope_budget",
              "downstream_consumable": false,
              "repair_route": "analysis/repo-scope-budget"
            }
          ]
        }"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::VisibleOnly)?;
    input.pr_guidance = Some(guidance);
    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "config_error");
    assert!(
        report
            .config_errors
            .iter()
            .any(|error| error.contains("repo_scope_oversized")),
        "pr-guidance refusal must name the typed run status: {:?}",
        report.config_errors
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_refusal_admission_keeps_complete_and_advisory_controls() -> Result<(), String> {
    // #10733 positive controls: a saved ledger from a complete zero-finding
    // run still passes, and a saved ledger from an advisory-churn run still
    // evaluates its records — refusal admission must not widen to healthy
    // envelopes.
    let dir = temp_dir("gate-refusal-positive-controls")?;

    let zero_ledger = crate::output::gap_decision_ledger::build_gap_decision_ledger_report(
        crate::output::gap_decision_ledger::GapDecisionLedgerInput {
            root: ".".to_string(),
            generated_at: "test".to_string(),
            source_kind:
                crate::output::gap_decision_ledger::GapDecisionLedgerSourceKind::CheckOutput,
            records_path: "check.json".to_string(),
            records_json: Ok(json!({
                "schema_version": "0.2",
                "tool": "ripr",
                "mode": "fast",
                "root": ".",
                "summary": {"findings": 0},
                "findings": []
            })
            .to_string()),
        },
    );
    let zero_json =
        crate::output::gap_decision_ledger::render_gap_decision_ledger_json(&zero_ledger)?;
    let zero_parsed: serde_json::Value =
        serde_json::from_str(&zero_json).map_err(|error| format!("parse zero ledger: {error}"))?;
    assert_eq!(zero_parsed["status"], "no_records");
    let zero_path = dir.join("zero-ledger.json");
    fs::write(&zero_path, zero_json).map_err(|error| format!("write zero ledger: {error}"))?;
    let (_zero_fixture, mut zero_input) = fixture_input(GateMode::Acknowledgeable)?;
    zero_input.pr_guidance = None;
    zero_input.gap_ledger = Some(zero_path);
    let zero_report = build_gate_decision_report(&zero_input)?;
    assert_eq!(
        zero_report.status, "pass",
        "complete zero-finding ledger must still pass: {:?}",
        zero_report.config_errors
    );

    let advisory_ledger = crate::output::gap_decision_ledger::build_gap_decision_ledger_report(
        crate::output::gap_decision_ledger::GapDecisionLedgerInput {
            root: ".".to_string(),
            generated_at: "test".to_string(),
            source_kind: crate::output::gap_decision_ledger::GapDecisionLedgerSourceKind::Records,
            records_path: "records.json".to_string(),
            records_json: Ok(json!({
                "records": [
                    {
                        "gap_id": "gap:advisory-churn",
                        "source_currentness": "candidate_current",
                        "canonical_gap_id": "gap:advisory-churn",
                        "kind": "MissingBoundaryAssertion",
                        "language": "typescript",
                        "language_status": "preview",
                        "scope": "pr_local",
                        "evidence_class": "predicate_boundary",
                        "gap_state": "actionable",
                        "policy_state": "new"
                    }
                ]
            })
            .to_string()),
        },
    );
    let advisory_json =
        crate::output::gap_decision_ledger::render_gap_decision_ledger_json(&advisory_ledger)?;
    let advisory_parsed: serde_json::Value = serde_json::from_str(&advisory_json)
        .map_err(|error| format!("parse advisory ledger: {error}"))?;
    assert_eq!(advisory_parsed["status"], "advisory");
    let advisory_path = dir.join("advisory-ledger.json");
    fs::write(&advisory_path, advisory_json)
        .map_err(|error| format!("write advisory ledger: {error}"))?;
    let (_advisory_fixture, mut advisory_input) = fixture_input(GateMode::Acknowledgeable)?;
    advisory_input.pr_guidance = None;
    advisory_input.gap_ledger = Some(advisory_path);
    let advisory_report = build_gate_decision_report(&advisory_input)?;
    assert_ne!(
        advisory_report.status, "config_error",
        "advisory-churn ledger must not be refused: {:?}",
        advisory_report.config_errors
    );
    assert!(
        advisory_report.summary.evaluated >= 1,
        "advisory-churn ledger records must still be evaluated: {:?}",
        advisory_report.summary
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn incomplete_analysis_outcome_detection_covers_typed_envelope() {
    assert!(discloses_incomplete_analysis_outcome(&json!({
        "analysis_outcome": {
            "analysis_complete": false,
            "outcome": {"kind": "unsupported_input"}
        }
    })));
    assert!(!discloses_incomplete_analysis_outcome(&json!({
        "analysis_outcome": {
            "analysis_complete": true,
            "outcome": {"kind": "complete"}
        }
    })));
    assert!(!discloses_incomplete_analysis_outcome(&json!({
        "run_status": "complete"
    })));
}

/// #9010: `document_complete: false` is the only-when-bounded disclosure inside
/// `analysis_outcome`; `analysis_complete` keeps the analysis verdict.
#[test]
fn bounded_analysis_document_is_incomplete_but_unbounded_control_is_not() {
    let bounded = json!({
        "analysis_outcome": {
            "analysis_complete": true,
            "document_complete": false,
            "findings_rendered": 1,
            "findings_total": 3,
            "outcome": {"kind": "complete_with_findings"}
        }
    });
    assert!(discloses_incomplete_analysis_outcome(&bounded));
    assert_eq!(
        incomplete_analysis_outcome_kind(&bounded),
        "findings_document_bounded"
    );
    let unbounded = json!({
        "analysis_outcome": {
            "analysis_complete": true,
            "outcome": {"kind": "complete_with_findings"}
        }
    });
    assert!(!discloses_incomplete_analysis_outcome(&unbounded));
    // A corrupt (non-boolean) member fails closed instead of reading complete.
    assert!(discloses_incomplete_analysis_outcome(&json!({
        "analysis_outcome": {"analysis_complete": true, "document_complete": "false"}
    })));
    assert!(!discloses_incomplete_analysis_outcome(&json!({
        "analysis_outcome": {"analysis_complete": true, "document_complete": true}
    })));
}

#[test]
fn gate_pr_guidance_refusal_names_findings_document_bounded_kind() -> Result<(), String> {
    // #9010: a bounded PR-guidance input without run_limitations is refused by
    // the shared predicate and labelled with the bounded kind, not the
    // producer's `complete_with_findings` outcome kind.
    let dir = temp_dir("gate-bounded-pr-guidance-kind")?;
    let guidance = write_temp_json(
        &dir,
        "comments.json",
        r#"{
          "schema_version": "0.1",
          "tool": "ripr",
          "status": "advisory",
          "comments": [],
          "analysis_outcome": {
            "analysis_complete": true,
            "document_complete": false,
            "findings_rendered": 1,
            "findings_total": 3,
            "outcome": {"kind": "complete_with_findings"}
          }
        }"#,
    )?;
    let (_fixture, mut input) = fixture_input(GateMode::VisibleOnly)?;
    input.pr_guidance = Some(guidance);
    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "config_error");
    assert!(
        report
            .config_errors
            .iter()
            .any(|error| error.contains("(findings_document_bounded)")
                && !error.contains("complete_with_findings")),
        "{:?}",
        report.config_errors
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_inputs_refuse_bounded_analysis_document_without_run_limitations() -> Result<(), String> {
    let dir = temp_dir("gate-bounded-document-outcome")?;
    // Deliberately omits `run_limitations[]`: only the analysis_outcome
    // disclosure is present, so the shared predicate is the sole refusal.
    let bounded = r#"{
      "findings": [],
      "analysis_outcome": {
        "analysis_complete": true,
        "document_complete": false,
        "findings_rendered": 1,
        "findings_total": 3,
        "outcome": {"kind": "complete_with_findings"}
      }
    }"#;
    let control = r#"{
      "findings": [],
      "analysis_outcome": {
        "analysis_complete": true,
        "outcome": {"kind": "complete_with_findings"}
      }
    }"#;

    for (name, document, refused) in [("bounded", bounded, true), ("control", control, false)] {
        let ledger = write_temp_json(&dir, &format!("ledger-{name}.json"), document)?;
        let (_gap_fixture, mut gap_input) = fixture_input(GateMode::VisibleOnly)?;
        gap_input.pr_guidance = None;
        gap_input.gap_ledger = Some(ledger);
        let gap_report = build_gate_decision_report(&gap_input)?;
        let gap_refused = gap_report
            .config_errors
            .iter()
            .any(|error| error.contains("findings_document_bounded"));
        assert_eq!(
            gap_refused, refused,
            "gap-ledger {name}: {:?}",
            gap_report.config_errors
        );

        let baseline = write_temp_json(&dir, &format!("baseline-{name}.json"), document)?;
        let (_base_fixture, mut base_input) = fixture_input(GateMode::CalibratedGate)?;
        base_input.pr_guidance = None;
        base_input.baseline = Some(baseline);
        let base_report = build_gate_decision_report(&base_input)?;
        let base_refused = base_report
            .config_errors
            .iter()
            .any(|error| error.contains("findings_document_bounded"));
        assert_eq!(
            base_refused, refused,
            "baseline {name}: {:?}",
            base_report.config_errors
        );
        if refused {
            assert_eq!(gap_report.status, "config_error");
            assert_eq!(base_report.status, "config_error");
        }
    }

    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_calibrated_mode_blocks_new_supported_candidate() -> Result<(), String> {
    let dir = temp_dir("gate-calibrated")?;
    let baseline = dir.join("baseline.json");
    fs::write(&baseline, r#"{"schema_version":"0.1","decisions":[]}"#)
        .map_err(|err| format!("write baseline failed: {err}"))?;
    let (_fixture_input, mut input) = fixture_input(GateMode::CalibratedGate)?;
    input.baseline = Some(baseline);
    input.recommendation_calibration = Some(PathBuf::from(
        "fixtures/boundary_gap/expected/recommendation-calibration/recommendation-calibration.json",
    ));
    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "blocked");
    assert_eq!(report.summary.blocking, 1);
    assert_eq!(
        report.decisions[0]
            .evidence
            .recommendation_calibration
            .confidence_effect,
        "supports_static_gap"
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

// -- #4724 regression: a baseline must be a recognized baseline shape --

#[test]
fn given_baseline_of_unrecognized_kind_when_gate_evaluated_then_config_error() -> Result<(), String>
{
    let cases = [
        ("empty-object.json", "{}", "no identity array found"),
        ("array.json", "[]", "expected a JSON object"),
        (
            "other-kind.json",
            r#"{"schema_version":"0.1","kind":"gap_ledger","entries":[]}"#,
            "field `kind` is \"gap_ledger\"",
        ),
        (
            "kind-without-entries.json",
            r#"{"schema_version":"0.1","kind":"gate_baseline"}"#,
            "requires an `entries` array",
        ),
        (
            "no-identity-array.json",
            r#"{"schema_version":"0.1","records":[{"seam_id":"8f7fa8644fd12280"}]}"#,
            "no identity array found",
        ),
    ];
    for mode in [GateMode::BaselineCheck, GateMode::CalibratedGate] {
        for (name, contents, expected_defect) in cases {
            let dir = temp_dir("gate-baseline-kind")?;
            let baseline = write_temp_json(&dir, name, contents)?;
            let (_fixture_input, mut input) = fixture_input(mode)?;
            input.baseline = Some(baseline);
            let report = build_gate_decision_report(&input)?;
            assert_eq!(
                report.status,
                "config_error",
                "{} {name}: an unrecognized baseline must be config_error, got {:?}",
                mode.as_str(),
                report.status,
            );
            assert!(
                report.config_errors.iter().any(|error| error.contains(name)
                    && error.contains("is not a recognized gate baseline")
                    && error.contains(expected_defect)),
                "{} {name}: config_errors must name `{expected_defect}`, got {:?}",
                mode.as_str(),
                report.config_errors,
            );
            ignore_remove_dir_all(dir);
        }
    }

    // Documented compatibility shapes stay accepted (docs/CI.md): a
    // `gate_baseline` ledger, a hand-built `decisions` baseline, and a
    // review-comments document whose ids are indexed.
    for (name, contents) in [
        (
            "ledger.json",
            r#"{"schema_version":"0.1","kind":"gate_baseline","entries":[]}"#,
        ),
        (
            "decisions.json",
            r#"{"schema_version":"0.1","decisions":[]}"#,
        ),
        (
            "comments.json",
            r#"{"schema_version":"0.1","tool":"ripr","status":"advisory","comments":[]}"#,
        ),
    ] {
        let dir = temp_dir("gate-baseline-kind-ok")?;
        let baseline = write_temp_json(&dir, name, contents)?;
        let (_fixture_input, mut input) = fixture_input(GateMode::BaselineCheck)?;
        input.baseline = Some(baseline);
        let report = build_gate_decision_report(&input)?;
        assert!(
            report.config_errors.is_empty(),
            "{name}: a recognized baseline shape must not be a config error, got {:?}",
            report.config_errors,
        );
        ignore_remove_dir_all(dir);
    }
    Ok(())
}

#[test]
fn given_baseline_with_foreign_schema_or_root_when_gate_evaluated_then_config_error()
-> Result<(), String> {
    // #9301 F3: the gate shares `baseline diff`'s schema/root contract.
    let (_fixture, probe) = fixture_input(GateMode::BaselineCheck)?;
    let own_root = display_path(&probe.root).replace('\\', "/");
    let foreign = [
        (
            "schema-99.json",
            r#"{"schema_version":"99.0","kind":"gate_baseline","entries":[]}"#.to_string(),
            "unsupported schema_version",
        ),
        (
            "root-top.json",
            r#"{"schema_version":"0.1","kind":"gate_baseline","root":"/elsewhere/other","entries":[]}"#
                .to_string(),
            "different repository",
        ),
        (
            "root-decisions.json",
            r#"{"schema_version":"0.1","decisions":[{"root":"/elsewhere/other","seam_id":"a"}]}"#
                .to_string(),
            "different repository",
        ),
        (
            "root-comments.json",
            r#"{"schema_version":"0.1","comments":[{"root":"/elsewhere/other","id":"a"}]}"#
                .to_string(),
            "different repository",
        ),
        (
            "root-summary.json",
            r#"{"schema_version":"0.1","summary_only":[{"root":"/elsewhere/other","id":"a"}]}"#
                .to_string(),
            "different repository",
        ),
        (
            "root-suppressed.json",
            r#"{"schema_version":"0.1","suppressed":[{"root":"/elsewhere/other","id":"a"}]}"#
                .to_string(),
            "different repository",
        ),
        (
            "root-numeric.json",
            r#"{"schema_version":"0.1","kind":"gate_baseline","root":7,"entries":[]}"#.to_string(),
            "different repository",
        ),
        (
            "root-entry.json",
            r#"{"schema_version":"0.1","kind":"gate_baseline","entries":[{"root":"/elsewhere/other","canonical_gap_id":"a"}]}"#
                .to_string(),
            "different repository",
        ),
    ];
    for (name, contents, expected) in foreign {
        let dir = temp_dir("gate-baseline-foreign")?;
        let baseline = write_temp_json(&dir, name, &contents)?;
        let (_f, mut input) = fixture_input(GateMode::BaselineCheck)?;
        input.baseline = Some(baseline);
        let report = build_gate_decision_report(&input)?;
        assert_eq!(report.status, "config_error", "{name}");
        assert!(
            report.config_errors.iter().any(|e| e.contains(expected)),
            "{name}: {:?}",
            report.config_errors
        );
        ignore_remove_dir_all(dir);
    }
    // Positive controls: own/unknown roots and absent schema stay accepted AND
    // the baseline is actually loaded (the fixture seam is honored as baselined).
    let seam = r#""identity":{"seam_id":"8f7fa8644fd12280","source_id":"ripr-review-8f7fa8644fd12280","id":"ripr-gate-8f7fa8644fd12280","dedupe_key":null,"fallback":"src/pricing.rs:88:weakly_gripped"}"#;
    let with_slash = format!("{own_root}/");
    let spellings: Vec<(&str, String)> = vec![
        ("own", format!("{own_root:?}")),
        ("own-trailing-slash", format!("{with_slash:?}")),
        ("dot", "\".\"".to_string()),
        ("dot-slash", "\"./\"".to_string()),
        ("relative", "\"crates/other\"".to_string()),
        ("blank", "\"\"".to_string()),
        ("null", "null".to_string()),
    ];
    for (label, root) in spellings {
        for shape in ["entries", "decisions"] {
            let item = if shape == "entries" {
                format!(r#"{{"root":{root},{seam}}}"#)
            } else {
                format!(r#"{{"root":{root},"seam_id":"8f7fa8644fd12280"}}"#)
            };
            let contents =
                format!(r#"{{"schema_version":"0.1","root":{root},"{shape}":[{item}]}}"#);
            let dir = temp_dir("gate-baseline-own-root")?;
            let baseline = write_temp_json(&dir, "own.json", &contents)?;
            let (_f, mut input) = fixture_input(GateMode::BaselineCheck)?;
            input.baseline = Some(baseline);
            let report = build_gate_decision_report(&input)?;
            assert!(
                report.config_errors.is_empty(),
                "{label}/{shape}: {:?}",
                report.config_errors
            );
            assert_eq!(report.summary.advisory, 1, "{label}/{shape}");
            assert!(
                report.decisions[0]
                    .gate_reason
                    .contains("explicit baseline"),
                "{label}/{shape}: baseline must be honored"
            );
            ignore_remove_dir_all(dir);
        }
    }
    // Absent schema_version and absent root stay accepted (compat window).
    let dir = temp_dir("gate-baseline-absent")?;
    let baseline = write_temp_json(
        &dir,
        "absent.json",
        r#"{"decisions":[{"seam_id":"8f7fa8644fd12280"}]}"#,
    )?;
    let (_f, mut input) = fixture_input(GateMode::BaselineCheck)?;
    input.baseline = Some(baseline);
    let report = build_gate_decision_report(&input)?;
    assert!(
        report.config_errors.is_empty(),
        "{:?}",
        report.config_errors
    );
    assert!(
        report.decisions[0]
            .gate_reason
            .contains("explicit baseline")
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn relative_gate_root_accepts_and_honors_absolute_recorded_root() -> Result<(), String> {
    // The realistic `--root .` CI case: the gate root is relative, so an
    // absolute recorded root is unknown, not positively foreign (#9301).
    let contents = r#"{"schema_version":"0.1","root":"/elsewhere/other","decisions":[{"root":"/elsewhere/other","seam_id":"8f7fa8644fd12280"}]}"#;
    let dir = temp_dir("gate-baseline-relative-root")?;
    let baseline = write_temp_json(&dir, "abs.json", contents)?;
    let (fixture, mut input) = fixture_input(GateMode::BaselineCheck)?;
    // Relative inputs resolve against the gate root, so pin the guidance
    // input to the hermetic copy while the root itself stays the relative `.`.
    input.pr_guidance = input
        .pr_guidance
        .take()
        .map(|relative| fixture.path().join(relative));
    input.root = PathBuf::from(".");
    input.baseline = Some(baseline);
    let report = build_gate_decision_report(&input)?;
    assert!(
        report.config_errors.is_empty(),
        "{:?}",
        report.config_errors
    );
    assert!(
        report.decisions[0]
            .gate_reason
            .contains("explicit baseline"),
        "baseline must be honored"
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn rootless_gate_decision_baseline_create_round_trips_through_gate_evaluate() -> Result<(), String>
{
    // Real production path: `baseline create` writes `"root": null` for a
    // rootless gate decision; the gate must accept that baseline (#9301).
    let decision = r#"{"schema_version":"0.1","mode":"visible-only","decisions":[{
      "decision":"advisory","id":"ripr-gate-old","seam_id":"old","source_id":"ripr-review-old",
      "static_class":"weakly_gripped","placement":{"path":"src/old.rs","line":7},
      "evidence_record":{"canonical_gap_id":"pricing::discount::threshold_equality"},
      "evidence":{"missing_discriminator":"amount == threshold"}}]}"#;
    let report = crate::output::baseline::baseline_create_report_from_gate_decision_json(
        "gate.json",
        "unix_ms:1",
        decision,
    )?;
    let rendered = crate::output::baseline::render_baseline_create_json(&report)?;
    let parsed: Value = serde_json::from_str(&rendered).map_err(|e| e.to_string())?;
    assert!(
        parsed["root"].is_null(),
        "premise: created baseline carries root null"
    );
    let dir = temp_dir("gate-baseline-roundtrip")?;
    let baseline = write_temp_json(&dir, "created.json", &rendered)?;
    let (_f, mut input) = fixture_input(GateMode::BaselineCheck)?;
    input.baseline = Some(baseline);
    let report = build_gate_decision_report(&input)?;
    assert!(
        report.config_errors.is_empty(),
        "{:?}",
        report.config_errors
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_calibrated_mode_uses_imported_mutation_support() -> Result<(), String> {
    let dir = temp_dir("gate-mutation-calibrated")?;
    let baseline = dir.join("baseline.json");
    let mutation = dir.join("mutation-calibration.json");
    fs::write(&baseline, r#"{"schema_version":"0.1","decisions":[]}"#)
        .map_err(|err| format!("write baseline failed: {err}"))?;
    fs::write(
        &mutation,
        r#"{
              "schema_version": "0.1",
              "summary": {"matched_total": 1},
              "matches": [
                {
                  "join_method": "seam_id",
                  "runtime": {
                    "seam_id": "8f7fa8644fd12280",
                    "runtime_outcome": "missed"
                  },
                  "static": {
                    "seam_id": "8f7fa8644fd12280"
                  }
                }
              ],
              "ambiguous_file_line_matches": []
            }"#,
    )
    .map_err(|err| format!("write mutation calibration failed: {err}"))?;
    let (_fixture_input, mut input) = fixture_input(GateMode::CalibratedGate)?;
    input.baseline = Some(baseline);
    let bytes = fs::read(&mutation).map_err(|err| err.to_string())?;
    input.mutation_calibration = Some(mutation.clone());
    let report = build_gate_decision_report(&input)?;
    assert_eq!(
        report.subject.inputs["mutation_calibration"].content_hash,
        Some(format!("sha256:{:x}", Sha256::digest(&bytes)))
    );
    assert_eq!(report.status, "blocked");
    assert_eq!(report.summary.blocking, 1);
    assert_eq!(
        report.decisions[0]
            .evidence
            .mutation_calibration
            .confidence_effect,
        "supports_static_gap"
    );
    assert!(
        report.decisions[0]
            .gate_reason
            .contains("imported mutation calibration")
    );

    // Keep the matching record, remove only the required totals container.
    let mut wrong: Value = serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
    wrong
        .as_object_mut()
        .ok_or("expected object")?
        .remove("summary");
    fs::write(mutation, wrong.to_string()).map_err(|err| err.to_string())?;
    let refused = build_gate_decision_report(&input)?;
    assert_eq!(refused.status, "advisory");
    assert!(!refused.decisions[0].evidence.mutation_calibration.available);
    assert_eq!(
        refused.subject.inputs["mutation_calibration"].content_hash,
        None
    );
    assert!(refused.warnings.iter().any(
        |warning| warning.contains("optional mutation_calibration")
            && warning.contains("is unavailable")
            && warning.contains("has no metrics object")
    ));
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_labels_json_acknowledges_candidate() -> Result<(), String> {
    let dir = temp_dir("gate-labels-json")?;
    let labels = dir.join("labels.json");
    fs::write(&labels, r#"{"labels":["ripr-waive"]}"#)
        .map_err(|err| format!("write labels failed: {err}"))?;
    let (_fixture_input, mut input) = fixture_input(GateMode::Acknowledgeable)?;
    input.labels_json = Some(labels);
    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "acknowledged");
    assert_eq!(report.inputs.labels, vec!["ripr-waive".to_string()]);
    ignore_remove_dir_all(dir);
    Ok(())
}

/// #21198: `gh pr view --json labels` and the GitHub REST pull request object
/// list labels as objects with a `name`. Those used to load as no labels with
/// no warning, so a waived pull request blocked for a label the file held.
#[test]
fn gate_labels_json_reads_github_label_objects() -> Result<(), String> {
    for document in [
        r#"[{"name":"ripr-waive"}]"#,
        r#"{"labels":[{"id":7,"name":"ripr-waive","color":"ededed"}]}"#,
        r#"["other",{"name":"ripr-waive"}]"#,
    ] {
        let dir = temp_dir("gate-labels-json-objects")?;
        let labels = dir.join("labels.json");
        fs::write(&labels, document).map_err(|err| format!("write labels failed: {err}"))?;
        let (_fixture_input, mut input) = fixture_input(GateMode::Acknowledgeable)?;
        input.labels_json = Some(labels);
        let report = build_gate_decision_report(&input)?;
        assert_eq!(report.status, "acknowledged", "{document}");
        assert!(
            report.inputs.labels.contains(&"ripr-waive".to_string()),
            "{document}: {:?}",
            report.inputs.labels
        );
        assert!(
            !report
                .warnings
                .iter()
                .any(|warning| warning.contains("labels_json")),
            "{document}: {:?}",
            report.warnings
        );
        ignore_remove_dir_all(dir);
    }
    Ok(())
}

/// #21198: a labels document in a shape the gate does not read still blocks
/// (no label is invented), and the decision says the file was not read as
/// labels instead of only naming the "missing" label.
#[test]
fn gate_labels_json_warns_about_entries_it_cannot_read() -> Result<(), String> {
    for (document, needle) in [
        (
            r#"{"labels":"ripr-waive"}"#,
            "is neither a JSON array of labels",
        ),
        (r#"{}"#, "is neither a JSON array of labels"),
        (r#""ripr-waive""#, "is neither a JSON array of labels"),
        (r#"[null,5]"#, "that entry was ignored"),
        (r#"[{"label":"ripr-waive"}]"#, "that entry was ignored"),
        (r#"{"labels":[{"name":7}]}"#, "that entry was ignored"),
    ] {
        let dir = temp_dir("gate-labels-json-unread")?;
        let labels = dir.join("labels.json");
        fs::write(&labels, document).map_err(|err| format!("write labels failed: {err}"))?;
        let (_fixture_input, mut input) = fixture_input(GateMode::Acknowledgeable)?;
        input.labels_json = Some(labels);
        let report = build_gate_decision_report(&input)?;
        assert_eq!(report.status, "blocked", "{document}");
        assert!(report.inputs.labels.is_empty(), "{document}");
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| warning.contains("optional labels_json") && warning.contains(needle)),
            "{document}: {:?}",
            report.warnings
        );
        ignore_remove_dir_all(dir);
    }
    Ok(())
}

#[test]
fn gate_baseline_check_keeps_existing_candidate_advisory() -> Result<(), String> {
    let dir = temp_dir("gate-baseline-existing")?;
    let baseline = dir.join("baseline.json");
    fs::write(
        &baseline,
        r#"{
              "schema_version": "0.1",
              "decisions": [
                {"seam_id": "8f7fa8644fd12280", "source_id": "ripr-review-8f7fa8644fd12280"}
              ]
            }"#,
    )
    .map_err(|err| format!("write baseline failed: {err}"))?;
    let (_fixture_input, mut input) = fixture_input(GateMode::BaselineCheck)?;
    input.baseline = Some(baseline);
    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "advisory");
    assert_eq!(report.summary.blocking, 0);
    assert_eq!(report.summary.advisory, 1);
    assert!(
        report.decisions[0]
            .gate_reason
            .contains("explicit baseline")
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_baseline_check_reads_baseline_ledger_entries() -> Result<(), String> {
    let dir = temp_dir("gate-baseline-ledger-entry")?;
    let baseline = dir.join("baseline.json");
    fs::write(
        &baseline,
        r#"{
              "schema_version": "0.1",
              "kind": "gate_baseline",
              "entries": [
                {
                  "identity": {
                    "seam_id": "8f7fa8644fd12280",
                    "source_id": "ripr-review-8f7fa8644fd12280",
                    "id": "ripr-gate-8f7fa8644fd12280",
                    "dedupe_key": null,
                    "fallback": "src/pricing.rs:88:weakly_gripped"
                  }
                }
              ]
            }"#,
    )
    .map_err(|err| format!("write baseline failed: {err}"))?;
    let (_fixture_input, mut input) = fixture_input(GateMode::BaselineCheck)?;
    input.baseline = Some(baseline);
    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "advisory");
    assert_eq!(report.summary.blocking, 0);
    assert_eq!(report.summary.advisory, 1);
    assert!(
        report.decisions[0]
            .gate_reason
            .contains("explicit baseline")
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_baseline_check_matches_canonical_gap_id_from_evidence_record() -> Result<(), String> {
    let dir = temp_dir("gate-baseline-canonical")?;
    let baseline = write_temp_json(
        &dir,
        "baseline.json",
        r#"{
              "schema_version": "0.1",
              "kind": "gate_baseline",
              "entries": [
                {
                  "identity": {
                    "canonical_gap_id": "pricing::discount::threshold_equality",
                    "seam_id": "old-seam",
                    "source_id": "old-review-id",
                    "fallback": "src/pricing.rs:88:weakly_gripped"
                  }
                }
              ]
            }"#,
    )?;
    let guidance = write_temp_json(
        &dir,
        "comments.json",
        r#"{
              "schema_version": "0.1",
              "tool": "ripr",
              "status": "advisory",
              "summary": {"unchanged_tests": true},
              "comments": [
                {
                  "id": "ripr-review-new-line",
                  "seam_id": "new-seam",
                  "gap_state": "actionable",
                  "grip_class": "weakly_gripped",
                  "severity": "warning",
                  "owner": "pricing::discounted_total",
                  "seam": {
                    "expression": "amount >= discount_threshold",
                    "file": "src/pricing.rs",
                    "line": 144
                  },
                  "missing_discriminator": "amount == discount_threshold",
                  "placement": {"path": "src/pricing.rs", "line": 144},
                  "suggested_test": {
                    "candidate_values": ["amount == discount_threshold"],
                    "near_test": "above_threshold_gets_discount",
                    "related_test": {
                      "name": "above_threshold_gets_discount",
                      "file": "tests/pricing.rs",
                      "line": 12
                    }
                  },
                  "llm_guidance": {
                    "command": "ripr agent brief --root . --seam-id new-seam --json",
                    "prompt": "Add the equality-boundary discriminator next to the related test.",
                    "verify_command": "cargo test -p pricing above_threshold_gets_discount"
                  },
                  "receipt_command": "ripr receipt write --gap pricing::discount::threshold_equality",
                  "evidence_record": {
                    "canonical_gap_id": "pricing::discount::threshold_equality"
                  }
                }
              ],
              "summary_only": [],
              "suppressed": []
            }"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::BaselineCheck)?;
    input.pr_guidance = Some(guidance);
    input.baseline = Some(baseline);

    let report = build_gate_decision_report(&input)?;
    let rendered = render_gate_decision_json(&report)?;
    let value: Value = serde_json::from_str(&rendered)
        .map_err(|err| format!("gate decision JSON should parse: {err}"))?;

    assert_eq!(report.status, "advisory");
    assert_eq!(report.summary.blocking, 0);
    assert_eq!(report.summary.advisory, 1);
    assert_eq!(
        report.decisions[0].policy.baseline_identity.as_deref(),
        Some("pricing::discount::threshold_equality")
    );
    assert_eq!(
        value["decisions"][0]["canonical_gap_id"],
        "pricing::discount::threshold_equality"
    );
    assert_eq!(
        value["decisions"][0]["policy"]["baseline_identity"],
        "pricing::discount::threshold_equality"
    );
    assert!(
        report.decisions[0]
            .gate_reason
            .contains("explicit baseline")
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_baseline_fallback_only_match_discloses_warning_and_match_kind() -> Result<(), String> {
    let dir = temp_dir("gate-baseline-fallback-only")?;
    let baseline = write_temp_json(
        &dir,
        "baseline.json",
        r#"{
              "schema_version": "0.1",
              "kind": "gate_baseline",
              "entries": [
                {
                  "identity": {
                    "fallback": "src/pricing.rs:88:weakly_gripped"
                  }
                }
              ]
            }"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::BaselineCheck)?;
    input.baseline = Some(baseline);

    let report = build_gate_decision_report(&input)?;
    let rendered = render_gate_decision_json(&report)?;
    let value: Value = serde_json::from_str(&rendered)
        .map_err(|err| format!("gate decision JSON should parse: {err}"))?;
    let markdown = render_gate_decision_markdown(&report);

    // Disclose-first (issue #1934): the fallback-only match still suppresses
    // blocking during the compatibility window, but it cannot stay silent.
    assert_eq!(report.status, "advisory");
    assert_eq!(report.summary.blocking, 0);
    assert!(!report.decisions[0].is_baseline_new);
    assert_eq!(
        report.decisions[0].baseline_match_kind.as_deref(),
        Some("legacy_path_line_class")
    );
    assert_eq!(
        value["decisions"][0]["baseline_match_kind"],
        "legacy_path_line_class"
    );
    let warning = report
        .warnings
        .iter()
        .find(|warning| {
            warning.contains("matched baseline evidence by fallback path/line/static_class")
        })
        .ok_or_else(|| {
            format!(
                "expected a fallback-match disclosure warning, got {:?}",
                report.warnings
            )
        })?;
    assert!(
        warning.contains("ripr-review-8f7fa8644fd12280"),
        "warning must name the candidate, got {warning:?}"
    );
    assert!(
        warning.contains("src/pricing.rs:88:weakly_gripped"),
        "warning must name the matched legacy identity, got {warning:?}"
    );
    assert!(
        markdown.contains("matched baseline evidence by fallback path/line/static_class"),
        "fallback disclosure must be visible in human output"
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

/// #21195: `baseline diff` counted these entries as invalid; the gate said
/// nothing about them.
#[test]
fn gate_baseline_entries_that_name_no_gap_are_warned_about() -> Result<(), String> {
    let dir = temp_dir("gate-baseline-nameless-entries")?;
    for (extra, expected) in [
        (r#""junk", 1, null, {"note": "x"},"#, Some("4 of its")),
        ("", None),
    ] {
        let baseline = write_temp_json(
            &dir,
            "baseline.json",
            &format!(
                r#"{{"schema_version": "0.1", "kind": "gate_baseline", "entries": [{extra}
                  {{"identity": {{"fallback": "src/pricing.rs:88:weakly_gripped"}}}}]}}"#
            ),
        )?;
        let (_fixture_input, mut input) = fixture_input(GateMode::BaselineCheck)?;
        input.baseline = Some(baseline);
        let report = build_gate_decision_report(&input)?;
        // The entry that names a gap still counts.
        assert_eq!(report.summary.blocking, 0);
        let warning = report
            .warnings
            .iter()
            .find(|warning| warning.contains("name no gap"));
        assert_eq!(warning.is_some(), expected.is_some(), "{warning:?}");
        if let (Some(warning), Some(expected)) = (warning, expected) {
            assert!(warning.contains(expected), "{warning}");
        }
    }
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_baseline_fallback_match_with_divergent_canonical_id_blocks() -> Result<(), String> {
    // Issue #1964 / audit B1-F1: a canonical-bearing entry whose canonical id
    // differs from the candidate's must not suppress it through the shared
    // `path:line:class` fallback. Same gate/delta divergence rule.
    let dir = temp_dir("gate-baseline-fallback-divergent")?;
    let with_fallback = write_temp_json(
        &dir,
        "with-fallback.json",
        r#"{"schema_version":"0.1","kind":"gate_baseline","entries":[{"identity":{
              "canonical_gap_id":"gap:stale-reviewed-debt",
              "fallback":"src/pricing.rs:88:weakly_gripped"}}]}"#,
    )?;
    let stripped = write_temp_json(
        &dir,
        "stripped.json",
        r#"{"schema_version":"0.1","kind":"gate_baseline","entries":[{"identity":{
              "canonical_gap_id":"gap:stale-reviewed-debt"}}]}"#,
    )?;
    for baseline in [with_fallback, stripped] {
        let (_fixture_input, mut input) = fixture_input(GateMode::BaselineCheck)?;
        input.baseline = Some(baseline);
        let report = build_gate_decision_report(&input)?;
        assert!(report.decisions[0].is_baseline_new);
        assert_eq!(report.decisions[0].baseline_match_kind, None);
        assert_eq!(report.status, "blocked");
        assert_eq!(report.summary.blocking, 1);
    }
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_baseline_shared_fallback_joins_when_any_entry_canonical_agrees() -> Result<(), String> {
    let dir = temp_dir("gate-baseline-fallback-shared")?;
    let baseline = write_temp_json(
        &dir,
        "baseline.json",
        r#"{"schema_version":"0.1","kind":"gate_baseline","entries":[
              {"identity":{"canonical_gap_id":"gap:stale-reviewed-debt",
                "fallback":"src/pricing.rs:88:weakly_gripped"}},
              {"identity":{"canonical_gap_id":"gap:dedf923a13a00573",
                "fallback":"src/pricing.rs:88:weakly_gripped"}}]}"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::BaselineCheck)?;
    input.baseline = Some(baseline);
    let report = build_gate_decision_report(&input)?;
    assert!(!report.decisions[0].is_baseline_new);
    assert_eq!(report.summary.blocking, 0);
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_baseline_evidence_record_canonical_id_diverges_and_blocks() -> Result<(), String> {
    // Same lookup as `ripr baseline diff`: a canonical id carried only under
    // evidence_record still counts for the fallback divergence rule.
    let dir = temp_dir("gate-baseline-fallback-evidence-record")?;
    let baseline = write_temp_json(
        &dir,
        "baseline.json",
        r#"{"schema_version":"0.1","kind":"gate_baseline","entries":[
              {"identity":{"fallback":"src/pricing.rs:88:weakly_gripped"},
               "evidence_record":{"canonical_gap_id":"gap:stale-reviewed-debt"}}]}"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::BaselineCheck)?;
    input.baseline = Some(baseline);
    let report = build_gate_decision_report(&input)?;
    assert!(report.decisions[0].is_baseline_new);
    assert_eq!(report.summary.blocking, 1);
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_baseline_candidate_without_canonical_id_joins_canonical_fallback_with_disclosure()
-> Result<(), String> {
    // Same as `baseline diff`: a candidate with no canonical id carries no
    // divergence evidence, so the fallback join holds and is disclosed.
    let dir = temp_dir("gate-baseline-candidate-no-canonical")?;
    let baseline = write_temp_json(
        &dir,
        "baseline.json",
        r#"{"schema_version":"0.1","kind":"gate_baseline","entries":[{"identity":{
              "canonical_gap_id":"gap:reviewed",
              "fallback":"src/pricing.rs:88:weakly_gripped"}}]}"#,
    )?;
    let fixture = hermetic_gate_fixture_root()?;
    let input = GateEvaluateInput {
        root: fixture.path().to_path_buf(),
        repo_exposure: None,
        pr_guidance: Some(PathBuf::from(
            "fixtures/gate_baseline_fallback_disclosure/expected/gate-baseline/missing-canonical-identity/pr-guidance.json",
        )),
        gap_ledger: None,
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: Some(baseline),
        mode: GateMode::BaselineCheck,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };
    let report = build_gate_decision_report(&input)?;
    assert!(report.decisions[0].canonical_gap_id.is_none());
    assert!(!report.decisions[0].is_baseline_new);
    assert_eq!(
        report.decisions[0].baseline_match_kind.as_deref(),
        Some("legacy_path_line_class")
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_baseline_canonical_match_has_no_fallback_disclosure() -> Result<(), String> {
    let dir = temp_dir("gate-baseline-canonical-precedence")?;
    // The baseline entry carries both the canonical identity and the legacy
    // fallback selector; the canonical hit must win and stay silent.
    let baseline = write_temp_json(
        &dir,
        "baseline.json",
        r#"{
              "schema_version": "0.1",
              "kind": "gate_baseline",
              "entries": [
                {
                  "identity": {
                    "canonical_gap_id": "gap:dedf923a13a00573",
                    "fallback": "src/pricing.rs:88:weakly_gripped"
                  }
                }
              ]
            }"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::BaselineCheck)?;
    input.baseline = Some(baseline);

    let report = build_gate_decision_report(&input)?;
    let rendered = render_gate_decision_json(&report)?;

    assert_eq!(report.status, "advisory");
    assert!(!report.decisions[0].is_baseline_new);
    assert_eq!(report.decisions[0].baseline_match_kind, None);
    assert!(
        report.warnings.is_empty(),
        "canonical match must not warn, got {:?}",
        report.warnings
    );
    assert!(
        !rendered.contains("\"baseline_match_kind\""),
        "canonical-match decisions must render byte-identical (no baseline_match_kind key)"
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_baseline_new_candidate_has_no_fallback_disclosure() -> Result<(), String> {
    let dir = temp_dir("gate-baseline-new-no-disclosure")?;
    let baseline = write_temp_json(
        &dir,
        "baseline.json",
        r#"{"schema_version": "0.1", "kind": "gate_baseline", "entries": []}"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::BaselineCheck)?;
    input.baseline = Some(baseline);

    let report = build_gate_decision_report(&input)?;
    let rendered = render_gate_decision_json(&report)?;

    assert_eq!(report.status, "blocked");
    assert!(report.decisions[0].is_baseline_new);
    assert_eq!(report.decisions[0].baseline_match_kind, None);
    assert!(
        report.warnings.is_empty(),
        "baseline-new candidate must not warn, got {:?}",
        report.warnings
    );
    assert!(
        !rendered.contains("\"baseline_match_kind\""),
        "baseline-new decisions must render byte-identical (no baseline_match_kind key)"
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_baseline_index_reads_all_canonical_gap_identity_shapes() {
    let value = json!({
      "entries": [
        {"canonical_gap_id": "gap:direct"},
        {"identity": {"canonical_gap_id": "gap:identity"}},
        {"evidence_record": {"canonical_gap_id": "gap:record"}}
      ],
      "decisions": [
        {"canonical_gap_id": "gap:decision-direct"},
        {"identity": {"canonical_gap_id": "gap:decision-identity"}},
        {"evidence_record": {"canonical_gap_id": "gap:decision-record"}}
      ],
      "comments": [
        {"canonical_gap_id": "gap:comment-direct"},
        {"identity": {"canonical_gap_id": "gap:comment-identity"}},
        {"evidence_record": {"canonical_gap_id": "gap:comment-record"}}
      ],
      "summary_only": [
        {"canonical_gap_id": "gap:summary-direct"}
      ],
      "suppressed": [
        {"canonical_gap_id": "gap:suppressed-direct"}
      ]
    });
    let index = baseline_index_from_value(&value);

    for expected in [
        "gap:direct",
        "gap:identity",
        "gap:record",
        "gap:decision-direct",
        "gap:decision-identity",
        "gap:decision-record",
        "gap:comment-direct",
        "gap:comment-identity",
        "gap:comment-record",
        "gap:summary-direct",
        "gap:suppressed-direct",
    ] {
        assert!(
            index
                .entries
                .iter()
                .any(|entry| entry.canonical_gap_id.as_deref() == Some(expected)),
            "expected baseline identity {expected}"
        );
    }
}

#[test]
fn gate_candidate_reads_canonical_gap_id_from_supported_shapes() {
    for (value, expected) in [
        (json!({"canonical_gap_id": "gap:direct"}), "gap:direct"),
        (
            json!({"identity": {"canonical_gap_id": "gap:identity"}}),
            "gap:identity",
        ),
        (
            json!({"evidence_record": {"canonical_gap_id": "gap:record"}}),
            "gap:record",
        ),
    ] {
        assert_eq!(
            canonical_gap_id_from_value(&value).as_deref(),
            Some(expected)
        );
    }

    assert_eq!(canonical_gap_id_from_value(&json!({})), None);
}

#[test]
fn gate_mode_parse_covers_all_values_and_unknowns() {
    assert_eq!(GateMode::parse("visible-only"), Ok(GateMode::VisibleOnly));
    assert_eq!(
        GateMode::parse("acknowledgeable"),
        Ok(GateMode::Acknowledgeable)
    );
    assert_eq!(
        GateMode::parse("baseline-check"),
        Ok(GateMode::BaselineCheck)
    );
    assert_eq!(
        GateMode::parse("calibrated-gate"),
        Ok(GateMode::CalibratedGate)
    );
    assert_eq!(
        GateMode::parse("hard"),
        Err("unknown gate mode \"hard\". Accepted: visible-only, acknowledgeable, baseline-check, calibrated-gate.".to_string())
    );
    assert_eq!(
        GateMode::parse("baseline-chek"),
        Err("unknown gate mode \"baseline-chek\". Did you mean `baseline-check`? Accepted: visible-only, acknowledgeable, baseline-check, calibrated-gate.".to_string())
    );
    assert_eq!(
        GateMode::parse("visible-onlyy"),
        Err("unknown gate mode \"visible-onlyy\". Did you mean `visible-only`? Accepted: visible-only, acknowledgeable, baseline-check, calibrated-gate.".to_string())
    );
}

#[test]
fn gate_optional_inputs_emit_warnings_and_markdown_sections() -> Result<(), String> {
    let dir = temp_dir("gate-optional-warnings")?;
    let invalid = write_temp_json(&dir, "invalid.json", "{")?;
    let (_fixture_input, mut input) = fixture_input(GateMode::VisibleOnly)?;
    input.root = dir.clone();
    input.pr_guidance = Some(write_temp_json(&dir, "comments.json", PR_GUIDANCE_JSON)?);
    input.repo_exposure = Some(PathBuf::from("missing-repo.json"));
    input.sarif_policy = Some(
        invalid
            .strip_prefix(&dir)
            .map_err(|err| err.to_string())?
            .to_path_buf(),
    );
    input.labels_json = Some(input.sarif_policy.clone().unwrap_or_default());
    input.agent_verify = Some(PathBuf::from("missing-verify.json"));
    input.agent_receipt = Some(input.sarif_policy.clone().unwrap_or_default());
    input.recommendation_calibration = Some(PathBuf::from("missing-recommendation.json"));
    input.mutation_calibration = Some(input.sarif_policy.clone().unwrap_or_default());
    input.baseline = Some(input.sarif_policy.clone().unwrap_or_default());

    let report = build_gate_decision_report(&input)?;
    let mut warning_report = report.clone();
    warning_report
        .warnings
        .push("manual | warning\nwith newline @octocat <img>".to_string());
    let markdown = render_gate_decision_markdown(&warning_report);

    assert_eq!(report.status, "advisory");
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.contains("optional repo_exposure"))
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.contains("optional labels_json"))
    );
    assert!(markdown.contains("## Warnings"));
    // A list item is not a table cell: `|` stays literal, the line ending
    // becomes a space, and prose cannot mention or render raw HTML (#4468).
    assert!(markdown.contains("- manual | warning with newline @\u{2060}octocat &lt;img>\n"));
    ignore_remove_dir_all(dir);
    Ok(())
}

// ── `--exception-policy` ledger integration (#1442) ──

fn exception_ledger_toml(review_after: &str, expires: &str, due_review: &str) -> String {
    format!(
        "schema_version = 1\npolicy = \"quality-gate-exceptions\"\nstatus = \"active\"\ndue_review = \"{due_review}\"\n\n[[exception]]\nid = \"total-burndown\"\nkind = \"temporary_burndown\"\nscope = \"ripr_plus_total\"\nowner = \"proof-lane\"\nreason = \"Pre-existing gaps predate the gate.\"\nfinal_target = \"unresolved total = 0\"\nevidence = \"target/receipts/quality/ripr-plus.json\"\nremoval_criteria = \"final mode requires zero\"\ncreated = \"2026-01-01\"\nreview_after = \"{review_after}\"\nexpires = \"{expires}\"\n"
    )
}

fn exception_input(dir: &Path, ledger: &str) -> Result<GateEvaluateInput, String> {
    let guidance = write_temp_json(dir, "comments.json", PR_GUIDANCE_JSON)?;
    let policy = dir.join("quality-gate-exceptions.toml");
    fs::write(&policy, ledger).map_err(|err| format!("write ledger failed: {err}"))?;
    Ok(GateEvaluateInput {
        // Root at the hermetic temp dir, never the process working
        // directory: the default-path causal loads resolve against the root,
        // so a CWD root would couple these tests to ambient generated state.
        root: dir.to_path_buf(),
        repo_exposure: None,
        pr_guidance: Some(guidance),
        gap_ledger: None,
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode: GateMode::VisibleOnly,
        acknowledgement_labels: Vec::new(),
        exception_policy: Some(policy),
        acknowledgements: None,
    })
}

#[test]
fn gate_exception_policy_active_ledger_reports_section_without_blocking() -> Result<(), String> {
    let dir = temp_dir("gate-exception-active")?;
    // Far-future dates keep this test independent of the wall clock.
    let input = exception_input(
        &dir,
        &exception_ledger_toml("9999-01-01", "9999-12-31", "fail"),
    )?;

    let report = build_gate_decision_report(&input)?;
    let json = render_gate_decision_json(&report)?;
    let markdown = render_gate_decision_markdown(&report);

    // The gate evaluates against the explicit root, never the process CWD:
    // the report echoes the temp root the inputs were resolved against
    // (slash-normalized like display_path, so the echo holds on Windows).
    assert_eq!(report.root, dir.display().to_string().replace('\\', "/"));
    assert_ne!(report.status, "blocked");
    assert_ne!(report.status, "config_error");
    let value: Value =
        serde_json::from_str(&json).map_err(|err| format!("gate JSON should parse: {err}"))?;
    assert_eq!(value["exception_policy"]["active_count"], 1);
    assert_eq!(
        value["exception_policy"]["violations"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );
    assert!(value["inputs"]["exception_policy"].as_str().is_some());
    assert!(markdown.contains("## Exception Policy"));
    assert!(markdown.contains("total-burndown"));
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_exception_policy_expired_entry_blocks() -> Result<(), String> {
    let dir = temp_dir("gate-exception-expired")?;
    let input = exception_input(
        &dir,
        &exception_ledger_toml("2000-01-01", "2000-06-01", "fail"),
    )?;

    let report = build_gate_decision_report(&input)?;

    assert_eq!(report.status, "blocked");
    assert!(gate_decision_should_fail(&report));
    let json = render_gate_decision_json(&report)?;
    let value: Value =
        serde_json::from_str(&json).map_err(|err| format!("gate JSON should parse: {err}"))?;
    assert!(
        value["exception_policy"]["violations"]
            .as_array()
            .is_some_and(|violations| violations.iter().any(|violation| {
                violation["kind"] == "quality_exception_expired" && violation["blocking"] == true
            })),
        "violations: {}",
        value["exception_policy"]["violations"]
    );
    let inline = gate_decision_inline_detail(&report);
    assert!(
        inline.contains("quality_exception_expired"),
        "inline detail missing expired violation: {inline}"
    );
    let markdown = render_gate_decision_markdown(&report);
    assert!(
        markdown.contains("quality\\_exception\\_expired")
            || markdown.contains("quality_exception_expired"),
        "markdown missing expired violation: {markdown}"
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_exception_policy_review_due_warn_surfaces_warning_not_block() -> Result<(), String> {
    let dir = temp_dir("gate-exception-review-warn")?;
    // review_after in the past, expires far in the future, due_review=warn.
    let input = exception_input(
        &dir,
        &exception_ledger_toml("2000-01-01", "9999-12-31", "warn"),
    )?;

    let report = build_gate_decision_report(&input)?;

    assert_ne!(report.status, "blocked");
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.contains("quality_exception_review_due")),
        "warnings: {:?}",
        report.warnings
    );
    // Under due_review=fail the same ledger blocks.
    let input = exception_input(
        &dir,
        &exception_ledger_toml("2000-01-01", "9999-12-31", "fail"),
    )?;
    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "blocked");
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_exception_policy_missing_or_malformed_ledger_is_config_error() -> Result<(), String> {
    let dir = temp_dir("gate-exception-config-error")?;
    let guidance = write_temp_json(&dir, "comments.json", PR_GUIDANCE_JSON)?;
    let mut input = GateEvaluateInput {
        // Hermetic temp-dir root (see exception_input): a CWD root would
        // resolve the default-path causal loads against ambient state.
        root: dir.to_path_buf(),
        repo_exposure: None,
        pr_guidance: Some(guidance),
        gap_ledger: None,
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode: GateMode::VisibleOnly,
        acknowledgement_labels: Vec::new(),
        exception_policy: Some(dir.join("missing-ledger.toml")),
        acknowledgements: None,
    };

    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "config_error");
    assert!(gate_decision_should_fail(&report));
    assert!(
        report
            .config_errors
            .iter()
            .any(|error| error.contains("failed to read --exception-policy")),
        "config_errors: {:?}",
        report.config_errors
    );

    let malformed = dir.join("malformed-ledger.toml");
    fs::write(&malformed, "schema_version = 2\npolicy = \"other\"\n")
        .map_err(|err| format!("write malformed ledger failed: {err}"))?;
    input.exception_policy = Some(malformed);
    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "config_error");

    // Without the flag, the report and JSON carry no exception fields —
    // existing gate-decision consumers and goldens see identical output.
    input.exception_policy = None;
    let report = build_gate_decision_report(&input)?;
    assert!(report.exception_policy.is_none());
    let json = render_gate_decision_json(&report)?;
    assert!(!json.contains("exception_policy"));
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_config_errors_render_markdown_and_fail_status() -> Result<(), String> {
    let fixture = hermetic_gate_fixture_root()?;
    let input = GateEvaluateInput {
        root: fixture.path().to_path_buf(),
        repo_exposure: None,
        pr_guidance: Some(PathBuf::from("missing-comments.json")),
        gap_ledger: None,
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode: GateMode::BaselineCheck,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };

    let report = build_gate_decision_report(&input)?;
    let markdown = render_gate_decision_markdown(&report);

    assert_eq!(report.status, "config_error");
    assert!(gate_decision_should_fail(&report));
    assert!(markdown.contains("## Config Errors"));
    assert!(markdown.contains("requires an explicit --baseline"));
    Ok(())
}

#[test]
fn gate_summary_only_and_suppressed_candidates_remain_visible() -> Result<(), String> {
    let dir = temp_dir("gate-summary-suppressed")?;
    let guidance = write_temp_json(&dir, "comments.json", SUMMARY_AND_SUPPRESSED_JSON)?;
    let (_fixture_input, mut input) = fixture_input(GateMode::Acknowledgeable)?;
    input.root = dir.clone();
    input.pr_guidance = Some(
        guidance
            .strip_prefix(&dir)
            .map_err(|err| err.to_string())?
            .to_path_buf(),
    );

    let report = build_gate_decision_report(&input)?;

    assert_eq!(report.status, "advisory");
    assert_eq!(report.summary.suppressed, 1);
    assert_eq!(report.summary.advisory, 1);
    assert!(
        report
            .decisions
            .iter()
            .any(|decision| decision.gate_reason.contains("summary-only"))
    );
    assert!(report.decisions.iter().any(|decision| {
        decision
            .gate_reason
            .contains("switched off by severity settings")
    }));
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_changed_test_and_missing_guidance_candidates_stay_advisory() -> Result<(), String> {
    let dir = temp_dir("gate-ineligible")?;
    let guidance = write_temp_json(&dir, "comments.json", INELIGIBLE_GUIDANCE_JSON)?;
    let (_fixture_input, mut input) = fixture_input(GateMode::Acknowledgeable)?;
    input.root = dir.clone();
    input.pr_guidance = Some(
        guidance
            .strip_prefix(&dir)
            .map_err(|err| err.to_string())?
            .to_path_buf(),
    );

    let report = build_gate_decision_report(&input)?;

    assert_eq!(report.status, "advisory");
    assert_eq!(report.summary.blocking, 0);
    assert!(report.decisions.iter().any(|decision| {
        decision
            .gate_reason
            .contains("a test changed in this PR reaches")
    }));
    let missing_guidance = write_temp_json(&dir, "missing.json", MISSING_GUIDANCE_JSON)?;
    input.pr_guidance = Some(
        missing_guidance
            .strip_prefix(&dir)
            .map_err(|err| err.to_string())?
            .to_path_buf(),
    );
    let report = build_gate_decision_report(&input)?;
    assert!(
        report
            .decisions
            .iter()
            .any(|decision| decision.gate_reason.contains("missing concrete"))
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

/// #13893: a test changed somewhere in the PR (`unchanged_tests: false`), but
/// the card names no changed test reaching its owner, so the policy-eligible
/// gap still blocks: PR or file proximity grants no waiver. The positive
/// control names a changed reaching test on the same card and stays advisory.
#[test]
fn gate_changed_test_waiver_needs_a_changed_test_that_reaches_the_owner() -> Result<(), String> {
    let dir = temp_dir("gate-changed-test-waiver")?;
    let (fixture, mut input) = fixture_input(GateMode::Acknowledgeable)?;
    let source = fixture
        .path()
        .join("fixtures/boundary_gap/expected/pr-guidance/exact-line/comments.json");
    let text = std::fs::read_to_string(&source).map_err(|err| err.to_string())?;
    let mut guidance: Value = serde_json::from_str(&text).map_err(|err| err.to_string())?;
    assert_eq!(guidance["comments"].as_array().map(Vec::len), Some(1));
    guidance["summary"]["unchanged_tests"] = json!(false);
    input.root = dir.clone();

    let pr_wide_only = write_temp_json(&dir, "pr-wide.json", &guidance.to_string())?;
    input.pr_guidance = Some(
        pr_wide_only
            .strip_prefix(&dir)
            .map_err(|err| err.to_string())?
            .to_path_buf(),
    );
    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.decisions.len(), 1);
    assert!(!report.decisions[0].evidence.nearby_test_changed);
    assert_eq!(
        report.decisions[0].decision, "blocking",
        "{}",
        report.decisions[0].gate_reason
    );
    assert_eq!(report.status, "blocked");

    guidance["comments"][0]["changed_reaching_tests"] =
        json!(["tests/pricing.rs::discounted_total_boundary"]);
    let reaching = write_temp_json(&dir, "reaching.json", &guidance.to_string())?;
    input.pr_guidance = Some(
        reaching
            .strip_prefix(&dir)
            .map_err(|err| err.to_string())?
            .to_path_buf(),
    );
    let report = build_gate_decision_report(&input)?;
    assert!(report.decisions[0].evidence.nearby_test_changed);
    assert_ne!(report.decisions[0].decision, "blocking");
    assert!(
        report.decisions[0]
            .gate_reason
            .contains("a test changed in this PR reaches this owner"),
        "{}",
        report.decisions[0].gate_reason
    );
    assert_eq!(report.summary.blocking, 0);
    ignore_remove_dir_all(dir);
    Ok(())
}

/// #4216 row 2 / #13893: a review card the producer declared a static
/// limitation because no test reaches the changed owner must never be
/// headlined with a changed-test waiver, even when some other test changed
/// in the PR (`unchanged_tests: false`). The waiver is per card: only the
/// control card, which names a changed test reaching its owner, carries it.
#[test]
fn gate_static_limitation_reason_outranks_pr_wide_nearby_test_flag() -> Result<(), String> {
    let dir = temp_dir("gate-no-test-reaches-owner")?;
    let guidance = write_temp_json(&dir, "comments.json", NO_TEST_REACHES_OWNER_GUIDANCE_JSON)?;
    for mode in [GateMode::VisibleOnly, GateMode::Acknowledgeable] {
        let (_fixture_input, mut input) = fixture_input(mode)?;
        input.root = dir.clone();
        input.pr_guidance = Some(
            guidance
                .strip_prefix(&dir)
                .map_err(|err| err.to_string())?
                .to_path_buf(),
        );

        let report = build_gate_decision_report(&input)?;

        assert_eq!(report.summary.blocking, 0);
        let limited = report
            .decisions
            .iter()
            .find(|decision| decision.source_id == "loyalty")
            .ok_or("missing static-limitation decision")?;
        // With no changed-test waiver the card is headlined by the gate's own
        // incomplete-route limitation, exactly as when no test changed (the
        // N3 pin below): the PR-wide flag no longer changes this card.
        assert!(
            limited
                .gate_reason
                .starts_with("incomplete_repair_route: missing "),
            "{}",
            limited.gate_reason
        );
        assert!(
            !limited
                .gate_reason
                .contains("a test changed in this PR reaches"),
            "{}",
            limited.gate_reason
        );
        // #13893: no test reaches this owner, so no changed test can waive it,
        // whatever the PR-wide `unchanged_tests` flag says.
        assert!(!limited.evidence.nearby_test_changed);
        assert_ne!(limited.decision, "blocking");
        let control = report
            .decisions
            .iter()
            .find(|decision| decision.source_id == "changed-test")
            .ok_or("missing control decision")?;
        assert!(
            control
                .gate_reason
                .contains("a test changed in this PR reaches this owner"),
            "{}",
            control.gate_reason
        );
    }
    // N3 pin: with no test changed in the PR the same card is otherwise
    // policy-eligible without a route, so it is headlined by the gate's own
    // incomplete-route limitation. This pins current behavior; the order is
    // not changed here.
    let unchanged = write_temp_json(
        &dir,
        "unchanged.json",
        &NO_TEST_REACHES_OWNER_GUIDANCE_JSON
            .replace(r#""unchanged_tests": false"#, r#""unchanged_tests": true"#),
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::VisibleOnly)?;
    input.root = dir.clone();
    input.pr_guidance = Some(
        unchanged
            .strip_prefix(&dir)
            .map_err(|err| err.to_string())?
            .to_path_buf(),
    );
    let report = build_gate_decision_report(&input)?;
    let limited = report
        .decisions
        .iter()
        .find(|decision| decision.source_id == "loyalty")
        .ok_or("missing unchanged-tests decision")?;
    assert!(!limited.evidence.nearby_test_changed);
    assert!(
        limited
            .gate_reason
            .starts_with("incomplete_repair_route: missing "),
        "{}",
        limited.gate_reason
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_baseline_check_blocks_new_candidate() -> Result<(), String> {
    let dir = temp_dir("gate-baseline-new")?;
    let baseline = write_temp_json(&dir, "baseline.json", r#"{"decisions":[]}"#)?;
    let (_fixture_input, mut input) = fixture_input(GateMode::BaselineCheck)?;
    input.baseline = Some(baseline);

    let report = build_gate_decision_report(&input)?;

    assert_eq!(report.status, "blocked");
    assert_eq!(report.summary.blocking, 1);
    assert!(report.decisions[0].gate_reason.contains("baseline-check"));
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_acknowledgeable_blocks_complete_gap_ledger_route_with_typed_seam_identity()
-> Result<(), String> {
    let dir = temp_dir("gate-gap-ledger-block")?;
    let gap_ledger = write_temp_json(&dir, "gap-ledger.json", GAP_LEDGER_BLOCKING_JSON)?;
    let input = GateEvaluateInput {
        root: dir.clone(),
        repo_exposure: None,
        pr_guidance: None,
        gap_ledger: Some(
            gap_ledger
                .strip_prefix(&dir)
                .map_err(|err| err.to_string())?
                .to_path_buf(),
        ),
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode: GateMode::Acknowledgeable,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };

    let report = build_gate_decision_report(&input)?;
    let rendered = render_gate_decision_json(&report)?;
    let value: Value = serde_json::from_str(&rendered)
        .map_err(|err| format!("gate decision JSON should parse: {err}"))?;

    assert_eq!(report.status, "blocked");
    assert_eq!(report.summary.blocking, 1);
    assert_eq!(report.summary.advisory, 0);
    assert_eq!(report.decisions[0].decision, "blocking");
    assert!(gate_decision_should_fail(&report));
    assert_eq!(report.decisions[0].source, "gap_decision_ledger");
    assert_eq!(report.decisions[0].gap_id.as_deref(), Some("gap:pricing"));
    assert_eq!(
        value["inputs"]["gap_ledger"], "gap-ledger.json",
        "gate report should name the explicit gap ledger input"
    );
    assert_eq!(
        value["decisions"][0]["gap_kind"],
        "MissingBoundaryAssertion"
    );
    assert_eq!(
        value["decisions"][0]["evidence"]["repair_route"]["route_kind"],
        "AddBoundaryAssertion"
    );
    assert_eq!(
        value["decisions"][0]["repair_route"]["seam_id"],
        "seam-pricing-threshold"
    );
    assert_eq!(
        value["decisions"][0]["repair_route"]["inspection_command"],
        "ripr agent brief --root . --seam-id seam-pricing-threshold --json"
    );
    assert_eq!(
        value["decisions"][0]["evidence"]["verification_commands"][0],
        "cargo xtask fixtures boundary_gap"
    );
    let inline = gate_decision_inline_detail(&report);
    assert!(
        inline.contains("(weakly_exposed)"),
        "gap-ledger inline detail must preserve its evidence classification: {inline}"
    );
    assert!(
        inline.contains("amount == discount_threshold"),
        "gap-ledger inline detail must name the exact missing discriminator: {inline}"
    );
    assert_eq!(
        value["decisions"][0]["evidence"]["candidate_values"],
        Value::Array(Vec::new()),
        "gap ledger records do not carry test input variants"
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_closed_gap_is_not_misreported_as_configured_off() -> Result<(), String> {
    let dir = temp_dir("gate-closed-gap")?;
    let mut ledger: Value = serde_json::from_str(GAP_LEDGER_BLOCKING_JSON)
        .map_err(|err| format!("parse gap ledger fixture: {err}"))?;
    let record = &mut ledger["gap_records"][0];
    record["kind"] = Value::from("NoActionAlreadyObserved");
    record["gap_state"] = Value::from("already_observed");
    record["policy_state"] = Value::from("not_policy_targeted");
    record["repairability"] = Value::from("no_action");
    record["projection_eligibility"]["gate_candidate"]["eligible"] = Value::Bool(false);
    record["projection_eligibility"]["gate_candidate"]["reason"] = Value::from("already_observed");
    record["safe_gate_predicate"]["policy_target_enabled"] = Value::Bool(false);
    let gap_ledger = write_temp_json(&dir, "gap-ledger.json", &ledger.to_string())?;
    let input = GateEvaluateInput {
        root: dir.clone(),
        repo_exposure: None,
        pr_guidance: None,
        gap_ledger: Some(
            gap_ledger
                .strip_prefix(&dir)
                .map_err(|err| err.to_string())?
                .to_path_buf(),
        ),
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode: GateMode::Acknowledgeable,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };

    let report = build_gate_decision_report(&input)?;
    assert!(
        report.config_errors.is_empty(),
        "{:?}",
        report.config_errors
    );
    assert_eq!(report.status, "pass");
    assert_eq!(report.summary.not_applicable, 1);
    assert_eq!(report.summary.suppressed, 0);
    let rendered = render_gate_decision_json(&report)?;
    let value: Value =
        serde_json::from_str(&rendered).map_err(|err| format!("parse gate decision: {err}"))?;
    let decision = &value["decisions"][0];
    assert_eq!(decision["decision"], "not_applicable");
    assert_eq!(decision["evidence"]["configured_off"], false);
    assert_eq!(decision["evidence"]["suppressed"], false);
    assert!(
        decision["gate_reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("already observed; no action required"))
    );
    let markdown = render_gate_decision_markdown(&report);
    assert!(
        markdown.contains("already observed; no action required"),
        "{markdown}"
    );

    // Fail closed: dropping the inferred configured-off flag must not let a
    // non-targeted record block even when its projection claims eligibility.
    // The shared safe-gate predicate still requires a `new`/`blocked` policy.
    ledger["gap_records"][0]["projection_eligibility"]["gate_candidate"]["eligible"] =
        Value::Bool(true);
    ledger["gap_records"][0]["safe_gate_predicate"]["policy_target_enabled"] = Value::Bool(true);
    fs::write(&gap_ledger, ledger.to_string()).map_err(|err| err.to_string())?;
    let claimed = build_gate_decision_report(&input)?;
    assert_eq!(claimed.status, "pass");
    assert_eq!(claimed.summary.not_applicable, 1);
    assert_eq!(claimed.decisions[0].decision, "not_applicable");
    assert!(
        claimed.decisions[0]
            .gate_reason
            .contains("already observed; no action required"),
        "claimed eligibility must still name the closed gap: {}",
        claimed.decisions[0].gate_reason
    );

    // An explicit suppression still has its own gate decision and evidence.
    ledger["gap_records"][0]["policy_state"] = Value::from("suppressed");
    fs::write(&gap_ledger, ledger.to_string()).map_err(|err| err.to_string())?;
    let suppressed = build_gate_decision_report(&input)?;
    assert_eq!(suppressed.summary.suppressed, 1);
    assert_eq!(suppressed.decisions[0].decision, "suppressed");
    assert!(suppressed.decisions[0].evidence.suppressed);
    assert!(!suppressed.decisions[0].evidence.configured_off);
    ignore_remove_dir_all(dir);
    Ok(())
}

/// Root-honoring control: the gate resolves the producer-owned canonical
/// delta against the explicit root, never the process working directory. A
/// root-planted complete delta attributing the ledger gap to a causal class
/// keeps the acknowledgeable blocker and renders the attribution; the same
/// gap re-attributed to a non-causal class flips the decision advisory. An
/// implementation that ignored the artifact (or read it from the CWD) would
/// report blocking in both arms.
#[test]
fn gate_reads_root_planted_canonical_delta_for_causal_decisions() -> Result<(), String> {
    let dir = temp_dir("gate-root-planted-delta")?;
    let gap_ledger = write_temp_json(&dir, "gap-ledger.json", GAP_LEDGER_BLOCKING_JSON)?;
    let head = commit_checkout(&dir)?;
    plant_canonical_delta(&dir, "introduced_by_change", Some(&head))?;
    let input = GateEvaluateInput {
        root: dir.clone(),
        repo_exposure: None,
        pr_guidance: None,
        gap_ledger: Some(
            gap_ledger
                .strip_prefix(&dir)
                .map_err(|err| err.to_string())?
                .to_path_buf(),
        ),
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode: GateMode::Acknowledgeable,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };

    let report = build_gate_decision_report(&input)?;
    assert!(
        report.config_errors.is_empty(),
        "root-planted delta must load cleanly: {:?}",
        report.config_errors
    );
    assert_eq!(report.decisions[0].decision, "blocking");
    let rendered = render_gate_decision_json(&report)?;
    let value: Value = serde_json::from_str(&rendered)
        .map_err(|err| format!("gate decision JSON should parse: {err}"))?;
    assert_eq!(
        value["decisions"][0]["delta_attribution"], "introduced_by_change",
        "the blocker must carry the root-planted causal attribution: {rendered}"
    );

    plant_canonical_delta(&dir, "baseline_existing", Some(&head))?;
    let report = build_gate_decision_report(&input)?;
    assert_eq!(
        report.decisions[0].decision, "advisory",
        "a non-causal root-planted attribution must suppress blocking"
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

/// #18061 honesty control: a canonical delta left from another head, or one
/// that records no head at all, must not turn a blocker into an advisory.
/// The same file applies (and flips the decision) when it records this
/// checkout's head, so the refusal is bound to identity, not to the file's
/// presence. The ignored file is disclosed as a warning naming both heads.
#[test]
fn gate_ignores_a_canonical_delta_recorded_for_another_head() -> Result<(), String> {
    let dir = temp_dir("gate-stale-delta")?;
    let gap_ledger = write_temp_json(&dir, "gap-ledger.json", GAP_LEDGER_BLOCKING_JSON)?;
    let head = commit_checkout(&dir)?;
    let input = GateEvaluateInput {
        root: dir.clone(),
        repo_exposure: None,
        pr_guidance: None,
        gap_ledger: Some(
            gap_ledger
                .strip_prefix(&dir)
                .map_err(|err| err.to_string())?
                .to_path_buf(),
        ),
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode: GateMode::Acknowledgeable,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };
    let other_head = "0000000000000000000000000000000000000000";

    for (label, recorded) in [("another head", Some(other_head)), ("no head", None)] {
        plant_canonical_delta(&dir, "baseline_existing", recorded)?;
        let report = build_gate_decision_report(&input)?;
        assert!(
            report.config_errors.is_empty(),
            "{label}: a stale delta is ignored, not a config error: {:?}",
            report.config_errors
        );
        assert_eq!(
            report.decisions[0].decision, "blocking",
            "{label}: a stale delta must not relax the blocker"
        );
        assert_eq!(report.status, "blocked", "{label}");
        let rendered = render_gate_decision_json(&report)?;
        assert!(
            !rendered.contains("canonical delta comparison is complete"),
            "{label}: an ignored delta must not be called complete: {rendered}"
        );
        let warning = report
            .warnings
            .iter()
            .find(|warning| warning.contains("canonical delta"))
            .ok_or_else(|| format!("{label}: the ignored delta must be disclosed"))?;
        assert!(
            warning.contains(&head),
            "{label}: warning names this head: {warning}"
        );
        if let Some(recorded) = recorded {
            assert!(
                warning.contains(recorded),
                "{label}: names the recorded head: {warning}"
            );
        }
    }

    // Positive control: the same attribution recorded for this head applies.
    plant_canonical_delta(&dir, "baseline_existing", Some(&head))?;
    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.decisions[0].decision, "advisory");
    ignore_remove_dir_all(dir);
    Ok(())
}

/// #18061: with a PR guidance receipt, the gate binds the canonical delta to
/// the receipt's base and head, not the checkout. A delta whose base and head
/// are swapped, whose base is older, or that only matches the checkout's HEAD
/// is ignored; the delta recorded for exactly the receipt's pair loads.
#[test]
fn gate_binds_the_canonical_delta_to_the_guidance_receipt() -> Result<(), String> {
    let dir = temp_dir("gate-receipt-subject")?;
    let checkout_head = commit_checkout(&dir)?;
    let base = "1111111111111111111111111111111111111111";
    let head = "2222222222222222222222222222222222222222";
    let guidance = serde_json::json!({
        "run_receipt": {"base_sha": base, "head_sha": head}
    });
    let subject = causal_delta_subject(&dir, &guidance);
    let plant = |recorded_base: &str, recorded_head: &str| -> Result<(), String> {
        let path = dir.join("target/ripr/pr/canonical-delta.json");
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        let value = serde_json::json!({
            "schema_version": "0.1",
            "base": {"commit": recorded_base},
            "head": {"commit": recorded_head},
            "coverage": {"ambiguous_items": 0, "unknown_items": 0},
            "deltas": []
        });
        fs::write(&path, value.to_string()).map_err(|err| err.to_string())
    };
    let loads = |label: &str| -> Result<bool, String> {
        match causal::CausalDeltaAuthority::load(&dir, subject.as_ref())? {
            crate::app::causal_projection::CanonicalDeltaLoad::Loaded(_) => Ok(true),
            crate::app::causal_projection::CanonicalDeltaLoad::NotApplicable(_) => Ok(false),
            crate::app::causal_projection::CanonicalDeltaLoad::Absent => {
                Err(format!("{label}: planted delta must be found"))
            }
        }
    };
    plant(base, head)?;
    assert!(
        loads("receipt pair")?,
        "the receipt's own base/head must load"
    );
    plant(head, base)?;
    assert!(!loads("swapped")?, "swapped base/head must not load");
    plant("3333333333333333333333333333333333333333", head)?;
    assert!(
        !loads("older base")?,
        "a delta against another base must not load"
    );
    plant(base, &checkout_head)?;
    assert!(
        !loads("checkout head")?,
        "the receipt, not the checkout, names the gate's head"
    );
    // No receipt: the checkout's HEAD is the subject, with no base claim.
    let fallback = causal_delta_subject(&dir, &Value::Null);
    assert_eq!(
        fallback,
        crate::app::causal_projection::CausalDeltaSubject::checkout_head(&dir)
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

/// #2640: the `(expected: ...)` acknowledgement-label hint must be reachable
/// for `gap_decision_ledger` blockers, not only for `comments`-source blockers.
/// Without threading the labels into the gap-ledger arm, the hint was dead code
/// for the source that most needs it (review bots flagged this in #2863).
#[test]
fn gate_acknowledgeable_gap_ledger_block_names_the_expected_label() -> Result<(), String> {
    let dir = temp_dir("gate-gap-ledger-label")?;
    let gap_ledger = write_temp_json(&dir, "gap-ledger.json", GAP_LEDGER_BLOCKING_JSON)?;
    let input = GateEvaluateInput {
        root: dir.clone(),
        repo_exposure: None,
        pr_guidance: None,
        gap_ledger: Some(
            gap_ledger
                .strip_prefix(&dir)
                .map_err(|err| err.to_string())?
                .to_path_buf(),
        ),
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode: GateMode::Acknowledgeable,
        acknowledgement_labels: vec!["ripr-waive".to_string()],
        exception_policy: None,
        acknowledgements: None,
    };

    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "blocked");
    assert_eq!(report.decisions[0].decision, "blocking");
    assert_eq!(report.decisions[0].source, "gap_decision_ledger");
    assert!(
        report.decisions[0]
            .gate_reason
            .contains("without a matching acknowledgement label (expected: `ripr-waive`)"),
        "gap-ledger block must name the expected label; got: {}",
        report.decisions[0].gate_reason
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn conflicting_gap_ledger_seam_identities_fail_closed_as_config_error() -> Result<(), String> {
    let dir = temp_dir("gate-gap-ledger-conflicting-seams")?;
    let mut value: Value = serde_json::from_str(GAP_LEDGER_BLOCKING_JSON)
        .map_err(|err| format!("complete fixture should parse: {err}"))?;
    let record = value["gap_records"][0].clone();
    let mut conflicting = record;
    conflicting["seam_id"] = Value::String("seam-other".to_string());
    value["gap_records"] = Value::Array(vec![value["gap_records"][0].clone(), conflicting]);
    let gap_ledger = write_temp_json(
        &dir,
        "gap-ledger.json",
        &serde_json::to_string(&value).map_err(|err| err.to_string())?,
    )?;
    let input = GateEvaluateInput {
        root: dir.clone(),
        repo_exposure: None,
        pr_guidance: None,
        gap_ledger: Some(
            gap_ledger
                .strip_prefix(&dir)
                .map_err(|err| err.to_string())?
                .to_path_buf(),
        ),
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode: GateMode::Acknowledgeable,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };

    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "config_error");
    assert_eq!(report.summary.evaluated, 0);
    assert!(gate_decision_should_fail(&report));
    assert!(report.config_errors.iter().any(|error| {
        error.contains("conflicting seam identities for canonical gap pricing::discount::threshold")
    }));
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn multiple_legacy_gap_ledger_records_remain_route_limited() -> Result<(), String> {
    let dir = temp_dir("gate-gap-ledger-legacy-duplicates")?;
    let mut value: Value = serde_json::from_str(&legacy_gap_ledger_json()?)
        .map_err(|err| format!("legacy fixture should parse: {err}"))?;
    let record = value["gap_records"][0].clone();
    value["gap_records"] = Value::Array(vec![record.clone(), record]);
    let gap_ledger = write_temp_json(
        &dir,
        "gap-ledger.json",
        &serde_json::to_string(&value).map_err(|err| err.to_string())?,
    )?;
    let input = GateEvaluateInput {
        root: dir.clone(),
        repo_exposure: None,
        pr_guidance: None,
        gap_ledger: Some(
            gap_ledger
                .strip_prefix(&dir)
                .map_err(|err| err.to_string())?
                .to_path_buf(),
        ),
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode: GateMode::Acknowledgeable,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };

    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "advisory");
    assert!(report.config_errors.is_empty());
    assert_eq!(report.summary.evaluated, 2);
    assert!(report.decisions.iter().all(|decision| {
        decision.decision == "advisory" && decision.gate_reason.contains("incomplete_repair_route")
    }));
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_gap_ledger_static_unknown_only_stays_report_only() -> Result<(), String> {
    let dir = temp_dir("gate-gap-ledger-report-only")?;
    let gap_ledger = write_temp_json(&dir, "gap-ledger.json", GAP_LEDGER_REPORT_ONLY_JSON)?;
    let input = GateEvaluateInput {
        root: dir.clone(),
        repo_exposure: None,
        pr_guidance: None,
        gap_ledger: Some(
            gap_ledger
                .strip_prefix(&dir)
                .map_err(|err| err.to_string())?
                .to_path_buf(),
        ),
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode: GateMode::Acknowledgeable,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };

    let report = build_gate_decision_report(&input)?;

    assert_eq!(report.status, "pass");
    assert_eq!(report.summary.blocking, 0);
    assert_eq!(report.summary.not_applicable, 1);
    assert!(
        report.decisions[0]
            .gate_reason
            .contains("not gate-candidate eligible")
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_labels_array_supports_custom_acknowledgement_label() -> Result<(), String> {
    let dir = temp_dir("gate-label-array")?;
    let labels = write_temp_json(&dir, "labels.json", r#"["accepted-risk"]"#)?;
    let (_fixture_input, mut input) = fixture_input(GateMode::Acknowledgeable)?;
    input.labels_json = Some(labels);
    input.acknowledgement_labels = vec!["accepted-risk".to_string()];

    let report = build_gate_decision_report(&input)?;

    assert_eq!(report.status, "acknowledged");
    assert_eq!(
        report.decisions[0].policy.acknowledgement_label.as_deref(),
        Some("accepted-risk")
    );

    // #2640: without the waiver label the blocking reason names the configured
    // label, not the built-in default.
    input.labels_json = None;
    let blocked = build_gate_decision_report(&input)?;
    assert_eq!(blocked.status, "blocked");
    assert_eq!(blocked.decisions[0].decision, "blocking");
    assert_eq!(
        blocked.decisions[0].gate_reason,
        "policy-eligible gap blocks under acknowledgeable mode without a matching acknowledgement label (expected: `accepted-risk`)"
    );
    assert!(!blocked.decisions[0].gate_reason.contains("ripr-waive"));

    input.acknowledgement_labels = vec!["accepted-risk".to_string(), "ops-waiver".to_string()];
    let blocked = build_gate_decision_report(&input)?;
    assert_eq!(
        blocked.decisions[0].gate_reason,
        "policy-eligible gap blocks under acknowledgeable mode without a matching acknowledgement label (expected: `accepted-risk`, `ops-waiver`)"
    );

    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_calibration_can_keep_candidates_advisory() -> Result<(), String> {
    let dir = temp_dir("gate-calibration-advisory")?;
    let baseline = write_temp_json(&dir, "baseline.json", r#"{"decisions":[]}"#)?;
    let recommendation = write_temp_json(
        &dir,
        "recommendation.json",
        r#"{"recommendations":[{"id":"ripr-review-8f7fa8644fd12280","calibration":{"outcome":"wrong_target"}}]}"#,
    )?;
    let mutation = write_temp_json(
        &dir,
        "mutation.json",
        r#"{
              "schema_version": "0.3",
              "metrics": {"matched_total": 1},
              "matches": [
                {
                  "static": {"seam_id": "other-seam"},
                  "runtime": {"runtime_outcome": "caught"}
                }
              ],
              "static_only_findings": [
                {"static": {"seam_id": "8f7fa8644fd12280"}}
              ],
              "ambiguous_file_line_matches": [{"file":"src/lib.rs","line":7}],
              "ambiguous_span_overlap_matches": [{"file":"src/lib.rs","line":9}]
            }"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::CalibratedGate)?;
    input.baseline = Some(baseline);
    input.recommendation_calibration = Some(recommendation);
    input.mutation_calibration = Some(mutation);

    let report = build_gate_decision_report(&input)?;

    assert_eq!(report.status, "advisory");
    assert_eq!(
        report.decisions[0]
            .evidence
            .recommendation_calibration
            .confidence_effect,
        "keeps_advisory"
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.contains("ambiguous file/line"))
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.contains("ambiguous span overlaps"))
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn gate_markdown_projects_complete_repair_route_for_ci_summary() -> Result<(), String> {
    let (_fixture_input, input) = fixture_input(GateMode::Acknowledgeable)?;
    let report = build_gate_decision_report(&input)?;
    let rendered = render_gate_decision_markdown(&report);

    for (label, expected) in [
        ("gap identity", "  - Gap: `gap:dedf923a13a00573`"),
        ("seam identity", "  - Seam: `8f7fa8644fd12280`"),
        ("gap state", "  - Gap state: `actionable`"),
        ("classification", "  - Classification: `weakly_gripped`"),
        (
            "changed owner",
            "  - Changed owner: `pricing::discounted_total`",
        ),
        (
            "changed behavior",
            "  - Changed behavior: amount >= discount_threshold",
        ),
        (
            "missing discriminator",
            "  - Why it remains open: amount == discount_threshold",
        ),
        (
            "related test",
            "  - Near test: `above_threshold_gets_discount` at `tests/pricing.rs:12`",
        ),
        (
            "inspection command",
            "  - Inspect: `ripr agent brief --root . --seam-id 8f7fa8644fd12280 --json > target/ripr/workflow/agent-brief.json`",
        ),
        (
            "authority boundary",
            "  - Boundary: `static_ripr_evidence_only`",
        ),
    ] {
        require_contains(&rendered, expected, label)?;
    }
    require_contains(
        &rendered,
        "  - Add: Write one focused Rust test",
        "test intent",
    )?;
    // #3906 (F60-14): this corpus card carries a repair start, so the
    // after phase follows it and verify and receipt are the manual
    // alternative under the shared labels, not peer steps.
    require_contains(
        &rendered,
        &format!(
            "  - {}: {}\n",
            crate::output::first_pr::REPAIR_AFTER_PHASE_LABEL,
            crate::output::first_pr::REPAIR_AFTER_PHASE_STEP
        ),
        "repair after phase",
    )?;
    require_contains(
        &rendered,
        &format!(
            "  - {}: `ripr agent verify",
            crate::output::first_pr::MANUAL_VERIFY_LABEL
        ),
        "verify command",
    )?;
    require_contains(
        &rendered,
        &format!(
            "  - {}: `ripr agent receipt",
            crate::output::first_pr::MANUAL_RECEIPT_LABEL
        ),
        "receipt command",
    )
}

#[test]
fn gate_markdown_projects_incomplete_route_limitation_without_fabricated_command()
-> Result<(), String> {
    let (_fixture_input, mut input) = fixture_input(GateMode::Acknowledgeable)?;
    input.pr_guidance = Some(PathBuf::from(
        "fixtures/boundary_gap/expected/calibrated-gate/summary-and-suppressed/pr-guidance.json",
    ));
    let report = build_gate_decision_report(&input)?;
    let rendered = render_gate_decision_markdown(&report);

    require_contains(
        &rendered,
        "  - Repair route limitation: `incomplete_repair_route`",
        "limitation kind",
    )?;
    require_contains(
        &rendered,
        "  - Missing route fields: `canonical_gap_id, gap_state, changed_owner, changed_behavior, repair_target, test_intent, verify_command, receipt_command, inspection_command`",
        "limitation missing fields",
    )?;
    require_not_contains(
        &rendered,
        "  - Inspect:",
        "incomplete route inspection command",
    )
}

#[test]
fn gate_markdown_names_an_absent_anchor_instead_of_rendering_a_broken_location()
-> Result<(), String> {
    let (_fixture_input, input) = fixture_input(GateMode::Acknowledgeable)?;
    let report = build_gate_decision_report(&input)?;

    // A decision with a complete placement is untouched. This is why no
    // checked gate-decision.md golden moves with this change.
    let complete = render_gate_decision_markdown(&report);
    require_contains(
        &complete,
        "- src/pricing.rs:88 weakly_gripped",
        "complete placement",
    )?;

    // `path` and `line` come from independent producer fallbacks, so every
    // combination is reachable. None of them may render as `<no path>:?`.
    for (label, placement, expected) in [
        (
            "no path and no line",
            GatePlacement {
                path: None,
                line: None,
            },
            "- (no changed-line anchor) weakly_gripped",
        ),
        (
            "path without line",
            GatePlacement {
                path: Some("src/pricing.rs".to_string()),
                line: None,
            },
            "- src/pricing.rs (no line anchor) weakly_gripped",
        ),
        (
            "line without path",
            GatePlacement {
                path: None,
                line: Some(88),
            },
            "- (no file anchor):88 weakly_gripped",
        ),
    ] {
        let mut variant = report.clone();
        for decision in &mut variant.decisions {
            decision.placement = placement.clone();
        }
        let rendered = render_gate_decision_markdown(&variant);
        require_contains(&rendered, expected, label)?;
        require_not_contains(&rendered, "<no path>", label)?;
        require_not_contains(&rendered, ":?", label)?;
    }
    Ok(())
}

#[test]
fn calibrated_gate_fixture_matrix_matches_checked_outputs() -> Result<(), String> {
    let cases = [
        GateFixtureCase {
            name: "visible-only-advisory",
            mode: GateMode::VisibleOnly,
            pr_guidance: "fixtures/boundary_gap/expected/pr-guidance/exact-line/comments.json",
            labels_json: None,
            labels: &[],
            recommendation_calibration: None,
            mutation_calibration: None,
            baseline: None,
        },
        GateFixtureCase {
            name: "acknowledged-waiver",
            mode: GateMode::Acknowledgeable,
            pr_guidance: "fixtures/boundary_gap/expected/pr-guidance/exact-line/comments.json",
            labels_json: Some(
                "fixtures/boundary_gap/expected/calibrated-gate/acknowledged-waiver/labels.json",
            ),
            labels: &["ripr-waive"],
            recommendation_calibration: None,
            mutation_calibration: None,
            baseline: None,
        },
        GateFixtureCase {
            name: "baseline-check-existing",
            mode: GateMode::BaselineCheck,
            pr_guidance: "fixtures/boundary_gap/expected/pr-guidance/exact-line/comments.json",
            labels_json: None,
            labels: &[],
            recommendation_calibration: None,
            mutation_calibration: None,
            baseline: Some(
                "fixtures/boundary_gap/expected/calibrated-gate/baseline-check-existing/baseline.json",
            ),
        },
        GateFixtureCase {
            name: "calibrated-high-confidence-new-gap",
            mode: GateMode::CalibratedGate,
            pr_guidance: "fixtures/boundary_gap/expected/pr-guidance/exact-line/comments.json",
            labels_json: None,
            labels: &[],
            recommendation_calibration: Some(
                "fixtures/boundary_gap/expected/recommendation-calibration/recommendation-calibration.json",
            ),
            mutation_calibration: None,
            baseline: Some(
                "fixtures/boundary_gap/expected/calibrated-gate/calibrated-high-confidence-new-gap/baseline.json",
            ),
        },
        GateFixtureCase {
            name: "summary-and-suppressed",
            mode: GateMode::Acknowledgeable,
            pr_guidance: "fixtures/boundary_gap/expected/calibrated-gate/summary-and-suppressed/pr-guidance.json",
            labels_json: None,
            labels: &[],
            recommendation_calibration: None,
            mutation_calibration: None,
            baseline: None,
        },
        GateFixtureCase {
            name: "missing-input",
            mode: GateMode::BaselineCheck,
            pr_guidance: "fixtures/boundary_gap/expected/calibrated-gate/missing-input/missing-comments.json",
            labels_json: None,
            labels: &[],
            recommendation_calibration: None,
            mutation_calibration: None,
            baseline: Some(
                "fixtures/boundary_gap/expected/calibrated-gate/baseline-check-existing/baseline.json",
            ),
        },
        GateFixtureCase {
            name: "calibration-disagreement",
            mode: GateMode::CalibratedGate,
            pr_guidance: "fixtures/boundary_gap/expected/pr-guidance/exact-line/comments.json",
            labels_json: None,
            labels: &[],
            recommendation_calibration: Some(
                "fixtures/boundary_gap/expected/calibrated-gate/calibration-disagreement/recommendation-calibration.json",
            ),
            mutation_calibration: Some(
                "fixtures/boundary_gap/expected/calibrated-gate/calibration-disagreement/mutation-calibration.json",
            ),
            baseline: Some(
                "fixtures/boundary_gap/expected/calibrated-gate/calibration-disagreement/baseline.json",
            ),
        },
    ];

    // Keep one live corpus across the complete matrix.
    let _matrix_fixture = hermetic_gate_fixture_root()?;
    for case in cases {
        let (_fixture_input, input) = case.input()?;
        let mut report = build_gate_decision_report(&input)?;
        report.root = ".".to_string();
        let rendered_json =
            pin_gate_subject_analyzer_version(&render_gate_decision_json(&report)?)?;
        let rendered_md = render_gate_decision_markdown(&report);
        let expected_dir =
            PathBuf::from("fixtures/boundary_gap/expected/calibrated-gate").join(case.name);
        assert_repo_fixture(
            &expected_dir.join("gate-decision.json"),
            &rendered_json,
            &format!("{} JSON", case.name),
        )?;
        assert_repo_fixture(
            &expected_dir.join("gate-decision.md"),
            &rendered_md,
            &format!("{} Markdown", case.name),
        )?;
    }

    Ok(())
}

/// Adversarial baseline-fallback corpus (issue #1934, RIPR-SPEC-0014 §
/// Baseline Comparison): each scenario pins whether a legacy
/// `path:line:static_class` fallback-only match is disclosed (warning +
/// `baseline_match_kind`) or a canonical match stays silent. See
/// `fixtures/gate_baseline_fallback_disclosure/expected/gate-baseline/README.md`.
#[test]
fn baseline_fallback_disclosure_fixture_matrix_matches_checked_outputs() -> Result<(), String> {
    let fixture = hermetic_gate_fixture_root()?;
    let corpus = PathBuf::from("fixtures/gate_baseline_fallback_disclosure/expected/gate-baseline");
    for scenario in [
        "fallback-only-new-canonical",
        "line-moved-canonical-match",
        "two-gaps-one-line-same-class",
        "missing-canonical-identity",
        "mixed-canonical-and-legacy-entries",
    ] {
        let dir = corpus.join(scenario);
        let input = GateEvaluateInput {
            root: fixture.path().to_path_buf(),
            repo_exposure: None,
            pr_guidance: Some(dir.join("pr-guidance.json")),
            gap_ledger: None,
            sarif_policy: None,
            labels_json: None,
            labels: Vec::new(),
            agent_verify: None,
            agent_receipt: None,
            recommendation_calibration: None,
            mutation_calibration: None,
            baseline: Some(dir.join("baseline.json")),
            mode: GateMode::BaselineCheck,
            acknowledgement_labels: Vec::new(),
            exception_policy: None,
            acknowledgements: None,
        };
        let mut report = build_gate_decision_report(&input)?;
        report.root = ".".to_string();
        let rendered_json =
            pin_gate_subject_analyzer_version(&render_gate_decision_json(&report)?)?;
        let rendered_md = render_gate_decision_markdown(&report);
        assert_repo_fixture(
            &dir.join("gate-decision.json"),
            &rendered_json,
            &format!("{scenario} JSON"),
        )?;
        assert_repo_fixture(
            &dir.join("gate-decision.md"),
            &rendered_md,
            &format!("{scenario} Markdown"),
        )?;
    }

    Ok(())
}

#[test]
fn display_path_normalizes_empty_and_dot_prefixed_paths() {
    assert_eq!(display_path(Path::new("")), ".");
    assert_eq!(
        display_path(Path::new("./target/out.json")),
        "target/out.json"
    );
}

// -- coverage-gap tests --

#[test]
fn given_both_pr_guidance_and_gap_ledger_missing_when_evaluated_then_config_error()
-> Result<(), String> {
    let fixture = hermetic_gate_fixture_root()?;
    let input = GateEvaluateInput {
        root: fixture.path().to_path_buf(),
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
        mode: GateMode::VisibleOnly,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };

    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "config_error");
    assert!(gate_decision_should_fail(&report));
    assert!(
        report
            .config_errors
            .iter()
            .any(|error| error.contains("--pr-guidance") && error.contains("--gap-ledger")),
        "expected combined input requirement message, got {:?}",
        report.config_errors,
    );
    Ok(())
}

#[test]
fn given_invalid_gap_ledger_json_when_evaluated_then_config_error_includes_parse_failure()
-> Result<(), String> {
    let dir = temp_dir("gate-gap-ledger-invalid-json")?;
    let gap_ledger = write_temp_json(&dir, "gap-ledger.json", "{not valid json")?;
    let input = GateEvaluateInput {
        root: dir.clone(),
        repo_exposure: None,
        pr_guidance: None,
        gap_ledger: Some(
            gap_ledger
                .strip_prefix(&dir)
                .map_err(|err| err.to_string())?
                .to_path_buf(),
        ),
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode: GateMode::Acknowledgeable,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };

    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "config_error");
    assert!(
        report
            .config_errors
            .iter()
            .any(|error| error.contains("gap decision ledger")
                && error.contains("is invalid")
                && !error.contains("read failed")),
        "expected parse-failure config error, got {:?}",
        report.config_errors,
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn given_unreadable_gap_ledger_when_evaluated_then_config_error_includes_read_failure()
-> Result<(), String> {
    let dir = temp_dir("gate-gap-ledger-unreadable")?;
    let gap_ledger_dir = dir.join("gap-ledger.json");
    fs::create_dir_all(&gap_ledger_dir)
        .map_err(|err| format!("create gap-ledger dir failed: {err}"))?;
    let input = GateEvaluateInput {
        root: dir.clone(),
        repo_exposure: None,
        pr_guidance: None,
        gap_ledger: Some(
            gap_ledger_dir
                .strip_prefix(&dir)
                .map_err(|err| err.to_string())?
                .to_path_buf(),
        ),
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode: GateMode::Acknowledgeable,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };

    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "config_error");
    assert!(
        report
            .config_errors
            .iter()
            .any(|error| error.contains("gap decision ledger") && error.contains("read failed")),
        "expected read-failure config error, got {:?}",
        report.config_errors,
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn given_unreadable_baseline_in_baseline_mode_then_config_error_includes_invalid_baseline()
-> Result<(), String> {
    let dir = temp_dir("gate-baseline-unreadable")?;
    let baseline_dir = dir.join("baseline.json");
    fs::create_dir_all(&baseline_dir)
        .map_err(|err| format!("create baseline dir failed: {err}"))?;
    let (_fixture_input, mut input) = fixture_input(GateMode::BaselineCheck)?;
    input.baseline = Some(baseline_dir);

    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "config_error");
    assert!(
        report
            .config_errors
            .iter()
            .any(|error| error.contains("required baseline") && error.contains("is invalid")),
        "expected required-baseline-invalid config error, got {:?}",
        report.config_errors,
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn given_recommendation_calibration_with_unknown_outcome_then_confidence_effect_is_unknown()
-> Result<(), String> {
    let dir = temp_dir("gate-recommendation-unknown-outcome")?;
    let baseline = write_temp_json(&dir, "baseline.json", r#"{"decisions":[]}"#)?;
    let recommendation = write_temp_json(
        &dir,
        "recommendation.json",
        r#"{
              "recommendations": [
                {
                  "id": "ripr-review-8f7fa8644fd12280",
                  "calibration": {"outcome": "novel-outcome"}
                }
              ]
            }"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::CalibratedGate)?;
    input.baseline = Some(baseline);
    input.recommendation_calibration = Some(recommendation);

    let report = build_gate_decision_report(&input)?;
    assert_eq!(
        report.decisions[0]
            .evidence
            .recommendation_calibration
            .confidence_effect,
        "unknown"
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn given_mutation_calibration_with_unknown_outcome_then_confidence_effect_is_unknown()
-> Result<(), String> {
    let dir = temp_dir("gate-mutation-unknown-outcome")?;
    let baseline = write_temp_json(&dir, "baseline.json", r#"{"decisions":[]}"#)?;
    let mutation = write_temp_json(
        &dir,
        "mutation.json",
        r#"{
              "schema_version": "0.3",
              "metrics": {"matched_total": 1},
              "matches": [
                {
                  "static": {"seam_id": "8f7fa8644fd12280"},
                  "runtime": {"runtime_outcome": "novel-mutation-outcome"}
                }
              ]
            }"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::CalibratedGate)?;
    input.baseline = Some(baseline);
    input.mutation_calibration = Some(mutation);

    let report = build_gate_decision_report(&input)?;
    assert_eq!(
        report.decisions[0]
            .evidence
            .mutation_calibration
            .confidence_effect,
        "unknown"
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn given_mutation_calibration_match_without_outcome_then_confidence_effect_is_not_used()
-> Result<(), String> {
    let dir = temp_dir("gate-mutation-missing-outcome")?;
    let baseline = write_temp_json(&dir, "baseline.json", r#"{"decisions":[]}"#)?;
    let mutation = write_temp_json(
        &dir,
        "mutation.json",
        r#"{
              "schema_version": "0.3",
              "metrics": {"matched_total": 1},
              "matches": [
                {
                  "static": {"seam_id": "8f7fa8644fd12280"},
                  "runtime": {}
                }
              ]
            }"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::CalibratedGate)?;
    input.baseline = Some(baseline);
    input.mutation_calibration = Some(mutation);

    let report = build_gate_decision_report(&input)?;
    assert_eq!(
        report.decisions[0]
            .evidence
            .mutation_calibration
            .confidence_effect,
        "not_used"
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn given_mutation_calibration_match_without_seam_id_then_match_is_skipped() -> Result<(), String> {
    let dir = temp_dir("gate-mutation-no-seam-id")?;
    let baseline = write_temp_json(&dir, "baseline.json", r#"{"decisions":[]}"#)?;
    let mutation = write_temp_json(
        &dir,
        "mutation.json",
        r#"{
              "schema_version": "0.3",
              "metrics": {"matched_total": 1},
              "matches": [
                {
                  "static": {},
                  "runtime": {"runtime_outcome": "missed"}
                }
              ]
            }"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::CalibratedGate)?;
    input.baseline = Some(baseline);
    input.mutation_calibration = Some(mutation);

    let report = build_gate_decision_report(&input)?;
    assert_eq!(
        report.decisions[0]
            .evidence
            .mutation_calibration
            .confidence_effect,
        "not_used",
        "match without seam_id must not populate the mutation calibration index",
    );
    assert_eq!(report.status, "advisory");
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn given_guidance_with_recommended_file_only_then_recommended_test_is_file_path()
-> Result<(), String> {
    let dir = temp_dir("gate-recommended-file-only")?;
    let guidance = write_temp_json(
        &dir,
        "comments.json",
        r#"{
              "schema_version": "0.1",
              "tool": "ripr",
              "status": "advisory",
              "summary": {"unchanged_tests": true},
              "comments": [
                {
                  "id": "ripr-review-file-only",
                  "seam_id": "file-only-seam",
                  "grip_class": "weakly_gripped",
                  "severity": "warning",
                  "missing_discriminator": "amount == discount_threshold",
                  "placement": {"path": "src/pricing.rs", "line": 88},
                  "suggested_test": {
                    "recommended_file": "tests/pricing.rs",
                    "candidate_values": ["amount == discount_threshold"]
                  }
                }
              ],
              "summary_only": [],
              "suppressed": []
            }"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::VisibleOnly)?;
    input.root = dir.clone();
    input.pr_guidance = Some(
        guidance
            .strip_prefix(&dir)
            .map_err(|err| err.to_string())?
            .to_path_buf(),
    );

    let report = build_gate_decision_report(&input)?;
    assert_eq!(
        report.decisions[0].evidence.recommended_test.as_deref(),
        Some("tests/pricing.rs"),
        "with no near_test the recommended file alone becomes the recommended test path",
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn given_candidate_without_any_identity_then_baseline_identity_uses_path_line_class_fallback() {
    let candidate = GateCandidate {
        source: "pr_guidance".to_string(),
        source_id: String::new(),
        gap_id: None,
        gap_kind: None,
        canonical_gap_id: None,
        check_gap_id: None,
        seam_id: None,
        gap_state: None,
        static_class: Some("weakly_gripped".to_string()),
        severity: Some("warning".to_string()),
        placement: GatePlacement {
            path: Some("src/pricing.rs".to_string()),
            line: Some(88),
        },
        missing_discriminator: None,
        route_facts: GateRouteFacts::default(),
        assertion_shape: None,
        candidate_values: Vec::new(),
        recommended_test: None,
        repair_route: None,
        verification_commands: Vec::new(),
        nearby_test_changed: false,
        suppressed: false,
        configured_off: false,
        suppression_reason: None,
        suppression_detail: None,
        summary_reason: None,
        why_not_actionable: None,
        gap_ledger_gate_candidate: false,
        gap_ledger_gate_reason: None,
        gap_ledger_safe_gate_predicate: false,
    };

    assert_eq!(
        baseline_identity(&candidate).as_deref(),
        Some("src/pricing.rs:88:weakly_gripped"),
        "fallback identity must encode file:line:class when no stable id exists",
    );

    let mut without_class = candidate.clone();
    without_class.static_class = None;
    assert_eq!(
        baseline_identity(&without_class).as_deref(),
        Some("src/pricing.rs:88:unknown"),
        "fallback identity tags missing class as `unknown`",
    );

    let mut without_placement = candidate;
    without_placement.placement = GatePlacement {
        path: None,
        line: None,
    };
    assert!(
        baseline_identity(&without_placement).is_none(),
        "without placement or id the fallback cannot synthesize an identity",
    );
}

#[test]
fn given_calibrated_gate_with_mutation_keeps_advisory_then_gate_reason_cites_mutation_calibration()
-> Result<(), String> {
    let dir = temp_dir("gate-mutation-keeps-advisory-reason")?;
    let baseline = write_temp_json(&dir, "baseline.json", r#"{"decisions":[]}"#)?;
    let mutation = write_temp_json(
        &dir,
        "mutation.json",
        r#"{
              "schema_version": "0.3",
              "metrics": {"matched_total": 1},
              "matches": [
                {
                  "static": {"seam_id": "8f7fa8644fd12280"},
                  "runtime": {"runtime_outcome": "caught"}
                }
              ]
            }"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::CalibratedGate)?;
    input.baseline = Some(baseline);
    input.mutation_calibration = Some(mutation);

    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "advisory");
    assert_eq!(report.decisions[0].decision, "advisory");
    assert!(
        report.decisions[0]
            .gate_reason
            .contains("imported mutation calibration keeps this candidate advisory"),
        "expected mutation-calibration advisory reason, got {:?}",
        report.decisions[0].gate_reason,
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn given_calibrated_gate_without_any_calibration_then_gate_reason_names_the_missing_input()
-> Result<(), String> {
    let dir = temp_dir("gate-calibrated-no-calibration-default")?;
    let baseline = write_temp_json(&dir, "baseline.json", r#"{"decisions":[]}"#)?;
    let (_fixture_input, mut input) = fixture_input(GateMode::CalibratedGate)?;
    input.baseline = Some(baseline);

    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "advisory");
    assert_eq!(report.decisions[0].decision, "advisory");
    let reason = &report.decisions[0].gate_reason;
    assert!(
        reason.contains("no calibration result was supplied")
            && reason.contains("`--recommendation-calibration PATH`")
            && reason.contains("`--mutation-calibration PATH`")
            && reason.contains("`--mode baseline-check`"),
        "with neither calibration available the reason names both inputs, got {reason:?}",
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn given_gap_ledger_record_with_eligible_projection_but_unsafe_predicate_then_reason_cites_predicate()
-> Result<(), String> {
    let dir = temp_dir("gate-gap-ledger-unsafe-predicate")?;
    let gap_ledger = write_temp_json(
        &dir,
        "gap-ledger.json",
        r#"{
              "gap_records": [
                {
                  "gap_id": "gap:pricing",
                  "source_currentness": "candidate_current",
                  "canonical_gap_id": "pricing::discount::unsafe",
                  "kind": "MissingBoundaryAssertion",
                  "language": "rust",
                  "language_status": "stable",
                  "scope": "pr_local",
                  "evidence_class": "weakly_exposed",
                  "gap_state": "actionable",
                  "policy_state": "new",
                  "repairability": "repairable",
                  "repair_route": {
                    "route_kind": "AddBoundaryAssertion",
                    "target_file": "tests/pricing.rs",
                    "related_test": "tests/pricing.rs::above_threshold_gets_discount",
                    "assertion_shape": "assert_eq!(price(threshold), discounted)",
                    "changed_behavior": "amount == discount_threshold"
                  },
                  "anchor": {
                    "file": "src/pricing.rs",
                    "line": 88,
                    "owner": "price",
                    "dedupe_fingerprint": "gap:pricing"
                  },
                  "projection_eligibility": {
                    "gate_candidate": {
                      "eligible": true,
                      "reason": "new_repairable_pr_local_gap"
                    }
                  },
                  "verification_commands": ["cargo xtask fixtures boundary_gap"],
                  "safe_gate_predicate": {
                    "policy_target_enabled": false,
                    "suppressed": false,
                    "waived": false,
                    "acknowledged_only": false,
                    "baseline_known": false,
                    "preview_language": false,
                    "static_unknown_only": false
                  }
                }
              ]
            }"#,
    )?;
    let input = GateEvaluateInput {
        root: dir.clone(),
        repo_exposure: None,
        pr_guidance: None,
        gap_ledger: Some(
            gap_ledger
                .strip_prefix(&dir)
                .map_err(|err| err.to_string())?
                .to_path_buf(),
        ),
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode: GateMode::Acknowledgeable,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };

    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.decisions[0].decision, "not_applicable");
    assert!(
        report.decisions[0]
            .gate_reason
            .contains("safe gate predicate"),
        "expected safe-gate-predicate reason, got {:?}",
        report.decisions[0].gate_reason,
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn given_gap_ledger_record_with_safe_predicate_but_missing_anchor_then_reason_cites_anchor()
-> Result<(), String> {
    let dir = temp_dir("gate-gap-ledger-missing-anchor")?;
    let gap_ledger = write_temp_json(
        &dir,
        "gap-ledger.json",
        r#"{
              "gap_records": [
                {
                  "gap_id": "gap:pricing",
                  "source_currentness": "candidate_current",
                  "canonical_gap_id": "pricing::discount::no_anchor",
                  "kind": "MissingBoundaryAssertion",
                  "language": "rust",
                  "language_status": "stable",
                  "scope": "pr_local",
                  "evidence_class": "weakly_exposed",
                  "gap_state": "actionable",
                  "policy_state": "new",
                  "repairability": "repairable",
                  "repair_route": {
                    "route_kind": "AddBoundaryAssertion",
                    "target_file": "tests/pricing.rs",
                    "related_test": "tests/pricing.rs::above_threshold_gets_discount",
                    "assertion_shape": "assert_eq!(price(threshold), discounted)",
                    "changed_behavior": "amount == discount_threshold"
                  },
                  "projection_eligibility": {
                    "gate_candidate": {
                      "eligible": true,
                      "reason": "new_repairable_pr_local_gap"
                    }
                  },
                  "verification_commands": ["cargo xtask fixtures boundary_gap"],
                  "safe_gate_predicate": {
                    "policy_target_enabled": true,
                    "suppressed": false,
                    "waived": false,
                    "acknowledged_only": false,
                    "baseline_known": false,
                    "preview_language": false,
                    "static_unknown_only": false
                  }
                }
              ]
            }"#,
    )?;
    let input = GateEvaluateInput {
        root: dir.clone(),
        repo_exposure: None,
        pr_guidance: None,
        gap_ledger: Some(
            gap_ledger
                .strip_prefix(&dir)
                .map_err(|err| err.to_string())?
                .to_path_buf(),
        ),
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode: GateMode::Acknowledgeable,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };

    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.decisions[0].decision, "not_applicable");
    assert!(
        report.decisions[0]
            .gate_reason
            .contains("stable file and line anchor"),
        "expected missing-anchor reason, got {:?}",
        report.decisions[0].gate_reason,
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn given_gap_ledger_record_without_typed_seam_identity_then_baseline_check_fails_closed()
-> Result<(), String> {
    let dir = temp_dir("gate-gap-ledger-baseline-check-new")?;
    let legacy = legacy_gap_ledger_json()?;
    let gap_ledger = write_temp_json(&dir, "gap-ledger.json", &legacy)?;
    let baseline = write_temp_json(&dir, "baseline.json", r#"{"decisions":[]}"#)?;
    let input = GateEvaluateInput {
        root: dir.clone(),
        repo_exposure: None,
        pr_guidance: None,
        gap_ledger: Some(
            gap_ledger
                .strip_prefix(&dir)
                .map_err(|err| err.to_string())?
                .to_path_buf(),
        ),
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: Some(
            baseline
                .strip_prefix(&dir)
                .map_err(|err| err.to_string())?
                .to_path_buf(),
        ),
        mode: GateMode::BaselineCheck,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };

    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.status, "advisory");
    assert_eq!(report.decisions[0].decision, "advisory");
    assert_eq!(report.decisions[0].source, "gap_decision_ledger");
    assert!(
        report.decisions[0]
            .gate_reason
            .contains("incomplete_repair_route"),
        "expected fail-closed route reason, got {:?}",
        report.decisions[0].gate_reason,
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn given_class_not_policy_eligible_with_concrete_guidance_then_reason_cites_class_or_placement_scope()
-> Result<(), String> {
    let dir = temp_dir("gate-class-not-policy-eligible")?;
    let guidance = write_temp_json(
        &dir,
        "comments.json",
        r#"{
              "schema_version": "0.1",
              "tool": "ripr",
              "status": "advisory",
              "summary": {"unchanged_tests": true},
              "comments": [
                {
                  "id": "ripr-review-ungrippable",
                  "seam_id": "ungrippable-seam",
                  "grip_class": "off_seam",
                  "severity": "warning",
                  "missing_discriminator": "amount == discount_threshold",
                  "placement": {"path": "src/pricing.rs", "line": 88},
                  "suggested_test": {
                    "candidate_values": ["amount == discount_threshold"],
                    "near_test": "above_threshold_gets_discount"
                  }
                }
              ],
              "summary_only": [],
              "suppressed": []
            }"#,
    )?;
    let (_fixture_input, mut input) = fixture_input(GateMode::Acknowledgeable)?;
    input.root = dir.clone();
    input.pr_guidance = Some(
        guidance
            .strip_prefix(&dir)
            .map_err(|err| err.to_string())?
            .to_path_buf(),
    );

    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.decisions[0].decision, "advisory");
    assert!(
        report.decisions[0]
            .gate_reason
            .contains("policy-eligible class or placement scope"),
        "expected policy-eligible-class fallthrough reason, got {:?}",
        report.decisions[0].gate_reason,
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn given_read_json_value_pointed_at_directory_then_error_describes_non_not_found_failure()
-> Result<(), String> {
    let dir = temp_dir("gate-read-json-dir")?;
    let target_dir = dir.join("not-a-file.json");
    fs::create_dir_all(&target_dir).map_err(|err| format!("create dir failed: {err}"))?;
    let display = PathBuf::from("not-a-file.json");

    let result = read_json_value_with_display(&target_dir, &display);

    let error = match result {
        Ok(_) => return Err("reading a directory must fail".to_string()),
        Err(error) => error,
    };
    assert!(
        error.starts_with("read not-a-file.json failed:") && !error.contains("not found"),
        "expected non-not-found read error, got {error}",
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

// -- #1037 regression: structurally-invalid pr-guidance must be config_error --

#[test]
fn given_non_guidance_json_object_when_gate_evaluated_then_config_error_not_advisory()
-> Result<(), String> {
    let dir = temp_dir("gate-invalid-guidance-schema")?;
    let bad = write_temp_json(&dir, "bad.json", r#"{"not":"guidance"}"#)?;
    let input = GateEvaluateInput {
        root: dir.clone(),
        repo_exposure: None,
        pr_guidance: Some(
            bad.strip_prefix(&dir)
                .map_err(|err| err.to_string())?
                .to_path_buf(),
        ),
        gap_ledger: None,
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode: GateMode::VisibleOnly,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };

    let report = build_gate_decision_report(&input)?;

    assert_eq!(
        report.status, "config_error",
        "a non-guidance JSON object must produce config_error, not advisory; got {:?}",
        report.status,
    );
    assert!(
        gate_decision_should_fail(&report),
        "gate_decision_should_fail must be true for config_error",
    );
    assert!(
        report.config_errors.iter().any(|error| {
            error.contains("bad.json")
                && error.contains("not a recognized review-comments guidance document")
        }),
        "config_errors must name the defect and the file path, got {:?}",
        report.config_errors,
    );
    assert!(
        report.decisions.is_empty(),
        "no decisions must be emitted for a config_error guidance doc",
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

// -- #4723 regression: guidance must come from `ripr review-comments` --

#[test]
fn given_guidance_without_ripr_producer_marker_or_known_status_when_gate_evaluated_then_config_error()
-> Result<(), String> {
    let cases = [
        (
            "stub.json",
            r#"{"schema_version":"x","comments":[]}"#,
            "missing required field `tool`",
        ),
        (
            "other-tool.json",
            r#"{"schema_version":"0.1","tool":"not-ripr","status":"advisory","comments":[]}"#,
            "field `tool` is \"not-ripr\"",
        ),
        (
            "unknown-status.json",
            r#"{"schema_version":"0.1","tool":"ripr","status":"passed","comments":[]}"#,
            "field `status` is \"passed\"",
        ),
        (
            "no-status.json",
            r#"{"schema_version":"0.1","tool":"ripr","comments":[]}"#,
            "missing required field `status`",
        ),
    ];
    for (name, contents, expected_defect) in cases {
        let dir = temp_dir("gate-non-ripr-guidance")?;
        let guidance = write_temp_json(&dir, name, contents)?;
        let input = GateEvaluateInput {
            root: dir.clone(),
            repo_exposure: None,
            pr_guidance: Some(
                guidance
                    .strip_prefix(&dir)
                    .map_err(|err| err.to_string())?
                    .to_path_buf(),
            ),
            gap_ledger: None,
            sarif_policy: None,
            labels_json: None,
            labels: Vec::new(),
            agent_verify: None,
            agent_receipt: None,
            recommendation_calibration: None,
            mutation_calibration: None,
            baseline: None,
            mode: GateMode::Acknowledgeable,
            acknowledgement_labels: Vec::new(),
            exception_policy: None,
            acknowledgements: None,
        };

        let report = build_gate_decision_report(&input)?;

        assert_eq!(
            report.status, "config_error",
            "{name}: a document that is not ripr review-comments output must be config_error, got {:?}",
            report.status,
        );
        assert!(gate_decision_should_fail(&report), "{name}: must fail");
        assert!(
            report.config_errors.iter().any(|error| error.contains(name)
                && error.contains("not a recognized review-comments guidance document")
                && error.contains(expected_defect)),
            "{name}: config_errors must name the file and `{expected_defect}`, got {:?}",
            report.config_errors,
        );
        ignore_remove_dir_all(dir);
    }
    Ok(())
}

#[test]
fn given_valid_guidance_doc_with_zero_findings_when_gate_evaluated_then_advisory_not_config_error()
-> Result<(), String> {
    let dir = temp_dir("gate-empty-guidance")?;
    let guidance = write_temp_json(
        &dir,
        "comments.json",
        r#"{
              "schema_version": "0.1",
              "tool": "ripr",
              "status": "advisory",
              "summary": {"unchanged_tests": true},
              "comments": [],
              "summary_only": [],
              "suppressed": []
            }"#,
    )?;
    let input = GateEvaluateInput {
        root: dir.clone(),
        repo_exposure: None,
        pr_guidance: Some(
            guidance
                .strip_prefix(&dir)
                .map_err(|err| err.to_string())?
                .to_path_buf(),
        ),
        gap_ledger: None,
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode: GateMode::VisibleOnly,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };

    let report = build_gate_decision_report(&input)?;

    assert!(
        report.config_errors.is_empty(),
        "a valid empty guidance doc must produce no config_errors, got {:?}",
        report.config_errors,
    );
    assert!(
        report.status == "pass" || report.status == "advisory",
        "a valid empty guidance doc must yield pass or advisory, got {:?}",
        report.status,
    );
    assert!(
        !gate_decision_should_fail(&report),
        "gate_decision_should_fail must be false for a genuinely clean guidance doc",
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

// -- #1217 GAP 1 regression: well-formed error packet must fail-closed --

#[test]
fn given_well_formed_error_status_packet_when_gate_evaluated_then_config_error_not_pass()
-> Result<(), String> {
    // Repro: `ripr review-comments` crashes → xtask writes a structurally-valid
    // packet with `status:"error"` and `warnings:[{kind:"tool_error"}]`.
    // Before the fix, gate evaluate read the empty `comments` array, found
    // zero candidates, and returned exit 0 / status=pass — a fake-clean.
    let dir = temp_dir("gate-error-packet")?;
    let packet = write_temp_json(
        &dir,
        "error-packet.json",
        r#"{
              "schema_version": "0.1",
              "tool": "ripr",
              "status": "error",
              "root": ".",
              "base": "origin/main",
              "head": "HEAD",
              "mode": "fast",
              "rendering_limits": {"max_inline_comments": 0, "max_summary_items": 0},
              "summary": {"comments": 0, "summary_only": 0, "suppressed": 0, "unchanged_tests": true},
              "comments": [],
              "summary_only": [],
              "suppressed": [],
              "warnings": [{"kind": "tool_error", "message": "ripr exited with status 1", "path": null}],
              "limits_note": "Review guidance generation is advisory. The producer did not complete, so no comments are emitted."
            }"#,
    )?;
    let input = GateEvaluateInput {
        root: dir.clone(),
        repo_exposure: None,
        pr_guidance: Some(
            packet
                .strip_prefix(&dir)
                .map_err(|err| err.to_string())?
                .to_path_buf(),
        ),
        gap_ledger: None,
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode: GateMode::Acknowledgeable,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };

    let report = build_gate_decision_report(&input)?;

    assert_eq!(
        report.status, "config_error",
        "a well-formed error-status packet must produce config_error, not pass; got {:?}",
        report.status,
    );
    assert!(
        gate_decision_should_fail(&report),
        "gate_decision_should_fail must be true for a crashed-producer error packet",
    );
    assert!(
        report.config_errors.iter().any(|e| {
            e.contains("error-packet.json") && e.contains("producer did not complete")
        }),
        "config_errors must name the file and the producer-incomplete reason, got {:?}",
        report.config_errors,
    );
    assert!(
        report.decisions.is_empty(),
        "no decisions must be emitted for a crashed-producer config_error",
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

// -- #1217 GAP 2 regression: cap-demoted weakly_exposed/warning stays blocking --

#[test]
fn given_cap_demoted_summary_only_gap_when_gate_evaluated_then_blocking_not_advisory()
-> Result<(), String> {
    // Repro: 3 exposed/info items fill the inline-comment cap; a genuine
    // weakly_exposed/warning gap lands in summary_only with
    // summary_reason=inline_comment_cap_reached.  Before the fix the gate
    // excluded ALL summary_only items via `source != "summary_only"`, so the
    // fourth gap was advisory (exit 0) even though the identical item in an
    // inline slot would have been blocking (exit 2).
    let dir = temp_dir("gate-cap-demoted")?;
    let guidance = write_temp_json(
        &dir,
        "cap-demoted.json",
        r#"{
              "schema_version": "0.1",
              "tool": "ripr",
              "status": "advisory",
              "summary": {"unchanged_tests": true},
              "comments": [
                {
                  "id": "inline-1",
                  "seam_id": "inline-seam-1",
                  "grip_class": "weakly_exposed",
                  "severity": "info",
                  "missing_discriminator": "boundary_a",
                  "placement": {"path": "src/a.rs", "line": 10}
                },
                {
                  "id": "inline-2",
                  "seam_id": "inline-seam-2",
                  "grip_class": "weakly_exposed",
                  "severity": "info",
                  "missing_discriminator": "boundary_b",
                  "placement": {"path": "src/b.rs", "line": 20}
                },
                {
                  "id": "inline-3",
                  "seam_id": "inline-seam-3",
                  "grip_class": "weakly_exposed",
                  "severity": "info",
                  "missing_discriminator": "boundary_c",
                  "placement": {"path": "src/c.rs", "line": 30}
                }
              ],
              "summary_only": [
                {
                  "id": "cap-demoted-gap",
                  "seam_id": "cap-demoted-seam",
                  "canonical_gap_id": "gap:cap-demoted",
                  "gap_state": "actionable",
                  "grip_class": "weakly_exposed",
                  "severity": "warning",
                  "owner": "d::changed_caller",
                  "seam": {
                    "expression": "changed_caller emits real_blocker_value",
                    "file": "src/d.rs",
                    "line": 40
                  },
                  "missing_discriminator": "real_blocker_value",
                  "placement": {"path": "src/d.rs", "line": 40},
                  "suggested_test": {
                    "intent": "Add one focused discriminator test.",
                    "related_test": {
                      "name": "changed_caller_observes_value",
                      "file": "tests/d.rs",
                      "line": 12
                    }
                  },
                  "llm_guidance": {
                    "command": "ripr agent brief --root . --seam-id cap-demoted-seam --json",
                    "prompt": "Exercise d::changed_caller and assert real_blocker_value.",
                    "verify_command": "cargo test -p d changed_caller_observes_value"
                  },
                  "receipt_command": "ripr receipt write --gap gap:cap-demoted",
                  "summary_reason": "inline_comment_cap_reached"
                }
              ],
              "suppressed": []
            }"#,
    )?;
    let input = GateEvaluateInput {
        root: dir.clone(),
        repo_exposure: None,
        pr_guidance: Some(
            guidance
                .strip_prefix(&dir)
                .map_err(|err| err.to_string())?
                .to_path_buf(),
        ),
        gap_ledger: None,
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode: GateMode::Acknowledgeable,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };

    let report = build_gate_decision_report(&input)?;

    assert!(
        report.summary.blocking >= 1,
        "cap-demoted weakly_exposed/warning gap must count as blocking (>=1), got summary {:?}",
        report.summary,
    );
    assert_eq!(
        report.status, "blocked",
        "gate status must be 'blocked' when a cap-demoted block-eligible gap is present; got {:?}",
        report.status,
    );
    assert!(
        gate_decision_should_fail(&report),
        "gate_decision_should_fail must be true when a cap-demoted gap is block-eligible",
    );
    // The cap-demoted item must be the blocking decision.
    let cap_decision = report
        .decisions
        .iter()
        .find(|d| d.source_id == "cap-demoted-gap")
        .ok_or_else(|| "cap-demoted-gap decision not found".to_string())?;
    assert_eq!(
        cap_decision.decision, "blocking",
        "the cap-demoted gap must resolve to 'blocking', got {:?}",
        cap_decision.decision,
    );
    ignore_remove_dir_all(dir);
    Ok(())
}

// -- RIPR-SPEC-0111: new_unsuppressed receipt field --

/// Advisory candidates ARE counted in `new_unsuppressed.count` even when
/// `summary.blocking == 0`. In visible-only mode every policy-eligible
/// candidate is advisory (never blocking), so if the count equalled
/// `summary.blocking` it would always be 0 — a broken invariant.
#[test]
fn new_unsuppressed_counts_advisory_policy_eligible_candidates_not_just_blocking()
-> Result<(), String> {
    // visible-only: the standard fixture has 1 policy-eligible candidate
    // that will become "advisory" (not "blocking").
    let (_fixture_input, input) = fixture_input(GateMode::VisibleOnly)?;
    let report = build_gate_decision_report(&input)?;
    // Baseline assertion: blocking is 0 (visible-only never blocks).
    assert_eq!(
        report.summary.blocking, 0,
        "visible-only must have blocking=0; got {:?}",
        report.summary,
    );
    // The honesty check: count > blocking because advisory items are included.
    assert!(
        report.new_unsuppressed.count > report.summary.blocking as u64,
        "new_unsuppressed.count ({}) must be > summary.blocking ({}) in visible-only because advisory items are included",
        report.new_unsuppressed.count,
        report.summary.blocking,
    );
    assert_eq!(
        report.new_unsuppressed.basis.as_deref(),
        Some("diff"),
        "visible-only mode must use basis=diff",
    );
    assert!(
        report.new_unsuppressed.reason.is_none(),
        "no reason expected for clean diff run",
    );
    Ok(())
}

#[test]
fn new_unsuppressed_excludes_advisory_candidates_with_incomplete_repair_routes()
-> Result<(), String> {
    let dir = temp_dir("gate-incomplete-route-count")?;
    let source = read_repo_fixture(Path::new(
        "fixtures/boundary_gap/expected/pr-guidance/exact-line/comments.json",
    ))?;
    let mut guidance: Value = serde_json::from_str(&source)
        .map_err(|err| format!("parse current PR-guidance fixture: {err}"))?;
    let verify = guidance
        .pointer_mut("/comments/0/llm_guidance/verify_command")
        .ok_or_else(|| "current PR-guidance fixture lacks verify command".to_string())?;
    *verify = Value::Null;
    let guidance_text = serde_json::to_string_pretty(&guidance)
        .map_err(|err| format!("render incomplete PR guidance: {err}"))?;
    let guidance_path = write_temp_json(&dir, "comments.json", &guidance_text)?;
    let (_fixture_input, mut input) = fixture_input(GateMode::Acknowledgeable)?;
    input.root = dir.clone();
    input.pr_guidance = Some(
        guidance_path
            .strip_prefix(&dir)
            .map_err(|err| err.to_string())?
            .to_path_buf(),
    );

    let report = build_gate_decision_report(&input)?;
    let decision = report
        .decisions
        .first()
        .ok_or_else(|| "expected one incomplete gate decision".to_string())?;

    if decision.decision != "advisory" {
        return Err(format!(
            "incomplete route must stay advisory, got {}",
            decision.decision
        ));
    }
    if decision
        .repair_route
        .limitation
        .as_ref()
        .map(|item| item.kind)
        != Some("incomplete_repair_route")
    {
        return Err("incomplete route must name its limitation".to_string());
    }
    if report.new_unsuppressed.count != 0 {
        return Err(format!(
            "incomplete route must not count as new policy-eligible debt, got {}",
            report.new_unsuppressed.count
        ));
    }

    ignore_remove_dir_all(dir);
    Ok(())
}

/// A card read against its diff offers no receipt, because the receipt reads
/// the head source alone (#20561). Its route is complete without one, so the
/// gate decides it as before; the same card without the marker stays limited.
#[test]
fn a_card_read_against_its_diff_has_a_complete_route_without_a_receipt() -> Result<(), String> {
    let source = read_repo_fixture(Path::new(
        "fixtures/boundary_gap/expected/pr-guidance/exact-line/comments.json",
    ))?;
    for (label, read_from, limited) in [
        ("gate-diff-read-route", Some("diff"), false),
        ("gate-no-receipt-route", None, true),
    ] {
        let dir = temp_dir(label)?;
        let mut guidance: Value = serde_json::from_str(&source)
            .map_err(|err| format!("parse current PR-guidance fixture: {err}"))?;
        let card = guidance
            .pointer_mut("/comments/0")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| "current PR-guidance fixture lacks a card".to_string())?;
        if card.remove("receipt_command").is_none() {
            return Err("current PR-guidance fixture lacks a receipt command".to_string());
        }
        if let Some(read_from) = read_from {
            card.insert("boundary_read_from".to_string(), Value::from(read_from));
        }
        let guidance_text = serde_json::to_string_pretty(&guidance)
            .map_err(|err| format!("render PR guidance: {err}"))?;
        let guidance_path = write_temp_json(&dir, "comments.json", &guidance_text)?;
        let (_fixture_input, mut input) = fixture_input(GateMode::Acknowledgeable)?;
        input.root = dir.clone();
        input.pr_guidance = Some(
            guidance_path
                .strip_prefix(&dir)
                .map_err(|err| err.to_string())?
                .to_path_buf(),
        );

        let report = build_gate_decision_report(&input)?;
        let decision = report
            .decisions
            .first()
            .ok_or_else(|| format!("{label}: expected one gate decision"))?;
        let missing = decision
            .repair_route
            .limitation
            .as_ref()
            .map(|limitation| limitation.missing_fields.clone())
            .unwrap_or_default();
        let expected_missing: Vec<String> = if limited {
            vec!["receipt_command".to_string()]
        } else {
            Vec::new()
        };
        if missing != expected_missing {
            return Err(format!("{label}: unexpected missing fields {missing:?}"));
        }
        if (report.new_unsuppressed.count == 0) != limited {
            return Err(format!(
                "{label}: unexpected policy-eligible count {}",
                report.new_unsuppressed.count
            ));
        }
        ignore_remove_dir_all(dir);
    }
    Ok(())
}

/// `config_error` MUST produce `basis=null, count=0, reason=<disclosure>`.
/// This is the fail-closed sentinel: count=0 on analysis failure must NOT
/// look like a clean pass to a downstream thresholder.
#[test]
fn new_unsuppressed_config_error_produces_null_basis_and_zero_count_with_reason()
-> Result<(), String> {
    // Use calibrated-gate mode without a baseline: guaranteed config_error.
    let (_fixture_input, input) = fixture_input(GateMode::CalibratedGate)?;
    let report = build_gate_decision_report(&input)?;
    assert_eq!(
        report.status, "config_error",
        "expected config_error status, got {:?}",
        report.status,
    );
    // Fail-closed check.
    assert!(
        report.new_unsuppressed.basis.is_none(),
        "config_error must produce basis=null (fail-closed), got {:?}",
        report.new_unsuppressed.basis,
    );
    assert_eq!(
        report.new_unsuppressed.count, 0,
        "config_error must produce count=0 (fail-closed), got {}",
        report.new_unsuppressed.count,
    );
    assert!(
        report.new_unsuppressed.reason.is_some(),
        "config_error must disclose reason (not a fake-zero clean), got None",
    );
    let reason = report.new_unsuppressed.reason.as_deref().unwrap_or("");
    assert!(
        reason.contains("analysis did not run"),
        "reason must start with 'analysis did not run', got {:?}",
        reason,
    );
    Ok(())
}

/// #3742 class (b): matrix evaluations must not root at the live
/// repository, where ambient generated state (a producer canonical delta
/// under `target/ripr/pr/`) silently changes decisions and receipt fields.
/// The report must echo a hermetic root, never the workspace root.
#[test]
fn gate_matrix_evaluations_root_outside_the_live_repo() -> Result<(), String> {
    let (_fixture_input, input) = fixture_input(GateMode::Acknowledgeable)?;
    let report = build_gate_decision_report(&input)?;
    assert_eq!(report.decisions.len(), 1);
    assert_ne!(
        report.root,
        repo_root().display().to_string().replace('\\', "/"),
        "matrix evaluation leaked the live repo root"
    );
    Ok(())
}

pub(super) fn fixture_input(
    mode: GateMode,
) -> Result<(Arc<HermeticGateFixture>, GateEvaluateInput), String> {
    // #3742 class (b): matrix evaluations root at a hermetic corpus copy,
    // never the live repo, so ambient generated state cannot leak into
    // decisions or receipt fields. Relative input strings are unchanged
    // because the copy preserves the corpus layout.
    let fixture = hermetic_gate_fixture_root()?;
    let input = GateEvaluateInput {
        root: fixture.path().to_path_buf(),
        repo_exposure: None,
        pr_guidance: Some(PathBuf::from(
            "fixtures/boundary_gap/expected/pr-guidance/exact-line/comments.json",
        )),
        gap_ledger: None,
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };
    Ok((fixture, input))
}

struct GateFixtureCase {
    name: &'static str,
    mode: GateMode,
    pr_guidance: &'static str,
    labels_json: Option<&'static str>,
    labels: &'static [&'static str],
    recommendation_calibration: Option<&'static str>,
    mutation_calibration: Option<&'static str>,
    baseline: Option<&'static str>,
}

impl GateFixtureCase {
    fn input(&self) -> Result<(Arc<HermeticGateFixture>, GateEvaluateInput), String> {
        let fixture = hermetic_gate_fixture_root()?;
        let input = GateEvaluateInput {
            root: fixture.path().to_path_buf(),
            repo_exposure: None,
            pr_guidance: Some(PathBuf::from(self.pr_guidance)),
            gap_ledger: None,
            sarif_policy: None,
            labels_json: self.labels_json.map(PathBuf::from),
            labels: self
                .labels
                .iter()
                .map(|label| (*label).to_string())
                .collect(),
            agent_verify: None,
            agent_receipt: None,
            recommendation_calibration: self.recommendation_calibration.map(PathBuf::from),
            mutation_calibration: self.mutation_calibration.map(PathBuf::from),
            baseline: self.baseline.map(PathBuf::from),
            mode: self.mode,
            acknowledgement_labels: Vec::new(),
            exception_policy: None,
            acknowledgements: None,
        };
        Ok((fixture, input))
    }
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// A unique per-process, per-allocation scratch directory.
///
/// The name must not come from the clock: two nextest processes started on the
/// same tick would get the same directory, `create_dir_all` would silently
/// reuse it, and one test would read the other's inputs (#14937). Allocate a
/// process-wide sequence instead, so uniqueness does not depend on clock
/// resolution.
fn temp_dir(name: &str) -> Result<PathBuf, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);
    let allocation = ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
    let mut path = std::env::temp_dir();
    path.push(format!("ripr-{name}-{}-{allocation}", std::process::id()));
    fs::create_dir_all(&path).map_err(|err| format!("create temp dir failed: {err}"))?;
    Ok(path)
}

/// #14937: the e2e project root must be unique per process and per allocation,
/// never named from the clock. Two nextest processes on the same tick used to
/// share one directory and read each other's `comments.json`, which failed
/// `e2e_cap_omitted_seams_keep_in_scope_gap_not_evaluated` with another test's
/// scope. This asserts the property the name has to carry, not one run's luck.
#[test]
fn temp_dir_allocations_are_unique_per_process_and_allocation() -> Result<(), String> {
    let mut paths = Vec::new();
    for _ in 0..256 {
        paths.push(temp_dir("gate-e2e-9301")?);
    }
    let shared = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut workers = Vec::new();
    for _ in 0..8 {
        let sink = Arc::clone(&shared);
        workers.push(std::thread::spawn(move || -> Result<(), String> {
            for _ in 0..16 {
                let path = temp_dir("gate-e2e-9301")?;
                sink.lock().map_err(|err| err.to_string())?.push(path);
            }
            Ok(())
        }));
    }
    for worker in workers {
        worker.join().map_err(|panic| {
            // Keep what the allocator thread panicked on: a silent panic here
            // is the failure this test exists to catch, so the detail is the
            // diagnostic. A non-string payload keeps a named fallback.
            let detail = panic
                .downcast_ref::<&str>()
                .map(|detail| (*detail).to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "non-string panic payload".to_string());
            format!("temp dir allocator thread panicked: {detail}")
        })??;
    }
    paths.extend(
        shared
            .lock()
            .map_err(|err| err.to_string())?
            .iter()
            .cloned(),
    );

    let mut unique = paths.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(paths.len(), unique.len(), "two allocations shared one path");
    let process = std::process::id().to_string();
    for path in &paths {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        assert!(
            name.starts_with("ripr-gate-e2e-9301-") && name.contains(&process),
            "the allocation must name its process and sequence, not a clock tick: {name}"
        );
        ignore_remove_dir_all(path);
    }
    Ok(())
}

/// #3742 class (e): a leaked bare `RIPR_UPDATE_FIXTURES` (present but
/// without the explicit opt-in value) must not convert the fixture assert
/// into a silent re-bless. Only `RIPR_UPDATE_FIXTURES=1` rewrites.
///
/// The leak is simulated through the ambient environment — run this test as
/// `RIPR_UPDATE_FIXTURES= cargo test -p ripr --lib gate_rebless` — because
/// the crate forbids `unsafe_code` and `set_var` is `unsafe` in edition
/// 2024. With the variable unset the assert path runs and the test passes
/// on both sides of the repair; with a bare value present it fails
/// pre-repair (silent rewrite) and passes post-repair.
#[test]
fn gate_rebless_requires_the_explicit_opt_in_value() -> Result<(), String> {
    // The probe lives under the ignored target/ tree so even a rewrite
    // leaves no tracked residue.
    let path = Path::new("target/ripr-test-rebless-probe.tmp");
    let resolved = repo_root().join(path);
    if let Ok(()) = fs::remove_file(&resolved) {}
    let outcome = assert_repo_fixture(path, "probe-rendered", "re-bless probe");
    let written = resolved.exists();
    let content = fs::read_to_string(&resolved).unwrap_or_default();
    if let Ok(()) = fs::remove_file(&resolved) {}
    if crate::testing::rebless::fixture_rebless_enabled() {
        // Explicit opt-in: the rewrite is authorized and must carry the
        // rendered content.
        assert!(
            outcome.is_ok(),
            "explicit opt-in must still re-bless: {outcome:?}"
        );
        assert!(written, "opt-in rewrite must write the probe file");
        assert_eq!(content, "probe-rendered");
        return Ok(());
    }
    assert!(
        outcome.is_err(),
        "bare RIPR_UPDATE_FIXTURES presence must assert, not re-bless: {outcome:?}"
    );
    assert!(
        !written,
        "no fixture file may be written without the explicit opt-in"
    );
    Ok(())
}

fn write_temp_json(dir: &Path, name: &str, contents: &str) -> Result<PathBuf, String> {
    let path = dir.join(name);
    fs::write(&path, contents).map_err(|err| format!("write {name} failed: {err}"))?;
    Ok(path)
}

/// Plant a producer-shaped canonical delta at the default location under an
/// explicit root (`<root>/target/ripr/pr/canonical-delta.json`), covering
/// both gate readers (the blocking authority and the rendered projection).
/// `head_commit` is the head the artifact records (#18061); `None` plants a
/// delta with no recorded identity, like one written before #18061.
fn plant_canonical_delta(
    dir: &Path,
    attribution: &str,
    head_commit: Option<&str>,
) -> Result<(), String> {
    let path = dir.join("target/ripr/pr/canonical-delta.json");
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("create delta dir failed: {err}"))?;
    }
    let head = match head_commit {
        Some(commit) => format!(r#"{{"revision": "HEAD", "commit": "{commit}"}}"#),
        None => r#"{"revision": "HEAD"}"#.to_string(),
    };
    let contents = format!(
        r#"{{
          "schema_version": "0.1",
          "base": {{"revision": "main", "commit": "1111111111111111111111111111111111111111"}},
          "head": {head},
          "coverage": {{
            "base_items": 1, "head_items": 1, "matched_items": 1,
            "ambiguous_items": 0, "unknown_items": 0
          }},
          "deltas": [
            {{
              "canonical_gap_id": "pricing::discount::threshold",
              "delta_attribution": "{attribution}",
              "base_state": null,
              "head_state": null,
              "attribution_basis": [],
              "comparison_confidence": "high"
            }}
          ]
        }}"#
    );
    fs::write(&path, contents).map_err(|err| format!("write canonical delta failed: {err}"))?;
    Ok(())
}

/// Make `dir` a Git checkout with one empty commit and return its `HEAD`
/// commit, so a gate run there has a head to bind the canonical delta to.
fn commit_checkout(dir: &Path) -> Result<String, String> {
    let git = |args: &[&str]| -> Result<String, String> {
        crate::git::run_git(dir, args).map_err(|err| err.to_string())
    };
    git(&["init", "--quiet"])?;
    git(&[
        "-c",
        "user.name=ripr",
        "-c",
        "user.email=ripr@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "--quiet",
        "--allow-empty",
        "-m",
        "fixture",
    ])?;
    git(&["rev-parse", "HEAD"])
}

fn read_repo_fixture(path: &Path) -> Result<String, String> {
    let resolved = repo_root().join(path);
    fs::read_to_string(&resolved)
        .map_err(|err| format!("read {} failed: {err}", resolved.display()))
}

/// #5263: the subject block stamps the writing binary's build identity, which
/// differs per checkout — a golden carrying a real identity could never pass
/// on another machine. Replace the observed value with the pinned golden
/// value after checking its shape, so every other byte stays under
/// comparison: a render that stopped stamping its own build would re-pin
/// against itself and fail the shape check.
fn pin_gate_subject_analyzer_version(rendered: &str) -> Result<String, String> {
    const PINNED: &str = "0.0.0+pinned-golden-analyzer-version";
    let value: Value = serde_json::from_str(rendered)
        .map_err(|err| format!("rendered gate decision JSON should parse: {err}"))?;
    let observed = value
        .pointer("/subject/analyzer_version")
        .and_then(Value::as_str)
        .ok_or("rendered gate decision JSON carries no subject.analyzer_version")?
        .to_string();
    if observed == PINNED {
        return Err("rendered subject.analyzer_version is the pinned golden value, so the render did not stamp its own build identity".to_string());
    }
    if !observed.contains('+') {
        return Err(format!(
            "rendered subject.analyzer_version must be a build identity (version+commit), got `{observed}`"
        ));
    }
    Ok(rendered.replace(
        &format!("\"analyzer_version\": \"{observed}\""),
        &format!("\"analyzer_version\": \"{PINNED}\""),
    ))
}

fn require_contains(actual: &str, expected: &str, label: &str) -> Result<(), String> {
    if actual.contains(expected) {
        Ok(())
    } else {
        Err(format!(
            "{label} missing from rendered gate Markdown: {expected}"
        ))
    }
}

fn require_not_contains(actual: &str, unexpected: &str, label: &str) -> Result<(), String> {
    if actual.contains(unexpected) {
        Err(format!(
            "{label} unexpectedly present in rendered gate Markdown: {unexpected}"
        ))
    } else {
        Ok(())
    }
}

fn assert_repo_fixture(path: &Path, rendered: &str, label: &str) -> Result<(), String> {
    let resolved = repo_root().join(path);
    // #3742 class (e): only the explicit RIPR_UPDATE_FIXTURES=1 opt-in
    // rewrites; a leaked bare variable must assert, never re-bless.
    if crate::testing::rebless::fixture_rebless_enabled() {
        fs::write(&resolved, rendered)
            .map_err(|err| format!("write {} failed: {err}", resolved.display()))?;
        return Ok(());
    }
    let expected = read_repo_fixture(path)?;
    assert_eq!(rendered, expected, "{label} drifted");
    Ok(())
}

const PR_GUIDANCE_JSON: &str = r#"{
      "schema_version": "0.1",
      "tool": "ripr",
      "status": "advisory",
      "summary": {"unchanged_tests": true},
      "comments": [
        {
          "id": "ripr-review-8f7fa8644fd12280",
          "seam_id": "8f7fa8644fd12280",
          "grip_class": "weakly_gripped",
          "severity": "warning",
          "missing_discriminator": "amount == discount_threshold",
          "placement": {"path": "src/pricing.rs", "line": 88},
          "suggested_test": {
            "candidate_values": ["amount == discount_threshold"],
            "near_test": "above_threshold_gets_discount"
          }
        }
      ],
      "summary_only": [],
      "suppressed": []
    }"#;

const SUMMARY_AND_SUPPRESSED_JSON: &str = r#"{
      "schema_version": "0.1",
      "tool": "ripr",
      "status": "advisory",
      "summary": {"unchanged_tests": true},
      "comments": [],
      "summary_only": [
        {
          "id": "summary-1",
          "seam_id": "summary-seam",
          "grip_class": "weakly_gripped",
          "severity": "warning",
          "missing_discriminator": "amount == discount_threshold",
          "placement": {"path": "src/pricing.rs", "line": 88}
        }
      ],
      "suppressed": [
        {
          "id": "suppressed-1",
          "seam_id": "suppressed-seam",
          "grip_class": "weakly_gripped",
          "severity": "off",
          "reason": "severity_off",
          "missing_discriminator": "amount == discount_threshold",
          "placement": {"path": "src/pricing.rs", "line": 89}
        }
      ]
    }"#;

const NO_TEST_REACHES_OWNER_GUIDANCE_JSON: &str = r#"{
      "schema_version": "0.1",
      "tool": "ripr",
      "status": "advisory",
      "summary": {"unchanged_tests": false},
      "comments": [
        {
          "id": "loyalty",
          "seam_id": "7d5754b6ffcd5c82",
          "gap_state": "static_limitation",
          "grip_class": "ungripped",
          "severity": "warning",
          "owner": "src/lib.rs::loyalty_price",
          "missing_discriminator": "5 (boundary value)",
          "seam": {"expression": "member_years >= 5", "file": "src/lib.rs", "line": 29},
          "placement": {"path": "src/lib.rs", "line": 29},
          "why_not_actionable": "no existing test reaches `src/lib.rs::loyalty_price` (no static test path to the changed owner); the route authority does not propose a first-test target, so no repair route is available"
        },
        {
          "id": "changed-test",
          "seam_id": "changed-test-seam",
          "gap_state": "actionable",
          "grip_class": "weakly_gripped",
          "severity": "warning",
          "missing_discriminator": "amount == discount_threshold",
          "placement": {"path": "src/pricing.rs", "line": 88},
          "why_not_actionable": "ignored: only static_limitation cards carry a producer reason",
          "changed_reaching_tests": ["tests/pricing.rs::above_threshold_gets_discount"]
        }
      ]
    }"#;

const INELIGIBLE_GUIDANCE_JSON: &str = r#"{
      "schema_version": "0.1",
      "tool": "ripr",
      "status": "advisory",
      "summary": {"unchanged_tests": false},
      "comments": [
        {
          "id": "changed-test",
          "seam_id": "changed-test-seam",
          "grip_class": "weakly_gripped",
          "severity": "warning",
          "missing_discriminator": "amount == discount_threshold",
          "placement": {"path": "src/pricing.rs", "line": 88},
          "changed_reaching_tests": ["tests/pricing.rs::above_threshold_gets_discount"]
        },
        {
          "id": "missing-guidance",
          "seam_id": "missing-guidance-seam",
          "grip_class": "weakly_gripped",
          "severity": "warning",
          "placement": {"path": "src/pricing.rs", "line": 89}
        }
      ],
      "summary_only": [],
      "suppressed": []
    }"#;

const MISSING_GUIDANCE_JSON: &str = r#"{
      "schema_version": "0.1",
      "tool": "ripr",
      "status": "advisory",
      "summary": {"unchanged_tests": true},
      "comments": [
        {
          "id": "missing-guidance",
          "seam_id": "missing-guidance-seam",
          "grip_class": "weakly_gripped",
          "severity": "warning",
          "placement": {"path": "src/pricing.rs", "line": 89}
        }
      ],
      "summary_only": [],
      "suppressed": []
    }"#;

const GAP_LEDGER_BLOCKING_JSON: &str = r#"{
      "gap_records": [
        {
          "gap_id": "gap:pricing",
          "source_currentness": "candidate_current",
          "canonical_gap_id": "pricing::discount::threshold",
          "seam_id": "seam-pricing-threshold",
          "kind": "MissingBoundaryAssertion",
          "language": "rust",
          "language_status": "stable",
          "scope": "pr_local",
          "evidence_class": "weakly_exposed",
          "gap_state": "actionable",
          "policy_state": "new",
          "repairability": "repairable",
          "repair_route": {
            "route_kind": "AddBoundaryAssertion",
            "target_file": "tests/pricing.rs",
            "target_line": 12,
            "related_test": "tests/pricing.rs::above_threshold_gets_discount",
            "assertion_shape": "assert_eq!(price(threshold), discounted)",
            "missing_discriminator": "amount == discount_threshold",
            "changed_behavior": "amount == discount_threshold",
            "inspection_command": "ripr agent brief --root . --seam-id seam-pricing-threshold --json"
          },
          "anchor": {
            "file": "src/pricing.rs",
            "line": 88,
            "owner": "price",
            "dedupe_fingerprint": "gap:pricing"
          },
          "evidence_ids": ["seam-pricing"],
          "projection_eligibility": {
            "gate_candidate": {
              "eligible": true,
              "reason": "new_repairable_pr_local_gap"
            }
          },
          "verification_commands": ["cargo xtask fixtures boundary_gap"],
          "receipt_command": "ripr receipt write --gap pricing::discount::threshold",
          "safe_gate_predicate": {
            "policy_target_enabled": true,
            "suppressed": false,
            "waived": false,
            "acknowledged_only": false,
            "baseline_known": false,
            "preview_language": false,
            "static_unknown_only": false
          }
        }
      ]
    }"#;

fn legacy_gap_ledger_json() -> Result<String, String> {
    let mut value: Value = serde_json::from_str(GAP_LEDGER_BLOCKING_JSON)
        .map_err(|err| format!("complete fixture should parse: {err}"))?;
    value["gap_records"][0]
        .as_object_mut()
        .ok_or_else(|| "complete fixture record should be an object".to_string())?
        .remove("seam_id");
    value["gap_records"][0]["repair_route"]
        .as_object_mut()
        .ok_or_else(|| "complete fixture route should be an object".to_string())?
        .remove("inspection_command");
    serde_json::to_string(&value).map_err(|err| format!("legacy fixture should serialize: {err}"))
}

const GAP_LEDGER_REPORT_ONLY_JSON: &str = r#"{
      "gap_records": [
        {
          "gap_id": "gap:unknown",
          "source_currentness": "candidate_current",
          "canonical_gap_id": "pricing::unknown",
          "kind": "Unknown",
          "language": "rust",
          "language_status": "stable",
          "scope": "pr_local",
          "evidence_class": "static_unknown",
          "gap_state": "unknown",
          "policy_state": "new",
          "repairability": "analyzer_limitation",
          "anchor": {
            "file": "src/pricing.rs",
            "line": 90,
            "dedupe_fingerprint": "gap:unknown"
          },
          "projection_eligibility": {
            "gate_candidate": {
              "eligible": false,
              "reason": "static_unknown_only"
            }
          },
          "safe_gate_predicate": {
            "policy_target_enabled": true,
            "static_unknown_only": true
          }
        }
      ]
    }"#;

#[test]
fn fallback_identity_for_normalizes_like_the_baseline_writers() -> Result<(), String> {
    // #2285 review: baseline writers normalize `\` -> `/` and strip `./`
    // (baseline_update.rs / baseline_delta.rs); the gate's fallback identity
    // must match that form or a legacy entry misses a compatibility match.
    let expected = Some("src/pricing.rs:88:weakly_exposed".to_string());
    for raw in [
        "src/pricing.rs",
        "./src/pricing.rs",
        r"src\pricing.rs",
        r".\src\pricing.rs",
    ] {
        let actual = fallback_identity_for(Some(raw), Some(88), Some("weakly_exposed"));
        if actual != expected {
            return Err(format!(
                "fallback identity for {raw:?} must normalize to {expected:?}, got {actual:?}"
            ));
        }
    }
    Ok(())
}

// ---- #9301 F2 end-to-end: real producers -> gate decision -> baseline delta/update ----

const E2E_TWO_GAP_BASELINE: &str = r#"{
  "schema_version": "0.1",
  "kind": "gate_baseline",
  "entries": [
    {"identity": {"canonical_gap_id": "gap:fixed"}, "path": "src/fixed.rs", "line": 3, "static_class": "weakly_gripped", "decision": "advisory"},
    {"identity": {"canonical_gap_id": "gap:elsewhere"}, "path": "src/elsewhere.rs", "line": 9, "static_class": "weakly_gripped", "decision": "advisory"}
  ]
}"#;

/// A real review-comments document rendered by the production renderer with a
/// `diff_scoped_changed_files` scope and no findings.
fn e2e_review_comments_doc(
    changed: &[&str],
    omitted_by_cap: usize,
    mutate: impl FnOnce(&mut Value),
) -> Result<String, String> {
    e2e_review_comments_doc_with_outcome(changed, omitted_by_cap, None, mutate)
}

/// [`e2e_review_comments_doc`] rendered with a typed analysis outcome, so the
/// document carries the producer's real `analysis_outcome` projection.
fn e2e_review_comments_doc_with_outcome(
    changed: &[&str],
    omitted_by_cap: usize,
    analysis_outcome: Option<&crate::analysis_outcome::AnalysisOutcome>,
    mutate: impl FnOnce(&mut Value),
) -> Result<String, String> {
    use crate::app::Mode;
    use crate::app::agent_brief::{
        AGENT_BRIEF_HARD_MAX_SEAMS, AgentBriefResolvedWorkingSet, AgentBriefSelection,
        DEFAULT_AGENT_BRIEF_MAX_SEAMS,
    };
    use crate::output::review_comments::{
        ReviewCommentsAnalysisScope, ReviewCommentsRenderContext,
        render_review_comments_json_with_scope,
    };
    let files = changed.iter().map(PathBuf::from).collect::<Vec<_>>();
    let working_set = AgentBriefResolvedWorkingSet::files(files);
    let scope = ReviewCommentsAnalysisScope {
        scope: "diff_scoped_changed_files",
        run_status: "limited_diff_scope",
        basis: "changed_production_files_plus_immediate_callers",
        changed_files: changed.iter().map(|f| f.to_string()).collect(),
        excluded_languages: Vec::new(),
        changed_lines: 1,
        changed_owner_functions: 0,
        changed_production_files: changed.iter().map(|f| f.to_string()).collect(),
        parser_declined_files: Vec::new(),
        immediate_caller_files: Vec::new(),
        scoped_production_files: changed.iter().map(|f| f.to_string()).collect(),
        total_rust_files: Some(10),
        total_production_files: Some(8),
        production_files_considered: changed.len(),
        classified_seams_considered: 0,
        unevaluated_seams: 0,
        budget_stopped_seams: 0,
        absent_changed_files: Vec::new(),
        config_scope: Default::default(),
        downstream_consumable: true,
        limitation: "review_comments_diff_scope_only",
        repair_route: "analysis/diff-scoped-large-repo-review-fast-path",
    };
    let selection = AgentBriefSelection {
        requested: 10,
        returned: 0,
        default: DEFAULT_AGENT_BRIEF_MAX_SEAMS,
        hard_cap: AGENT_BRIEF_HARD_MAX_SEAMS,
        top_seams: Vec::new(),
        warnings: Vec::new(),
        omitted_by_cap,
        omitted_by_policy: 0,
        withheld_changed_gaps: Vec::new(),
        fully_judged_changed_functions: Vec::new(),
        omitted_static_limited: 0,
        omitted_strongly_gripped: 0,
        omitted_unresolved_owners: Default::default(),
        omitted_unresolved_new_owners: Default::default(),
    };
    let config = crate::config::RiprConfig::default();
    let context = ReviewCommentsRenderContext {
        root: Path::new("."),
        base: "main",
        head: "HEAD",
        mode: &Mode::Draft,
        config: &config,
        suppression: None,
        check_findings: &[],
    };
    let rendered = render_review_comments_json_with_scope(
        &context,
        &working_set,
        &selection,
        &scope,
        analysis_outcome,
    )?;
    let mut value: Value = serde_json::from_str(&rendered).map_err(|err| err.to_string())?;
    mutate(&mut value);
    serde_json::to_string_pretty(&value).map_err(|err| err.to_string())
}

/// Gate-evaluate `doc` (pr-guidance) or a ledger, then run delta and update
/// against `E2E_TWO_GAP_BASELINE`. Returns (delta JSON, update entry count).
fn e2e_delta_and_update(
    pr_guidance: Option<&str>,
    gap_ledger: Option<&str>,
) -> Result<(Value, usize, String), String> {
    e2e_delta_and_update_with(pr_guidance, gap_ledger, E2E_TWO_GAP_BASELINE)
}

fn e2e_gate_json(pr_guidance: Option<&str>, gap_ledger: Option<&str>) -> Result<String, String> {
    e2e_gate_json_in(pr_guidance, gap_ledger, None)
}

/// The two Rust files `e2e_real_ledger` analyzes, so a gate run can sit on the
/// same (fresh) or a different (stale) tree than the ledger it reads.
fn e2e_write_project(root: &std::path::Path, lib_source: &str) -> Result<(), String> {
    for (path, text) in [
        ("src/lib.rs", lib_source),
        (
            "tests/boundary.rs",
            "#[test] fn boundary() { assert!(early(10)); }\n",
        ),
    ] {
        let full = root.join(path);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        fs::write(&full, text).map_err(|err| err.to_string())?;
    }
    Ok(())
}

fn e2e_gate_json_in(
    pr_guidance: Option<&str>,
    gap_ledger: Option<&str>,
    project_lib_source: Option<&str>,
) -> Result<String, String> {
    e2e_gate_json_with_files(pr_guidance, gap_ledger, project_lib_source, &[])
}

/// A per-test, recreated project root. The ledger's Cargo-configuration
/// identity is bound to the checkout path, so a ledger and the gate that reads
/// it must see the same absolute root (as one CI job does).
fn e2e_fixed_root() -> Result<PathBuf, String> {
    let tag = format!("{:?}", std::thread::current().id())
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>();
    // Stable within one process (the producer and gate must see the same
    // absolute root) but unique across the per-test processes nextest runs.
    let path =
        std::env::temp_dir().join(format!("ripr-gate-e2e-fixed-{}-{tag}", std::process::id()));
    ignore_remove_dir_all(path.clone());
    fs::create_dir_all(&path).map_err(|err| err.to_string())?;
    Ok(path)
}

fn e2e_gate_json_with_files(
    pr_guidance: Option<&str>,
    gap_ledger: Option<&str>,
    project_lib_source: Option<&str>,
    extra_files: &[(&str, &str)],
) -> Result<String, String> {
    let report =
        e2e_gate_report_with_files(pr_guidance, gap_ledger, project_lib_source, extra_files)?;
    render_gate_decision_json(&report)
}

fn e2e_gate_report_with_files(
    pr_guidance: Option<&str>,
    gap_ledger: Option<&str>,
    project_lib_source: Option<&str>,
    extra_files: &[(&str, &str)],
) -> Result<GateDecisionReport, String> {
    let dir = if project_lib_source.is_some() {
        e2e_fixed_root()?
    } else {
        temp_dir("gate-e2e-9301")?
    };
    if let Some(lib_source) = project_lib_source {
        e2e_write_project(&dir, lib_source)?;
    }
    for (path, text) in extra_files {
        fs::write(dir.join(path), text).map_err(|err| err.to_string())?;
    }
    let rel = |name: &str, body: &str| -> Result<PathBuf, String> {
        let path = write_temp_json(&dir, name, body)?;
        Ok(path
            .strip_prefix(&dir)
            .map_err(|err| err.to_string())?
            .to_path_buf())
    };
    let input = GateEvaluateInput {
        root: dir.clone(),
        repo_exposure: None,
        pr_guidance: pr_guidance.map(|d| rel("comments.json", d)).transpose()?,
        gap_ledger: gap_ledger.map(|d| rel("gap-ledger.json", d)).transpose()?,
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode: GateMode::Acknowledgeable,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };
    let report = build_gate_decision_report(&input)?;
    ignore_remove_dir_all(dir);
    Ok(report)
}

fn e2e_delta_and_update_with(
    pr_guidance: Option<&str>,
    gap_ledger: Option<&str>,
    baseline_template: &str,
) -> Result<(Value, usize, String), String> {
    e2e_delta_and_update_in(pr_guidance, gap_ledger, baseline_template, None)
}

fn e2e_delta_and_update_in(
    pr_guidance: Option<&str>,
    gap_ledger: Option<&str>,
    baseline_template: &str,
    project_lib_source: Option<&str>,
) -> Result<(Value, usize, String), String> {
    let gate_json = e2e_gate_json_in(pr_guidance, gap_ledger, project_lib_source)?;

    // Stamp the baseline with the producing build so the same-build rule
    // applies and only scope decides resolved vs not_evaluated.
    let gate_value: Value = serde_json::from_str(&gate_json).map_err(|err| err.to_string())?;
    let mut baseline_value: Value =
        serde_json::from_str(baseline_template).map_err(|err| err.to_string())?;
    baseline_value["subject"] =
        json!({"analyzer_version": gate_value["subject"]["analyzer_version"].clone()});
    let baseline_json = serde_json::to_string(&baseline_value).map_err(|err| err.to_string())?;

    let delta = crate::output::baseline_delta::build_baseline_delta_report(
        crate::output::baseline_delta::BaselineDeltaInput {
            root: ".".to_string(),
            baseline_path: "baseline.json".to_string(),
            current_gate_decision_path: "gate-decision.json".to_string(),
            baseline_json: Ok(baseline_json.clone()),
            current_gate_decision_json: Ok(gate_json.clone()),
        },
    );
    let delta_json: Value = serde_json::from_str(
        &crate::output::baseline_delta::render_baseline_delta_json(&delta)?,
    )
    .map_err(|err| err.to_string())?;
    let update = crate::output::baseline_update::build_baseline_update_remove_resolved(
        crate::output::baseline_update::BaselineUpdateInput {
            baseline_path: "baseline.json".to_string(),
            current_gate_decision_path: "gate-decision.json".to_string(),
            baseline_json,
            current_gate_decision_json: gate_json,
            remove_resolved: true,
            migrate_legacy_identities: false,
        },
    )?;
    let updated = crate::output::baseline_update::render_baseline_update_json(&update)?;
    Ok((
        delta_json,
        crate::output::baseline_update::baseline_update_after_entry_count(&update),
        updated,
    ))
}

#[test]
fn e2e_pr_guidance_scope_resolves_only_analyzed_absent_gap() -> Result<(), String> {
    let doc = e2e_review_comments_doc(&["src/fixed.rs"], 0, |_| {})?;
    let (delta, after, updated) = e2e_delta_and_update(Some(&doc), None)?;
    assert_eq!(delta["delta"]["resolved"], 1, "{delta}");
    assert_eq!(delta["delta"]["stale_baseline_entry"], 1, "{delta}");
    assert_eq!(after, 1);
    assert!(updated.contains("gap:elsewhere"), "{updated}");
    assert!(!updated.contains("gap:fixed"), "{updated}");
    Ok(())
}

#[test]
fn e2e_cap_omitted_seams_keep_in_scope_gap_not_evaluated() -> Result<(), String> {
    // Both files are analyzed, but the brief cap dropped seams: absence of
    // `src/fixed.rs` must not read as resolved.
    let doc = e2e_review_comments_doc(&["src/fixed.rs", "src/elsewhere.rs"], 2, |_| {})?;
    let (delta, after, updated) = e2e_delta_and_update(Some(&doc), None)?;
    // The cap disclosure passed through gate evaluation into the delta's copy of
    // the scope before any downstream claim is made.
    assert_eq!(delta["analysis_scope"]["cap_omitted_seams"], 2, "{delta}");
    assert_eq!(delta["delta"]["resolved"], 0, "{delta}");
    assert_eq!(delta["delta"]["stale_baseline_entry"], 2, "{delta}");
    assert_eq!(after, 2);
    assert!(updated.contains("gap:fixed"), "{updated}");
    Ok(())
}

#[test]
fn e2e_malformed_scope_counters_and_lists_fail_closed() -> Result<(), String> {
    type Mutation = fn(&mut Value);
    let mutations: [(&str, &str, Mutation); 7] = [
        ("string unevaluated_seams", "unevaluated_seams", |v| {
            v["analysis_scope"]["unevaluated_seams"] = json!("1");
        }),
        ("negative unevaluated_seams", "unevaluated_seams", |v| {
            v["analysis_scope"]["unevaluated_seams"] = json!(-1);
        }),
        (
            "non-array changed_production_files",
            "changed_production_files",
            |v| {
                v["analysis_scope"]["changed_production_files"] = json!("src/fixed.rs");
            },
        ),
        (
            "non-string changed_production_files entry",
            "changed_production_files",
            |v| {
                v["analysis_scope"]["changed_production_files"] = json!(["src/fixed.rs", 7]);
            },
        ),
        ("malformed cap_omitted_seams", "cap_omitted_seams", |v| {
            v["analysis_scope"]["cap_omitted_seams"] = json!("2");
        }),
        ("missing cap_omitted_seams", "cap_omitted_seams", |v| {
            if let Some(object) = v["analysis_scope"].as_object_mut() {
                object.remove("cap_omitted_seams");
            }
        }),
        ("missing omitted_by_policy", "omitted_by_policy", |v| {
            if let Some(object) = v["analysis_scope"].as_object_mut() {
                object.remove("omitted_by_policy");
            }
        }),
    ];
    for (label, key, mutate) in mutations {
        let doc = e2e_review_comments_doc(&["src/fixed.rs"], 0, mutate)?;
        let (delta, after, updated) = e2e_delta_and_update(Some(&doc), None)?;
        // The mutated value reached the delta (via the gate decision), so
        // the entry is retained for the malformed key rather than because the
        // scope was dropped.
        assert!(
            delta["analysis_scope"].is_object()
                && (label.starts_with("missing") || delta["analysis_scope"].get(key).is_some()),
            "{label}: {delta}"
        );
        assert_eq!(delta["delta"]["resolved"], 0, "{label}: {delta}");
        let named = delta["items"].as_array().is_some_and(|items| {
            items.iter().any(|item| {
                item["not_evaluated_reason"]
                    .as_str()
                    .is_some_and(|reason| reason.contains(key))
            })
        });
        assert!(named, "{label}: {delta}");
        assert_eq!(after, 2, "{label}");
        assert!(updated.contains("gap:fixed"), "{label}: {updated}");
    }
    Ok(())
}

#[test]
fn e2e_gap_ledger_path_fails_closed_until_analyzed_files_are_disclosed() -> Result<(), String> {
    let (delta, after, updated) = e2e_delta_and_update(None, Some(GAP_LEDGER_BLOCKING_JSON))?;
    assert_eq!(delta["delta"]["resolved"], 0, "{delta}");
    assert_eq!(delta["delta"]["stale_baseline_entry"], 2, "{delta}");
    assert_eq!(after, 2);
    assert!(updated.contains("gap:fixed"), "{updated}");
    let items = delta["items"].as_array().ok_or("items missing")?;
    let stale = items
        .iter()
        .filter(|item| item["bucket"] == "stale_baseline_entry")
        .collect::<Vec<_>>();
    assert_eq!(stale.len(), 2);
    for item in stale {
        assert_eq!(item["evaluation"], "not_evaluated", "{item}");
        let reason = item["not_evaluated_reason"].as_str().unwrap_or_default();
        assert!(reason.contains("#9599"), "{reason}");
    }
    Ok(())
}

#[test]
fn e2e_filtered_ledger_same_file_omitted_gap_stays_not_evaluated() -> Result<(), String> {
    // The ledger holds only `gap:kept` at src/pricing.rs:88 (its anchor file
    // is src/pricing.rs); the baseline entry `gap:omitted` is in the same
    // file but was filtered out of the ledger. Anchor-file coverage must not
    // read it as resolved or let --remove-resolved delete it.
    let baseline = r#"{
      "schema_version": "0.1",
      "kind": "gate_baseline",
      "entries": [
        {"identity": {"canonical_gap_id": "gap:omitted"}, "path": "src/pricing.rs", "line": 3, "static_class": "weakly_gripped", "decision": "advisory"}
      ]
    }"#;
    let (delta, after, updated) =
        e2e_delta_and_update_with(None, Some(GAP_LEDGER_BLOCKING_JSON), baseline)?;
    assert_eq!(delta["delta"]["resolved"], 0, "{delta}");
    assert_eq!(delta["delta"]["stale_baseline_entry"], 1, "{delta}");
    assert_eq!(after, 1);
    assert!(updated.contains("gap:omitted"), "{updated}");
    Ok(())
}

#[test]
fn e2e_non_rust_changed_files_are_not_covered_by_seam_analysis() -> Result<(), String> {
    // The diff touched `src/pricing.py` and `README.md`, but the Rust-seam
    // analysis evaluated only `src/fixed.rs`. Absence of Python/Markdown
    // baseline entries must stay not_evaluated; the `.rs` control resolves.
    let baseline = r#"{
      "schema_version": "0.1",
      "kind": "gate_baseline",
      "entries": [
        {"identity": {"canonical_gap_id": "gap:fixed"}, "path": "src/fixed.rs", "line": 3, "static_class": "weakly_gripped", "decision": "advisory"},
        {"identity": {"canonical_gap_id": "gap:py"}, "path": "src/pricing.py", "line": 4, "static_class": "weakly_gripped", "decision": "advisory"},
        {"identity": {"canonical_gap_id": "gap:md"}, "path": "README.md", "line": 5, "static_class": "weakly_gripped", "decision": "advisory"}
      ]
    }"#;
    let doc = e2e_review_comments_doc(&["src/fixed.rs"], 0, |v| {
        v["analysis_scope"]["changed_files"] =
            json!(["src/fixed.rs", "src/pricing.py", "README.md"]);
    })?;
    let (delta, after, updated) = e2e_delta_and_update_with(Some(&doc), None, baseline)?;
    assert_eq!(delta["delta"]["resolved"], 1, "{delta}");
    assert_eq!(delta["delta"]["stale_baseline_entry"], 2, "{delta}");
    assert_eq!(after, 2);
    assert!(
        updated.contains("gap:py") && updated.contains("gap:md"),
        "{updated}"
    );
    assert!(!updated.contains("gap:fixed"), "{updated}");
    Ok(())
}

#[test]
fn e2e_policy_omitted_seams_keep_in_scope_gap_not_evaluated() -> Result<(), String> {
    // A baselined seam later configured off is dropped by policy and absent
    // from decisions; it must not read as resolved.
    let doc = e2e_review_comments_doc(&["src/fixed.rs", "src/elsewhere.rs"], 0, |v| {
        v["analysis_scope"]["omitted_by_policy"] = json!(1);
    })?;
    let (delta, after, updated) = e2e_delta_and_update(Some(&doc), None)?;
    assert_eq!(delta["analysis_scope"]["omitted_by_policy"], 1, "{delta}");
    assert_eq!(delta["delta"]["resolved"], 0, "{delta}");
    assert_eq!(after, 2);
    assert!(updated.contains("gap:fixed"), "{updated}");
    Ok(())
}

/// Run the real inventory -> selection -> review-comments renderer for a
/// one-file project, then gate evaluate, baseline delta and update against a
/// baseline holding one reviewed gap at `src/lib.rs:2`.
fn e2e_real_review_doc(lib_source: &str) -> Result<String, String> {
    e2e_real_review_render(lib_source, false)
}

fn e2e_real_review_render(lib_source: &str, markdown: bool) -> Result<String, String> {
    use crate::app::agent_brief::{
        AgentBriefLine, AgentBriefPolicy, AgentBriefResolvedWorkingSet, select_agent_brief_seams,
    };
    use crate::output::review_comments::{
        ReviewCommentsAnalysisScope, ReviewCommentsRenderContext,
        render_review_comments_json_with_scope,
    };
    let root = temp_dir("gate-e2e-real-9301")?;
    for (path, text) in [
        ("src/lib.rs", lib_source),
        (
            "tests/boundary.rs",
            "#[test] fn boundary() { assert!(early(10)); }\n",
        ),
    ] {
        let full = root.join(path);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        fs::write(&full, text).map_err(|err| err.to_string())?;
    }
    let config = crate::config::RiprConfig::default();
    let inventory = crate::analysis::inventory_diff_scoped_classified_seams_at_with_config(
        &root,
        &config,
        &[PathBuf::from("src/lib.rs")],
        &[],
    )?;
    let working_set = AgentBriefResolvedWorkingSet::diff(
        "change.diff",
        vec![AgentBriefLine::new("src/lib.rs", 1)],
    );
    let selection = select_agent_brief_seams(
        &inventory.classified,
        &working_set,
        10,
        AgentBriefPolicy::from_config(&config),
    );
    let scope = ReviewCommentsAnalysisScope::limited_diff_scope(&working_set, &inventory);
    let context = ReviewCommentsRenderContext {
        root: &root,
        base: "main",
        head: "HEAD",
        mode: &crate::app::Mode::Draft,
        config: &config,
        suppression: None,
        check_findings: &[],
    };
    let doc = if markdown {
        crate::output::review_comments::render_review_comments_markdown_with_scope(
            &context,
            &working_set,
            &selection,
            &scope,
            None,
        )
    } else {
        render_review_comments_json_with_scope(&context, &working_set, &selection, &scope, None)?
    };
    ignore_remove_dir_all(root);
    Ok(doc)
}

#[test]
fn e2e_real_pipeline_parser_declined_file_keeps_unchanged_baseline_debt() -> Result<(), String> {
    // Capture the baseline from the real pipeline: parse the shallow file
    // (holding the `>= 10` seam), render, gate-evaluate, then run the real
    // `baseline create` over that gate decision. No identity is hand-written.
    let shallow = "pub fn early(n: i32) -> bool { n >= 10 }\n";
    let shallow_gate = e2e_gate_json(Some(&e2e_real_review_doc(shallow)?), None)?;
    let created = crate::output::baseline::baseline_create_report_from_gate_decision_json(
        "gate-decision.json",
        "unix_ms:1",
        &shallow_gate,
    )?;
    let captured = crate::output::baseline::baseline_entry_count(&created);
    assert!(captured >= 1);
    let baseline = crate::output::baseline::render_baseline_create_json(&created)?;
    let baseline_value: Value = serde_json::from_str(&baseline).map_err(|err| err.to_string())?;
    assert_eq!(baseline_value["entries"][0]["path"], "src/lib.rs");

    // Control: the file parses and no longer contains the seam, so the real
    // analysis covers the file and the captured gap is genuinely resolved.
    let fixed = "pub fn unrelated() {}\n";
    let (delta, after, updated) =
        e2e_delta_and_update_with(Some(&e2e_real_review_doc(fixed)?), None, &baseline)?;
    assert!(
        delta["analysis_scope"]["parser_declined_files"].is_null(),
        "{delta}"
    );
    assert_eq!(delta["delta"]["resolved"], captured as u64, "{delta}");
    assert_eq!(after, 0);

    // Same captured identity, but deeply nested code elsewhere exceeds the
    // parse budget: the lexical fallback extracts no seams (including the
    // unchanged earlier one), so absence must not read as resolved.
    let declined = format!(
        "{shallow}pub fn deep() {{ {}{} }}\n",
        "{".repeat(400),
        "}".repeat(400)
    );
    let (delta, after, updated_declined) =
        e2e_delta_and_update_with(Some(&e2e_real_review_doc(&declined)?), None, &baseline)?;
    assert_eq!(
        delta["analysis_scope"]["parser_declined_files"],
        json!(["src/lib.rs"]),
        "{delta}"
    );
    assert_eq!(delta["delta"]["resolved"], 0, "{delta}");
    assert_eq!(
        delta["delta"]["stale_baseline_entry"], captured as u64,
        "{delta}"
    );
    assert_eq!(after, captured);
    let updated_value: Value =
        serde_json::from_str(&updated_declined).map_err(|err| err.to_string())?;
    assert_eq!(
        updated_value["entries"].as_array().map(|entries| {
            entries
                .iter()
                .map(|entry| entry["identity"].clone())
                .collect::<Vec<_>>()
        }),
        baseline_value["entries"].as_array().map(|entries| {
            entries
                .iter()
                .map(|entry| entry["identity"].clone())
                .collect::<Vec<_>>()
        }),
        "{updated_declined}"
    );
    assert!(!updated.contains("src/lib.rs"), "{updated}");
    let reason = delta["items"][0]["not_evaluated_reason"]
        .as_str()
        .unwrap_or_default();
    assert!(reason.contains("not parsed"), "{reason}");
    Ok(())
}

/// #9734: the real review-comments Markdown names a parser-declined file, and
/// stays silent when every changed file parsed.
#[test]
fn e2e_real_markdown_lists_parser_declined_files() -> Result<(), String> {
    let declined = format!(
        "pub fn early(n: i32) -> bool {{ n >= 10 }}\npub fn deep() {{ {}{} }}\n",
        "{".repeat(400),
        "}".repeat(400)
    );
    let markdown = e2e_real_review_render(&declined, true)?;
    assert!(
        markdown.contains(
            "- limitation: `parser_declined_files`; no seams were extracted from: `src/lib.rs`"
        ),
        "{markdown}"
    );
    let clean = e2e_real_review_render("pub fn unrelated() {}\n", true)?;
    assert!(!clean.contains("parser_declined_files"), "{clean}");
    Ok(())
}

/// #14082: a changed file the parser declined yields no gate candidate, and
/// that absence must not read as a clean `pass`. Real producer and real gate.
#[test]
fn e2e_real_parser_declined_file_never_reads_as_pass() -> Result<(), String> {
    // Control: the file parses and holds no seam, so `pass` is earned and
    // nothing is disclosed.
    let clean_doc = e2e_real_review_doc("pub fn unrelated() {}\n")?;
    let clean: Value =
        serde_json::from_str(&e2e_gate_json(Some(&clean_doc), None)?).map_err(|e| e.to_string())?;
    assert_eq!(clean["status"], "pass", "{clean}");
    assert_eq!(clean["warnings"], json!([]), "{clean}");

    // Nesting past the parse budget: lexical fallback, no seams, even for the
    // `>= 10` boundary that the shallow file alone does produce a candidate for.
    let shallow = "pub fn early(n: i32) -> bool { n >= 10 }\n";
    let shallow_gate: Value =
        serde_json::from_str(&e2e_gate_json(Some(&e2e_real_review_doc(shallow)?), None)?)
            .map_err(|e| e.to_string())?;
    assert!(
        shallow_gate["summary"]["evaluated"].as_u64() >= Some(1),
        "{shallow_gate}"
    );
    let declined_doc = e2e_real_review_doc(&format!(
        "{shallow}pub fn deep() {{ {}{} }}\n",
        "{".repeat(400),
        "}".repeat(400)
    ))?;
    let report = e2e_gate_report_with_files(Some(&declined_doc), None, None, &[])?;
    let declined: Value =
        serde_json::from_str(&render_gate_decision_json(&report)?).map_err(|e| e.to_string())?;
    assert_eq!(
        declined["analysis_scope"]["parser_declined_files"],
        json!(["src/lib.rs"]),
        "{declined}"
    );
    assert_eq!(declined["summary"]["evaluated"], 0, "{declined}");
    assert_eq!(declined["status"], "advisory", "{declined}");
    let warnings = declined["warnings"].as_array().cloned().unwrap_or_default();
    assert_eq!(warnings.len(), 1, "{declined}");
    let warning = warnings[0].as_str().unwrap_or_default();
    assert!(
        warning.contains("parser_declined_files") && warning.contains("`src/lib.rs`"),
        "{warning}"
    );
    let markdown = render_gate_decision_markdown(&report);
    assert!(markdown.contains("Decision: advisory"), "{markdown}");
    assert!(
        markdown.contains("## Warnings") && markdown.contains("src/lib.rs"),
        "{markdown}"
    );
    Ok(())
}

/// #14082: the warning follows the disclosed list only. Empty or absent stays
/// silent, a malformed value warns, and a declined sibling leaves the parsed
/// file's decisions as they were.
#[test]
fn parser_declined_scope_warning_follows_the_disclosed_list() -> Result<(), String> {
    let with_declined = |doc: &str, value: Value| -> Result<Value, String> {
        let mut doc: Value = serde_json::from_str(doc).map_err(|e| e.to_string())?;
        doc["analysis_scope"]["parser_declined_files"] = value;
        let doc = serde_json::to_string(&doc).map_err(|e| e.to_string())?;
        serde_json::from_str(&e2e_gate_json(Some(&doc), None)?).map_err(|e| e.to_string())
    };
    let clean_doc = e2e_real_review_doc("pub fn unrelated() {}\n")?;
    let empty = with_declined(&clean_doc, json!([]))?;
    assert_eq!(empty["status"], "pass", "{empty}");
    assert_eq!(empty["warnings"], json!([]), "{empty}");

    for malformed in [json!("src/lib.rs"), json!([7]), json!({"a": 1})] {
        let gate = with_declined(&clean_doc, malformed)?;
        assert_eq!(gate["status"], "advisory", "{gate}");
        assert!(
            gate["warnings"][0]
                .as_str()
                .is_some_and(|w| w.contains("malformed parser_declined_files")),
            "{gate}"
        );
    }

    // #21218: the same list rule for languages ripr does not read.
    let with_excluded = |value: Value| -> Result<Value, String> {
        let mut doc: Value = serde_json::from_str(&clean_doc).map_err(|e| e.to_string())?;
        doc["analysis_scope"]["excluded_languages"] = value;
        let doc = serde_json::to_string(&doc).map_err(|e| e.to_string())?;
        let report = e2e_gate_report_with_files(Some(&doc), None, None, &[])?;
        // The console names what was not judged whenever the report does.
        assert_eq!(
            gate_decision_unjudged_files(&report).is_empty(),
            report.status == "pass"
        );
        serde_json::from_str(&render_gate_decision_json(&report)?).map_err(|e| e.to_string())
    };
    assert_eq!(with_excluded(json!([]))?["status"], "pass");
    for (value, named) in [
        (
            json!([{"language": "go"}, {"language": "java"}]),
            "excluded_languages: `go`, `java`",
        ),
        (json!("go"), "malformed excluded_languages"),
        (json!([{"language": " "}]), "malformed excluded_languages"),
    ] {
        let gate = with_excluded(value)?;
        assert_eq!(gate["status"], "advisory", "{gate}");
        assert!(
            gate["warnings"][0]
                .as_str()
                .is_some_and(|w| w.contains(named)),
            "{gate}"
        );
    }

    // The same list rule for the static-limitation count: absent or zero is
    // silent, a positive count warns with the number, anything else is malformed.
    let with_limited = |value: Value| -> Result<Value, String> {
        let mut doc: Value = serde_json::from_str(&clean_doc).map_err(|e| e.to_string())?;
        doc["analysis_scope"]["static_limited_omitted_seams"] = value;
        let doc = serde_json::to_string(&doc).map_err(|e| e.to_string())?;
        serde_json::from_str(&e2e_gate_json(Some(&doc), None)?).map_err(|e| e.to_string())
    };
    let zero = with_limited(json!(0))?;
    assert_eq!(zero["status"], "pass", "{zero}");
    assert_eq!(zero["warnings"], json!([]), "{zero}");
    let three = with_limited(json!(3))?;
    assert_eq!(three["status"], "advisory", "{three}");
    assert!(
        three["warnings"][0]
            .as_str()
            .is_some_and(|w| w.contains("static_limited_omitted_seams: 3 seam(s)")),
        "{three}"
    );
    for malformed in [json!("3"), json!(-1), json!(1.5), json!([3])] {
        let gate = with_limited(malformed)?;
        assert_eq!(gate["status"], "advisory", "{gate}");
        assert!(
            gate["warnings"][0]
                .as_str()
                .is_some_and(|w| w.contains("malformed static_limited_omitted_seams")),
            "{gate}"
        );
    }

    // #12940: a review stopped by its budget is never a clean pass, even with
    // no candidates; the same absent/zero/positive/malformed rule.
    let with_stopped = |value: Value| -> Result<Value, String> {
        let mut doc: Value = serde_json::from_str(&clean_doc).map_err(|e| e.to_string())?;
        doc["analysis_scope"]["budget_stopped_seams"] = value;
        let doc = serde_json::to_string(&doc).map_err(|e| e.to_string())?;
        serde_json::from_str(&e2e_gate_json(Some(&doc), None)?).map_err(|e| e.to_string())
    };
    let zero = with_stopped(json!(0))?;
    assert_eq!(zero["status"], "pass", "{zero}");
    assert_eq!(zero["warnings"], json!([]), "{zero}");
    let stopped = with_stopped(json!(200))?;
    assert_eq!(stopped["status"], "advisory", "{stopped}");
    assert!(
        stopped["warnings"][0]
            .as_str()
            .is_some_and(|w| w.contains("budget_stopped_seams: 200 scoped seam(s)")),
        "{stopped}"
    );
    for malformed in [json!("200"), json!(-1), json!(1.5), json!([200])] {
        let gate = with_stopped(malformed)?;
        assert_eq!(gate["status"], "advisory", "{gate}");
        assert!(
            gate["warnings"][0]
                .as_str()
                .is_some_and(|w| w.contains("malformed budget_stopped_seams")),
            "{gate}"
        );
    }

    // #17231: a changed file absent from the working tree follows the
    // parser_declined_files list rule: empty is silent, a listed file warns
    // with its name, anything that is not a list of strings is malformed.
    let with_absent = |value: Value| -> Result<Value, String> {
        let mut doc: Value = serde_json::from_str(&clean_doc).map_err(|e| e.to_string())?;
        doc["analysis_scope"]["absent_changed_files"] = value;
        let doc = serde_json::to_string(&doc).map_err(|e| e.to_string())?;
        serde_json::from_str(&e2e_gate_json(Some(&doc), None)?).map_err(|e| e.to_string())
    };
    let empty = with_absent(json!([]))?;
    assert_eq!(empty["status"], "pass", "{empty}");
    assert_eq!(empty["warnings"], json!([]), "{empty}");
    let absent = with_absent(json!(["src/gone.rs"]))?;
    assert_eq!(absent["status"], "advisory", "{absent}");
    assert_eq!(absent["summary"]["evaluated"], 0, "{absent}");
    assert!(
        absent["warnings"][0]
            .as_str()
            .is_some_and(|w| w.contains("absent_changed_files") && w.contains("`src/gone.rs`")),
        "{absent}"
    );
    for malformed in [json!("src/gone.rs"), json!([7]), json!({"a": 1})] {
        let gate = with_absent(malformed)?;
        assert_eq!(gate["status"], "advisory", "{gate}");
        assert!(
            gate["warnings"][0]
                .as_str()
                .is_some_and(|w| w.contains("malformed absent_changed_files")),
            "{gate}"
        );
    }

    let shallow_doc = e2e_real_review_doc("pub fn early(n: i32) -> bool { n >= 10 }\n")?;
    let plain: Value = serde_json::from_str(&e2e_gate_json(Some(&shallow_doc), None)?)
        .map_err(|e| e.to_string())?;
    let sibling = with_declined(&shallow_doc, json!(["src/other.rs", "src/more.rs"]))?;
    assert!(plain["summary"]["evaluated"].as_u64() >= Some(1), "{plain}");
    assert_eq!(sibling["decisions"], plain["decisions"]);
    assert_eq!(sibling["summary"], plain["summary"]);
    assert!(
        sibling["warnings"][0]
            .as_str()
            .is_some_and(|w| w.contains("`src/other.rs`, `src/more.rs`")),
        "{sibling}"
    );
    Ok(())
}

/// #22086: one function holds the same comparison twice, so two seams share a
/// canonical gap. A record decides only for its own seam, unless an edit may
/// have moved the seam since the ledger was written.
#[test]
fn a_ledger_record_for_the_other_seam_of_a_gap_does_not_name_a_finding() {
    let item = |seam: &str| json!({"seam_id": seam, "canonical_gap_id": "gap:rust:twice"});
    let record = |seam: &str, suppressed: bool| {
        let mut record = candidate_from_guidance_item("comments", &item(seam), suppressed);
        record.source = "gap_decision_ledger".to_string();
        record
    };
    let outcome = |findings: &[&str], records: &[GateCandidate]| {
        let findings: Vec<Value> = findings.iter().map(|seam| item(seam)).collect();
        let outside = guidance_candidates_outside_ledger(&json!({ "comments": findings }), records);
        (
            outside.unrecorded.len(),
            outside.declined.len(),
            outside.declined_records,
        )
    };
    // The ledger judges neither record. Only the first is the finding's own;
    // the second keeps its place in the decisions.
    let both = [record("first", false), record("second", false)];
    assert_eq!(outcome(&["first"], &both), (0, 1, vec![0]));
    assert_eq!(outcome(&["first", "second"], &both), (0, 2, vec![0, 1]));
    // A suppressed record hides its own finding, not the open one beside it.
    let suppressed = [record("first", true)];
    assert_eq!(outcome(&["first", "second"], &suppressed), (1, 0, vec![]));
    // One finding and one record whose seams differ: the seam has moved.
    assert_eq!(outcome(&["moved"], &suppressed), (0, 0, vec![]));
}

/// #21204: the gate judges only the seams the review listed, so a cap that
/// may have dropped a changed-line seam is never a silent result. Absent or
/// zero stays silent, and so does a producer statement that no dropped seam
/// sits on a changed line; a positive count warns with the number, and a
/// malformed count or statement warns too. The listed decisions are untouched.
#[test]
fn cap_omitted_scope_warning_follows_the_disclosed_count() -> Result<(), String> {
    const STATEMENT: &str = "cap_omitted_seams_may_include_changed_lines";
    let with_cap =
        |doc: &str, count: Option<Value>, statement: Option<Value>| -> Result<Value, String> {
            let mut doc: Value = serde_json::from_str(doc).map_err(|e| e.to_string())?;
            let scope = doc["analysis_scope"]
                .as_object_mut()
                .ok_or("review document has no analysis_scope object")?;
            scope.remove(STATEMENT);
            match count {
                Some(count) => scope.insert("cap_omitted_seams".to_string(), count),
                None => scope.remove("cap_omitted_seams"),
            };
            if let Some(statement) = statement {
                scope.insert(STATEMENT.to_string(), statement);
            }
            let doc = serde_json::to_string(&doc).map_err(|e| e.to_string())?;
            serde_json::from_str(&e2e_gate_json(Some(&doc), None)?).map_err(|e| e.to_string())
        };
    let clean_doc = e2e_real_review_doc("pub fn unrelated() {}\n")?;
    // The real producer always emits the count, zero when nothing was dropped.
    let produced: Value = serde_json::from_str(&clean_doc).map_err(|e| e.to_string())?;
    assert_eq!(
        produced["analysis_scope"]["cap_omitted_seams"], 0,
        "{produced}"
    );

    for (count, statement) in [
        (None, None),
        (Some(json!(0)), None),
        (Some(json!(4)), Some(json!(false))),
    ] {
        let silent = with_cap(&clean_doc, count.clone(), statement.clone())?;
        assert_eq!(
            silent["status"], "pass",
            "{count:?} {statement:?}: {silent}"
        );
        assert_eq!(
            silent["warnings"],
            json!([]),
            "{count:?} {statement:?}: {silent}"
        );
    }

    for statement in [None, Some(json!(true))] {
        let capped = with_cap(&clean_doc, Some(json!(4)), statement.clone())?;
        assert_eq!(capped["status"], "advisory", "{statement:?}: {capped}");
        assert_eq!(
            capped["warnings"].as_array().map(Vec::len),
            Some(1),
            "{statement:?}: {capped}"
        );
        assert!(
            capped["warnings"][0].as_str().is_some_and(|w| {
                w.contains("cap_omitted_seams: 4 seam(s)") && w.contains("split the change")
            }),
            "{statement:?}: {capped}"
        );
    }

    for malformed in [json!("4"), json!(-1), json!(1.5), json!([4]), Value::Null] {
        let gate = with_cap(&clean_doc, Some(malformed.clone()), None)?;
        assert_eq!(gate["status"], "advisory", "{malformed}: {gate}");
        assert!(
            gate["warnings"][0]
                .as_str()
                .is_some_and(|w| w.contains("malformed cap_omitted_seams,")),
            "{malformed}: {gate}"
        );
    }
    // A malformed count is not rescued by the statement, and a statement that
    // is not a boolean does not silence a positive count.
    let unrescued = with_cap(&clean_doc, Some(json!("4")), Some(json!(false)))?;
    assert_eq!(unrescued["status"], "advisory", "{unrescued}");
    for malformed in [json!("false"), json!(0), Value::Null] {
        let gate = with_cap(&clean_doc, Some(json!(4)), Some(malformed.clone()))?;
        assert_eq!(gate["status"], "advisory", "{malformed}: {gate}");
        assert!(
            gate["warnings"][0].as_str().is_some_and(|w| {
                w.contains("malformed cap_omitted_seams_may_include_changed_lines")
            }),
            "{malformed}: {gate}"
        );
    }

    // The warning changes no decision: the listed candidates are judged as before.
    let shallow_doc = e2e_real_review_doc("pub fn early(n: i32) -> bool { n >= 10 }\n")?;
    let plain = with_cap(&shallow_doc, Some(json!(0)), None)?;
    let capped = with_cap(&shallow_doc, Some(json!(4)), None)?;
    assert!(plain["summary"]["evaluated"].as_u64() >= Some(1), "{plain}");
    assert_eq!(capped["decisions"], plain["decisions"]);
    assert_eq!(capped["summary"], plain["summary"]);
    assert!(
        capped["warnings"]
            .to_string()
            .contains("cap_omitted_seams: 4 seam(s)"),
        "{capped}"
    );
    Ok(())
}

// ---- #9599: gap-ledger path with a producer coverage disclosure ----

/// Real chain for one project: full Rust inventory -> repo-exposure JSON
/// (production writer) -> gap decision ledger (production builder/renderer).
fn e2e_real_ledger(lib_source: &str) -> Result<String, String> {
    let root = e2e_fixed_root()?;
    e2e_write_project(&root, lib_source)?;
    let rendered = e2e_real_ledger_at(&root, &crate::config::RiprConfig::default())?;
    ignore_remove_dir_all(root);
    Ok(rendered)
}

fn e2e_real_ledger_at(root: &Path, config: &crate::config::RiprConfig) -> Result<String, String> {
    use crate::output::gap_decision_ledger::{
        GapDecisionLedgerInput, GapDecisionLedgerSourceKind, build_gap_decision_ledger_report,
        render_gap_decision_ledger_json,
    };
    let report = crate::analysis::inventory_classified_seams_report_at_with_config(root, config)?;
    let generated_skip = crate::output::repo_exposure::GeneratedRustSkip::from_parts(
        report.skipped_generated.clone(),
        report.naming_only_skips.clone(),
        report.declined_rust_files.clone(),
    );
    let context = crate::agent::artifact::RepoExposureArtifactContext::for_repo_exposure(
        root.to_path_buf(),
        "draft".to_string(),
        None,
        config,
    )?
    .with_rust_inventory(
        report.corpus_key.as_ref(),
        report.portable_workspace_identity.as_deref(),
        &report.analyzed_production_files,
    );
    let mut bytes = Vec::new();
    crate::output::repo_exposure::write_repo_exposure_json_with_context(
        &report.classified,
        report.limit_info.as_ref(),
        None,
        None,
        generated_skip.as_ref(),
        &report.evidence_limitations,
        crate::analysis::owner_opt_out::RepoOwnerOptOuts::default(),
        &context,
        &mut bytes,
    )?;
    let exposure = String::from_utf8(bytes).map_err(|err| err.to_string())?;
    let ledger = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: root.to_string_lossy().to_string(),
        generated_at: "2026-01-01T00:00:00Z".to_string(),
        source_kind: GapDecisionLedgerSourceKind::RepoExposure,
        records_path: "repo-exposure.json".to_string(),
        records_json: Ok(exposure),
    });
    render_gap_decision_ledger_json(&ledger)
}

fn e2e_real_gate_from_ledger_at(root: &Path, ledger: &str) -> Result<String, String> {
    fs::write(root.join("ledger.json"), ledger).map_err(|err| err.to_string())?;
    let input = GateEvaluateInput {
        root: root.to_path_buf(),
        repo_exposure: None,
        pr_guidance: None,
        gap_ledger: Some(PathBuf::from("ledger.json")),
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode: GateMode::Acknowledgeable,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };
    render_gate_decision_json(&build_gate_decision_report(&input)?)
}

#[test]
fn e2e_ledger_coverage_rejects_role_only_source_changes() -> Result<(), String> {
    let root = temp_dir("gate-e2e-ledger-roles-9599")?;
    e2e_write_project(&root, "pub fn unrelated() {}\n")?;
    fs::write(root.join("tests/tool.rs"), "pub fn helper() {}\n").map_err(|err| err.to_string())?;
    fs::write(
        root.join("ripr.toml"),
        "[analysis]\nproduction_like_targets = [\"tests/tool.rs\"]\n",
    )
    .map_err(|err| err.to_string())?;
    let config = crate::config::load_for_root(&root).map_err(|err| err.to_string())?;
    let ledger = e2e_real_ledger_at(&root, &config)?;
    let captured: Value = serde_json::from_str(&ledger).map_err(|err| err.to_string())?;
    assert!(
        captured["analysis_coverage"]["corpus"]["analyzed_production_files"]
            .as_array()
            .is_some_and(|files| files.contains(&json!("tests/tool.rs"))),
        "{captured}",
    );
    let gate: Value = serde_json::from_str(&e2e_real_gate_from_ledger_at(&root, &ledger)?)
        .map_err(|err| err.to_string())?;
    assert_eq!(
        gate["analysis_scope"]["scope"], "rust_workspace_complete",
        "{gate}"
    );
    fs::remove_file(root.join("ripr.toml")).map_err(|err| err.to_string())?;
    let config = crate::config::load_for_root(&root).map_err(|err| err.to_string())?;
    let current = e2e_real_ledger_at(&root, &config)?;
    let current: Value = serde_json::from_str(&current).map_err(|err| err.to_string())?;
    assert_eq!(
        current["analysis_coverage"]["corpus"]["files_content_hash"],
        captured["analysis_coverage"]["corpus"]["files_content_hash"],
        "the Rust corpus bytes are unchanged; only source-role policy changed",
    );
    assert!(
        !current["analysis_coverage"]["corpus"]["analyzed_production_files"]
            .as_array()
            .is_some_and(|files| files.contains(&json!("tests/tool.rs"))),
        "{current}",
    );
    let gate: Value = serde_json::from_str(&e2e_real_gate_from_ledger_at(&root, &ledger)?)
        .map_err(|err| err.to_string())?;
    assert_eq!(
        gate["analysis_scope"]["scope"], "gap_ledger_artifact",
        "{gate}"
    );
    ignore_remove_dir_all(root);
    Ok(())
}

/// #9599: a ledger produced under one set of non-Rust analysis inputs (config,
/// test intent, suppressions, build-feature environment) does not earn
/// coverage when gated under different ones, even with identical Rust bytes
/// and production-file membership.
#[test]
fn e2e_ledger_coverage_requires_matching_non_rust_analysis_inputs() -> Result<(), String> {
    let root = temp_dir("gate-e2e-ledger-inputs-9599")?;
    e2e_write_project(&root, "pub fn unrelated() {}\n")?;
    let config = crate::config::load_for_root(&root).map_err(|err| err.to_string())?;
    let ledger = e2e_real_ledger_at(&root, &config)?;
    let captured: Value = serde_json::from_str(&ledger).map_err(|err| err.to_string())?;
    assert_eq!(
        captured["analysis_coverage"]["corpus"]["analysis_inputs"]
            .as_object()
            .map(|inputs| inputs.len()),
        Some(8),
        "{captured}"
    );
    let scope_of = |root: &Path, ledger: &str| -> Result<Value, String> {
        let gate: Value = serde_json::from_str(&e2e_real_gate_from_ledger_at(root, ledger)?)
            .map_err(|err| err.to_string())?;
        Ok(gate["analysis_scope"].clone())
    };
    let scope = scope_of(&root, &ledger)?;
    assert_eq!(scope["scope"], "rust_workspace_complete");
    assert!(scope.get("coverage_refused").is_none());

    let intent = root.join(".ripr").join("test_intent.toml");
    let suppressions = root.join(config.suppressions().path());
    for (name, class, path, text) in [
        (
            "config",
            "config",
            root.join("ripr.toml"),
            "[analysis]\n# changed\n",
        ),
        ("test_intent", "test_intent", intent, "# changed\n"),
        ("suppressions", "suppressions", suppressions, "# changed\n"),
        (
            "manifest harness",
            "workspace_manifests",
            root.join("Cargo.toml"),
            "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[[test]]\nname = \"boundary\"\npath = \"tests/boundary.rs\"\nharness = false\n",
        ),
        (
            "lockfile",
            "lockfile",
            root.join("Cargo.lock"),
            "# changed\n",
        ),
    ] {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        fs::write(&path, text).map_err(|err| err.to_string())?;
        let scope = scope_of(&root, &ledger)?;
        assert_eq!(scope["scope"], "gap_ledger_artifact", "{name}");
        assert!(
            scope["coverage_refused"]
                .as_array()
                .is_some_and(|classes| classes.contains(&json!(class))),
            "{name}: {scope}"
        );
        fs::remove_file(&path).map_err(|err| err.to_string())?;
        assert_eq!(
            scope_of(&root, &ledger)?["scope"],
            "rust_workspace_complete",
            "{name} restored"
        );
    }

    // A ledger produced under other build features / toolchain / analyzer
    // inputs (disclosed hashes differ from the gate's recomputation) is
    // refused, naming the class; a removed or blanked identity establishes
    // nothing.
    for (key, class) in [
        ("cfg_features_hash", "cfg_features"),
        ("toolchain_hash", "toolchain"),
        ("analyzer_version", "analyzer_version"),
    ] {
        let mut other = captured.clone();
        other["analysis_coverage"]["corpus"]["analysis_inputs"][key] = json!("different");
        let other = serde_json::to_string(&other).map_err(|err| err.to_string())?;
        let scope = scope_of(&root, &other)?;
        assert_eq!(scope["scope"], "gap_ledger_artifact", "{key}");
        assert_eq!(scope["coverage_refused"], json!([class]), "{key}");
    }
    for patch in [None, Some("cfg_features_hash")] {
        let mut stripped = captured.clone();
        match patch {
            None => {
                if let Some(corpus) = stripped["analysis_coverage"]["corpus"].as_object_mut() {
                    corpus.remove("analysis_inputs");
                }
            }
            Some(key) => {
                stripped["analysis_coverage"]["corpus"]["analysis_inputs"][key] = json!("");
            }
        }
        let stripped = serde_json::to_string(&stripped).map_err(|err| err.to_string())?;
        assert_eq!(scope_of(&root, &stripped)?["scope"], "gap_ledger_artifact");
    }
    ignore_remove_dir_all(root);
    Ok(())
}

const PORTABLE_PACKAGE: &str = "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
/// Test trees live under the checkout (`.cargo/config.toml` points `TMPDIR`
/// into `target`), whose own workspace manifest and lockfile are ancestors. A
/// self-contained tree declares its own `[workspace]` (Cargo stops its search
/// for a workspace root there) and carries its own `Cargo.lock`; otherwise the
/// portable identity is withheld and the route could not be exercised.
const PORTABLE_MANIFEST: &str =
    "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n";
const PORTABLE_CARGO_CONFIG: &str = "[build]\njobs = 1\n";
const PORTABLE_TOOLCHAIN: &str = "[toolchain]\nchannel = \"stable\"\n";

fn portable_write_tree(root: &Path) -> Result<(), String> {
    e2e_write_project(root, "pub fn unrelated() {}\n")?;
    for (path, text) in [
        ("Cargo.toml", PORTABLE_MANIFEST),
        ("Cargo.lock", "# lock\n"),
        (".cargo/config.toml", PORTABLE_CARGO_CONFIG),
        ("rust-toolchain.toml", PORTABLE_TOOLCHAIN),
    ] {
        let full = root.join(path);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        fs::write(full, text).map_err(|err| err.to_string())?;
    }
    portable_assert_self_contained(root)
}

/// The fixture owns the Cargo inputs the portable identity would otherwise
/// refuse to describe: its own `Cargo.lock` and its own `[workspace]` table.
fn portable_assert_self_contained(root: &Path) -> Result<(), String> {
    if !root.join("Cargo.lock").is_file() {
        return Err("the fixture carries its own Cargo.lock".to_string());
    }
    let manifest = fs::read_to_string(root.join("Cargo.toml")).map_err(|err| err.to_string())?;
    let table = manifest
        .parse::<toml::Table>()
        .map_err(|err| err.to_string())?;
    if !table.contains_key("workspace") {
        return Err("the fixture declares its own [workspace]".to_string());
    }
    Ok(())
}

fn portable_copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    fs::create_dir_all(to).map_err(|err| err.to_string())?;
    for entry in fs::read_dir(from).map_err(|err| err.to_string())? {
        let entry = entry.map_err(|err| err.to_string())?;
        let target = to.join(entry.file_name());
        if entry.file_type().map_err(|err| err.to_string())?.is_dir() {
            portable_copy_tree(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target).map_err(|err| err.to_string())?;
        }
    }
    Ok(())
}

/// The gate decision (JSON, Markdown) for `ledger` read at `root`.
fn portable_gate_at(root: &Path, ledger: &str) -> Result<(Value, String), String> {
    fs::write(root.join("ledger.json"), ledger).map_err(|err| err.to_string())?;
    let input = GateEvaluateInput {
        root: root.to_path_buf(),
        repo_exposure: None,
        pr_guidance: None,
        gap_ledger: Some(PathBuf::from("ledger.json")),
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode: GateMode::Acknowledgeable,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };
    let report = build_gate_decision_report(&input)?;
    let json = serde_json::from_str(&render_gate_decision_json(&report)?)
        .map_err(|err| err.to_string())?;
    Ok((json, render_gate_decision_markdown(&report)))
}

/// #10166: a ledger made in checkout A earns the workspace scope in a
/// byte-identical copy at path B on in-tree inputs, and says that machine-level
/// Cargo setup was not compared. The same-path gate carries no such disclosure.
/// Every in-tree difference, an older ledger and an out-of-root member refuse.
#[test]
fn e2e_ledger_coverage_crosses_checkout_paths_only_on_matching_in_tree_inputs() -> Result<(), String>
{
    let a = temp_dir("gate-portable-a-10166")?;
    let b = temp_dir("gate-portable-b-10166")?;
    portable_write_tree(&a)?;
    portable_copy_tree(&a, &b)?;
    let config = crate::config::load_for_root(&a).map_err(|err| err.to_string())?;
    let ledger = e2e_real_ledger_at(&a, &config)?;
    let captured: Value = serde_json::from_str(&ledger).map_err(|err| err.to_string())?;
    assert!(
        captured["analysis_coverage"]["corpus"]["portable_workspace_identity"]
            .as_str()
            .is_some_and(|identity| !identity.is_empty()),
        "{captured}"
    );
    // The fixture really crosses the machine-bound identity.
    let machine_bound = |root: &Path| {
        crate::analysis::workspace_cache_key_at_with_config(root, &config)
            .map(|key| key.workspace_manifests_hash)
    };
    assert_ne!(machine_bound(&a)?, machine_bound(&b)?);

    // Same path: today's route, no portable disclosure.
    let (same, same_markdown) = portable_gate_at(&a, &ledger)?;
    assert_eq!(same["analysis_scope"]["scope"], "rust_workspace_complete");
    assert!(
        same["analysis_scope"]
            .get("workspace_inputs_compared")
            .is_none()
    );
    assert!(!same_markdown.contains("Workspace inputs compared"));

    // Another path: admitted on in-tree inputs, disclosed in both outputs.
    let (other, markdown) = portable_gate_at(&b, &ledger)?;
    let scope = &other["analysis_scope"];
    assert_eq!(scope["scope"], "rust_workspace_complete", "{other}");
    assert_eq!(scope["workspace_inputs_compared"], "in_tree_only");
    let note = scope["workspace_inputs_note"].as_str().ok_or("note")?;
    assert!(note.contains("outside the checkout"), "{note}");
    assert!(scope.get("coverage_refused").is_none());
    assert!(
        markdown.contains("## Workspace inputs compared"),
        "{markdown}"
    );
    assert!(markdown.contains(note), "{markdown}");

    let refused_in_b = |ledger: &str, class: &str, why: &str| -> Result<(), String> {
        let (gate, _) = portable_gate_at(&b, ledger)?;
        let scope = &gate["analysis_scope"];
        assert_eq!(scope["scope"], "gap_ledger_artifact", "{why}: {gate}");
        assert!(
            scope["coverage_refused"]
                .as_array()
                .is_some_and(|classes| classes.contains(&json!(class))),
            "{why}: {scope}"
        );
        assert!(scope.get("workspace_inputs_compared").is_none(), "{why}");
        Ok(())
    };
    // Each in-tree difference at B refuses, then restoring B admits again.
    for (name, path, changed, original, class) in [
        (
            "in-root cargo config",
            ".cargo/config.toml",
            "[build]\njobs = 2\n",
            PORTABLE_CARGO_CONFIG,
            "workspace_manifests",
        ),
        (
            "Cargo.toml",
            "Cargo.toml",
            "[package]\nname = \"q\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
            PORTABLE_MANIFEST,
            "workspace_manifests",
        ),
        (
            "Cargo.lock",
            "Cargo.lock",
            "# changed\n",
            "# lock\n",
            "lockfile",
        ),
        (
            "rust-toolchain.toml",
            "rust-toolchain.toml",
            "[toolchain]\nchannel = \"beta\"\n",
            PORTABLE_TOOLCHAIN,
            "workspace_manifests",
        ),
        (
            "source file",
            "src/lib.rs",
            "pub fn unrelated() { let _ = 1; }\n",
            "pub fn unrelated() {}\n",
            "content",
        ),
    ] {
        fs::write(b.join(path), changed).map_err(|err| err.to_string())?;
        refused_in_b(&ledger, class, name)?;
        fs::write(b.join(path), original).map_err(|err| err.to_string())?;
        let (restored, _) = portable_gate_at(&b, &ledger)?;
        assert_eq!(
            restored["analysis_scope"]["scope"], "rust_workspace_complete",
            "{name} restored"
        );
    }

    // An older ledger (no portable identity) and a tampered one stay refused.
    let mut older = captured.clone();
    if let Some(corpus) = older["analysis_coverage"]["corpus"].as_object_mut() {
        corpus.remove("portable_workspace_identity");
    }
    let older = serde_json::to_string(&older).map_err(|err| err.to_string())?;
    refused_in_b(&older, "workspace_manifests", "older ledger")?;
    let mut other_tree = captured.clone();
    other_tree["analysis_coverage"]["corpus"]["portable_workspace_identity"] = json!("different");
    let other_tree = serde_json::to_string(&other_tree).map_err(|err| err.to_string())?;
    refused_in_b(&other_tree, "workspace_manifests", "different identity")?;

    // The machine-bound classes are the only ones the portable route may
    // excuse: a ledger from another config stays refused.
    let mut other_config = captured.clone();
    other_config["analysis_coverage"]["corpus"]["analysis_inputs"]["config_hash"] =
        json!("different");
    let other_config = serde_json::to_string(&other_config).map_err(|err| err.to_string())?;
    refused_in_b(&other_config, "config", "other config")?;

    // `toolchain` may differ beside `workspace_manifests` (another path with
    // another environment label) and is then excused with the same disclosure.
    let mut other_toolchain = captured.clone();
    other_toolchain["analysis_coverage"]["corpus"]["analysis_inputs"]["toolchain_hash"] =
        json!("different");
    let other_toolchain = serde_json::to_string(&other_toolchain).map_err(|err| err.to_string())?;
    let (both, _) = portable_gate_at(&b, &other_toolchain)?;
    assert_eq!(
        both["analysis_scope"]["scope"], "rust_workspace_complete",
        "{both}"
    );
    assert_eq!(
        both["analysis_scope"]["workspace_inputs_compared"],
        "in_tree_only"
    );
    // A `toolchain` difference ALONE (same path, so the machine-bound
    // manifests identity matches) is never admitted: nothing but a real change
    // of environment explains it.
    let (alone, _) = portable_gate_at(&a, &other_toolchain)?;
    assert_eq!(
        alone["analysis_scope"]["scope"], "gap_ledger_artifact",
        "{alone}"
    );
    assert_eq!(
        alone["analysis_scope"]["coverage_refused"],
        json!(["toolchain"]),
        "{alone}"
    );
    assert!(
        alone["analysis_scope"]
            .get("workspace_inputs_compared")
            .is_none()
    );

    // The marker is the gate's own finding: a ledger that plants it in its
    // analysis coverage, gated on the same path with everything matching,
    // carries no portable-route disclosure.
    let mut planted = captured.clone();
    planted["analysis_coverage"]["accepted_on_in_tree_inputs"] = json!(true);
    let planted = serde_json::to_string(&planted).map_err(|err| err.to_string())?;
    let (marked, marked_markdown) = portable_gate_at(&a, &planted)?;
    assert_eq!(
        marked["analysis_scope"]["scope"], "rust_workspace_complete",
        "{marked}"
    );
    assert!(
        marked["analysis_scope"]
            .get("workspace_inputs_compared")
            .is_none(),
        "{marked}"
    );
    assert!(!marked_markdown.contains("Workspace inputs compared"));

    ignore_remove_dir_all(a);
    ignore_remove_dir_all(b);
    Ok(())
}

/// #10166: a workspace member outside the checkout makes the tree depend on
/// files the identity cannot describe root-relatively, so the ledger carries no
/// portable identity and another path stays refused.
#[test]
fn e2e_ledger_coverage_with_out_of_root_member_stays_path_bound() -> Result<(), String> {
    let a = temp_dir("gate-portable-outside-a-10166")?;
    let b = temp_dir("gate-portable-outside-b-10166")?;
    portable_write_tree(&a)?;
    fs::write(
        a.join("Cargo.toml"),
        format!("{PORTABLE_PACKAGE}\n[workspace]\nmembers = [\".\", \"../outside-member\"]\n"),
    )
    .map_err(|err| err.to_string())?;
    portable_copy_tree(&a, &b)?;
    let config = crate::config::load_for_root(&a).map_err(|err| err.to_string())?;
    let ledger = e2e_real_ledger_at(&a, &config)?;
    let captured: Value = serde_json::from_str(&ledger).map_err(|err| err.to_string())?;
    assert_eq!(
        captured["analysis_coverage"]["scope"], "rust_workspace",
        "the producer still discloses coverage: {captured}"
    );
    assert!(
        captured["analysis_coverage"]["corpus"]
            .get("portable_workspace_identity")
            .is_none(),
        "{captured}"
    );
    let (same, _) = portable_gate_at(&a, &ledger)?;
    assert_eq!(same["analysis_scope"]["scope"], "rust_workspace_complete");
    let (other, _) = portable_gate_at(&b, &ledger)?;
    assert_eq!(
        other["analysis_scope"]["scope"], "gap_ledger_artifact",
        "{other}"
    );
    assert!(
        other["analysis_scope"]["coverage_refused"]
            .as_array()
            .is_some_and(|classes| classes.contains(&json!("workspace_manifests"))),
        "{other}"
    );
    ignore_remove_dir_all(a);
    ignore_remove_dir_all(b);
    Ok(())
}

#[test]
fn e2e_ledger_workspace_coverage_resolves_only_in_scope_rust_gaps() -> Result<(), String> {
    let shallow = "pub fn early(n: i32) -> bool { n >= 10 }\n";
    let ledger0 = e2e_real_ledger(shallow)?;
    let ledger0_value: Value = serde_json::from_str(&ledger0).map_err(|err| err.to_string())?;
    let records = ledger0_value["records"]
        .as_array()
        .ok_or("records missing")?;
    assert!(!records.is_empty(), "{ledger0}");
    assert_eq!(
        ledger0_value["analysis_coverage"]["scope"], "rust_workspace",
        "{ledger0}"
    );

    // Baseline entries derived from the real gate decision over this ledger
    // (repo-scoped records are not gate candidates, so `baseline create`
    // would skip them; the identity fields are copied, not authored).
    let gate0 = e2e_gate_json_in(None, Some(&ledger0), Some(shallow))?;
    let gate0_value: Value = serde_json::from_str(&gate0).map_err(|err| err.to_string())?;
    let entries = gate0_value["decisions"]
        .as_array()
        .ok_or("decisions missing")?
        .iter()
        .map(|decision| {
            json!({
                "identity": {"canonical_gap_id": decision["canonical_gap_id"].clone()},
                "path": decision["placement"]["path"].clone(),
                "line": decision["placement"]["line"].clone(),
                "static_class": decision["static_class"].clone(),
                "decision": "advisory",
            })
        })
        .collect::<Vec<_>>();
    let captured = entries.len();
    assert!(captured >= 1, "{gate0}");
    assert_eq!(entries[0]["path"], "src/lib.rs");
    let baseline = serde_json::to_string(&json!({
        "schema_version": "0.1",
        "kind": "gate_baseline",
        "entries": entries,
    }))
    .map_err(|err| err.to_string())?;

    // Analyzed fixed gap: the file is gone from the records but the producer
    // disclosed whole-workspace coverage, so every captured entry resolves.
    let fixed = e2e_real_ledger("pub fn unrelated() {}\n")?;
    let unrelated = "pub fn unrelated() {}\n";
    let (delta, after, updated) =
        e2e_delta_and_update_in(None, Some(&fixed), &baseline, Some(unrelated))?;
    assert_eq!(
        delta["analysis_scope"]["scope"], "rust_workspace_complete",
        "{delta}"
    );
    assert_eq!(delta["delta"]["resolved"], captured as u64, "{delta}");
    assert_eq!(after, 0, "{updated}");

    // Filtered ledger, same file: the surviving record set no longer matches
    // the coverage digest, so absence proves nothing and nothing is removed.
    let mut filtered: Value = serde_json::from_str(&ledger0).map_err(|err| err.to_string())?;
    filtered["records"] = json!([]);
    let filtered = serde_json::to_string(&filtered).map_err(|err| err.to_string())?;
    let (delta, after, _) =
        e2e_delta_and_update_in(None, Some(&filtered), &baseline, Some(shallow))?;
    assert_eq!(
        delta["analysis_scope"]["scope"], "gap_ledger_artifact",
        "{delta}"
    );
    assert_eq!(delta["delta"]["resolved"], 0, "{delta}");
    assert_eq!(after, captured);

    // Parser-declined file: the producer run is not complete, so there is no
    // coverage disclosure and the same baseline stays not_evaluated.
    let declined = format!(
        "{shallow}pub fn deep() {{ {}{} }}\n",
        "{".repeat(400),
        "}".repeat(400)
    );
    let declined_ledger = e2e_real_ledger(&declined)?;
    let declined_value: Value =
        serde_json::from_str(&declined_ledger).map_err(|err| err.to_string())?;
    assert!(declined_value.get("analysis_coverage").is_none());
    let (delta, after, _) =
        e2e_delta_and_update_in(None, Some(&declined_ledger), &baseline, Some(&declined))?;
    assert_eq!(delta["delta"]["resolved"], 0, "{delta}");
    assert_eq!(after, captured);

    // A non-Rust baseline path is outside what the Rust workspace run read.
    let mut python_baseline: Value =
        serde_json::from_str(&baseline).map_err(|err| err.to_string())?;
    if let Some(entries) = python_baseline["entries"].as_array_mut() {
        for entry in entries {
            entry["path"] = json!("scripts/tool.py");
        }
    }
    let python_baseline = serde_json::to_string(&python_baseline).map_err(|err| err.to_string())?;
    let (delta, after, _) =
        e2e_delta_and_update_in(None, Some(&fixed), &python_baseline, Some(unrelated))?;
    assert_eq!(delta["delta"]["resolved"], 0, "{delta}");
    assert_eq!(after, captured);

    // Rust-looking paths the producer's walk never read, or that name a
    // different file than the run saw, are not evaluated either.
    for path in [
        "../outside/x.rs",
        "/abs/y.rs",
        "target/debug/build/gen.rs",
        "fixtures/case/src/lib.rs",
        "src/lib.rs ",
        "src/./lib.rs",
    ] {
        let mut odd: Value = serde_json::from_str(&baseline).map_err(|err| err.to_string())?;
        if let Some(entries) = odd["entries"].as_array_mut() {
            for entry in entries {
                entry["path"] = json!(path);
            }
        }
        let odd = serde_json::to_string(&odd).map_err(|err| err.to_string())?;
        let (delta, after, _) = e2e_delta_and_update_in(None, Some(&fixed), &odd, Some(unrelated))?;
        assert_eq!(delta["delta"]["resolved"], 0, "{path}: {delta}");
        assert_eq!(after, captured, "{path}");
    }

    // Stale corpus: the ledger describes an older tree than the one being
    // gated, so the disclosure is not upgraded and nothing resolves.
    let (delta, after, _) = e2e_delta_and_update_in(None, Some(&fixed), &baseline, Some(shallow))?;
    assert_eq!(
        delta["analysis_scope"]["scope"], "gap_ledger_artifact",
        "{delta}"
    );
    assert_eq!(delta["delta"]["resolved"], 0, "{delta}");
    assert_eq!(after, captured);

    // A tampered digest loses its coverage even on the matching tree.
    let mut tampered: Value = serde_json::from_str(&fixed).map_err(|err| err.to_string())?;
    tampered["analysis_coverage"]["records_digest"] = json!("sha256:00");
    let tampered = serde_json::to_string(&tampered).map_err(|err| err.to_string())?;
    let (delta, after, _) =
        e2e_delta_and_update_in(None, Some(&tampered), &baseline, Some(unrelated))?;
    assert_eq!(delta["delta"]["resolved"], 0, "{delta}");
    assert_eq!(after, captured);

    // Missing, malformed or unverified membership cannot establish coverage,
    // even when the unchanged record digest and Rust bytes still match.
    for files in [
        Value::Null,
        json!("src/lib.rs"),
        json!([7]),
        json!(["src/lib.rs", "src/lib.rs"]),
        json!(["src/../lib.rs"]),
        json!(["src/not-admitted.rs"]),
        json!([]),
    ] {
        let mut malformed: Value = serde_json::from_str(&fixed).map_err(|err| err.to_string())?;
        malformed["analysis_coverage"]["corpus"]["analyzed_production_files"] = files;
        let malformed = serde_json::to_string(&malformed).map_err(|err| err.to_string())?;
        let (delta, after, _) =
            e2e_delta_and_update_in(None, Some(&malformed), &baseline, Some(unrelated))?;
        assert_eq!(
            delta["analysis_scope"]["scope"], "gap_ledger_artifact",
            "{delta}"
        );
        assert_eq!(delta["delta"]["resolved"], 0, "{delta}");
        assert_eq!(after, captured);
    }
    let mut missing: Value = serde_json::from_str(&fixed).map_err(|err| err.to_string())?;
    if let Some(corpus) = missing["analysis_coverage"]["corpus"].as_object_mut() {
        corpus.remove("analyzed_production_files");
    }
    let missing = serde_json::to_string(&missing).map_err(|err| err.to_string())?;
    let (delta, after, _) =
        e2e_delta_and_update_in(None, Some(&missing), &baseline, Some(unrelated))?;
    assert_eq!(
        delta["analysis_scope"]["scope"], "gap_ledger_artifact",
        "{delta}"
    );
    assert_eq!(delta["delta"]["resolved"], 0, "{delta}");
    assert_eq!(after, captured);

    // A real record edited in place (same ids and count) while the original
    // digest is kept: the full-record digest no longer matches.
    let mut edited: Value = serde_json::from_str(&ledger0).map_err(|err| err.to_string())?;
    edited["records"][0]["gap_state"] = json!("edited_after_coverage");
    let edited = serde_json::to_string(&edited).map_err(|err| err.to_string())?;
    let (delta, after, _) = e2e_delta_and_update_in(None, Some(&edited), &baseline, Some(shallow))?;
    assert_eq!(delta["delta"]["resolved"], 0, "{delta}");
    assert_eq!(after, captured);

    // A pr-guidance document cannot carry the workspace scope: a hand-written
    // `rust_workspace_complete` is dropped and the baseline stays retained.
    let guidance = e2e_real_review_doc(unrelated)?;
    let mut forged: Value = serde_json::from_str(&guidance).map_err(|err| err.to_string())?;
    forged["analysis_scope"] = json!({
        "scope": "rust_workspace_complete",
        "run_status": "complete",
        "basis": "repo_exposure_complete_run",
        "corpus": {"scope": "rust_workspace", "cache_schema_version": "1.93", "files_content_hash": "0123456789abcdef"},
        "records_total": 0,
        "records_digest": "sha256:00",
        "downstream_consumable": true,
    });
    let forged = serde_json::to_string(&forged).map_err(|err| err.to_string())?;
    let (delta, after, _) = e2e_delta_and_update_in(Some(&forged), None, &baseline, None)?;
    assert_eq!(delta["delta"]["resolved"], 0, "{delta}");
    assert_eq!(after, captured);
    assert_ne!(
        delta["analysis_scope"]["scope"], "rust_workspace_complete",
        "{delta}"
    );
    Ok(())
}

/// #9599: a `ripr.toml` that fails to load means the gated tree's corpus cannot
/// be established, so a coverage disclosure that is otherwise current is not
/// upgraded.
#[test]
fn e2e_unloadable_config_keeps_gap_ledger_artifact_scope() -> Result<(), String> {
    let unrelated = "pub fn unrelated() {}\n";
    let ledger = e2e_real_ledger(unrelated)?;
    let fresh: Value = serde_json::from_str(&e2e_gate_json_with_files(
        None,
        Some(&ledger),
        Some(unrelated),
        &[],
    )?)
    .map_err(|err| err.to_string())?;
    assert_eq!(fresh["analysis_scope"]["scope"], "rust_workspace_complete");
    let broken: Value = serde_json::from_str(&e2e_gate_json_with_files(
        None,
        Some(&ledger),
        Some(unrelated),
        &[("ripr.toml", "this is = = not toml [")],
    )?)
    .map_err(|err| err.to_string())?;
    assert_eq!(broken["analysis_scope"]["scope"], "gap_ledger_artifact");
    Ok(())
}

#[cfg(unix)]
#[test]
fn e2e_real_ledger_symlink_file_keeps_baseline_debt() -> Result<(), String> {
    e2e_real_ledger_symlink_keeps_baseline_debt(false)
}

#[cfg(unix)]
#[test]
fn e2e_real_ledger_symlink_parent_keeps_baseline_debt() -> Result<(), String> {
    e2e_real_ledger_symlink_keeps_baseline_debt(true)
}

#[cfg(unix)]
fn e2e_real_ledger_symlink_keeps_baseline_debt(parent: bool) -> Result<(), String> {
    // Retained review 5623869444: identities originate in the actual
    // guidance -> gate -> baseline-create chain, never an authored scope.
    let shallow = "pub fn early(n: i32) -> bool { n >= 10 }\n";
    let original_gate = e2e_gate_json(Some(&e2e_real_review_doc(shallow)?), None)?;
    let captured = crate::output::baseline::baseline_create_report_from_gate_decision_json(
        "gate.json",
        "unix_ms:1",
        &original_gate,
    )?;
    let before = crate::output::baseline::baseline_entry_count(&captured);
    assert!(
        before > 0,
        "real production pipeline must produce baseline debt"
    );
    let baseline = crate::output::baseline::render_baseline_create_json(&captured)?;
    let root = temp_dir("gate-e2e-ledger-symlink-9599")?;
    e2e_write_project(&root, shallow)?;
    if parent {
        fs::create_dir_all(root.join("real")).map_err(|err| err.to_string())?;
        fs::rename(root.join("src"), root.join("real/src")).map_err(|err| err.to_string())?;
        std::os::unix::fs::symlink("real/src", root.join("src")).map_err(|err| err.to_string())?;
    } else {
        fs::rename(root.join("src/lib.rs"), root.join("src/lib.source"))
            .map_err(|err| err.to_string())?;
        std::os::unix::fs::symlink("lib.source", root.join("src/lib.rs"))
            .map_err(|err| err.to_string())?;
    }
    assert_eq!(
        fs::read_to_string(root.join("src/lib.rs")).map_err(|err| err.to_string())?,
        shallow,
    );
    let config = crate::config::RiprConfig::default();
    // Both cold and warm producer paths must retain the captured path's debt.
    for warm in [false, true] {
        let ledger = e2e_real_ledger_at(&root, &config)?;
        let value: Value = serde_json::from_str(&ledger).map_err(|err| err.to_string())?;
        let files = &value["analysis_coverage"]["corpus"]["analyzed_production_files"];
        assert!(
            !files
                .as_array()
                .is_some_and(|files| files.contains(&json!("src/lib.rs"))),
            "{value}",
        );
        // The parent alias is unanalysed even when the same bytes really
        // seed seams at a different admitted production path.
        if parent {
            assert!(
                files
                    .as_array()
                    .is_some_and(|files| { files.contains(&json!("real/src/lib.rs")) }),
                "{value}"
            );
            assert!(
                value["records"]
                    .as_array()
                    .is_some_and(|records| { !records.is_empty() }),
                "{value}"
            );
        } else {
            assert_eq!(value["records"], json!([]), "{value}");
        }
        let gate = e2e_real_gate_from_ledger_at(&root, &ledger)?;
        let delta = crate::output::baseline_delta::build_baseline_delta_report(
            crate::output::baseline_delta::BaselineDeltaInput {
                root: root.to_string_lossy().to_string(),
                baseline_path: "baseline.json".to_string(),
                current_gate_decision_path: "gate.json".to_string(),
                baseline_json: Ok(baseline.clone()),
                current_gate_decision_json: Ok(gate.clone()),
            },
        );
        let delta: Value = serde_json::from_str(
            &crate::output::baseline_delta::render_baseline_delta_json(&delta)?,
        )
        .map_err(|err| err.to_string())?;
        let update = crate::output::baseline_update::build_baseline_update_remove_resolved(
            crate::output::baseline_update::BaselineUpdateInput {
                baseline_path: "baseline.json".to_string(),
                current_gate_decision_path: "gate.json".to_string(),
                baseline_json: baseline.clone(),
                current_gate_decision_json: gate,
                remove_resolved: true,
                migrate_legacy_identities: false,
            },
        )?;
        assert_eq!(
            delta["delta"]["resolved"], 0,
            "parent={parent}, warm={warm}: {delta}"
        );
        assert_eq!(
            delta["delta"]["stale_baseline_entry"], before as u64,
            "{delta}"
        );
        assert_eq!(
            delta["items"].as_array().map(|items| {
                items
                    .iter()
                    .filter(|item| item["evaluation"] == "not_evaluated")
                    .count()
            }),
            Some(before),
            "{delta}",
        );
        assert_eq!(
            crate::output::baseline_update::baseline_update_after_entry_count(&update),
            before,
            "an unchanged source reached by a skipped symlink must retain its real baseline debt",
        );
    }
    ignore_remove_dir_all(root);
    Ok(())
}

/// #11101: the aliased-path refusal must run on every host, including the
/// Windows evidence lane where the `#[cfg(unix)]` symlink tests cannot. Every
/// forged spelling below is refused by membership-set equality against the
/// discovered (component-normalized) membership; this test does not isolate
/// the path shape owner, which is pinned directly by
/// `rust_workspace_path_gap_refuses_aliased_spellings` in `corpus.rs`. It
/// injects aliased spellings into the membership of a real, otherwise-current
/// coverage ledger instead of creating a link.
#[test]
fn e2e_aliased_path_in_forged_membership_keeps_baseline_debt() -> Result<(), String> {
    let shallow = "pub fn early(n: i32) -> bool { n >= 10 }\n";
    let fixed = "pub fn unrelated() {}\n";
    let original_gate = e2e_gate_json(Some(&e2e_real_review_doc(shallow)?), None)?;
    let captured = crate::output::baseline::baseline_create_report_from_gate_decision_json(
        "gate.json",
        "unix_ms:1",
        &original_gate,
    )?;
    let before = crate::output::baseline::baseline_entry_count(&captured);
    assert!(
        before > 0,
        "real production pipeline must produce baseline debt"
    );
    let baseline = crate::output::baseline::render_baseline_create_json(&captured)?;

    let root = temp_dir("gate-e2e-ledger-forged-alias-11101")?;
    e2e_write_project(&root, fixed)?;
    let ledger = e2e_real_ledger_at(&root, &crate::config::RiprConfig::default())?;
    let genuine: Value = serde_json::from_str(&ledger).map_err(|err| err.to_string())?;
    // Fixture construction: a genuine membership names exactly the real file,
    // so none of the aliased spellings below is already in it.
    let members = genuine["analysis_coverage"]["corpus"]["analyzed_production_files"]
        .as_array()
        .cloned()
        .ok_or_else(|| format!("no disclosed membership: {genuine}"))?;
    assert_eq!(members, vec![json!("src/lib.rs")], "{genuine}");

    let evaluate = |ledger: &str| -> Result<(Value, Value, usize), String> {
        let gate = e2e_real_gate_from_ledger_at(&root, ledger)?;
        let gate_value: Value = serde_json::from_str(&gate).map_err(|err| err.to_string())?;
        let delta = crate::output::baseline_delta::build_baseline_delta_report(
            crate::output::baseline_delta::BaselineDeltaInput {
                root: root.to_string_lossy().to_string(),
                baseline_path: "baseline.json".to_string(),
                current_gate_decision_path: "gate.json".to_string(),
                baseline_json: Ok(baseline.clone()),
                current_gate_decision_json: Ok(gate.clone()),
            },
        );
        let delta: Value = serde_json::from_str(
            &crate::output::baseline_delta::render_baseline_delta_json(&delta)?,
        )
        .map_err(|err| err.to_string())?;
        let update = crate::output::baseline_update::build_baseline_update_remove_resolved(
            crate::output::baseline_update::BaselineUpdateInput {
                baseline_path: "baseline.json".to_string(),
                current_gate_decision_path: "gate.json".to_string(),
                baseline_json: baseline.clone(),
                current_gate_decision_json: gate,
                remove_resolved: true,
                migrate_legacy_identities: false,
            },
        )?;
        Ok((
            gate_value,
            delta,
            crate::output::baseline_update::baseline_update_after_entry_count(&update),
        ))
    };

    // Discriminating positive: the unforged ledger earns complete coverage and
    // resolves the fixed debt, so a retained debt below is attributable to the
    // injected path and not to a broken fixture.
    let (gate, delta, after) = evaluate(&ledger)?;
    assert_eq!(
        gate["analysis_scope"]["scope"], "rust_workspace_complete",
        "{gate}"
    );
    assert_eq!(delta["delta"]["resolved"], before as u64, "{delta}");
    assert_eq!(after, 0, "{delta}");

    // Negative: each aliased membership must keep the debt unresolved, whatever
    // the host's link support. Same bytes at a different path (the parent-alias
    // shape), an alias beside the real file, non-normalized spellings, and the
    // real path dropped (an empty membership, not an alias).
    let aliased: [(&str, Vec<&str>); 6] = [
        (
            "parent alias replaces the real path",
            vec!["real/src/lib.rs"],
        ),
        (
            "alias added beside the real path",
            vec!["src/lib.rs", "real/src/lib.rs"],
        ),
        ("dot-dot spelling", vec!["src/lib.rs", "src/../src/lib.rs"]),
        ("dot-slash spelling", vec!["./src/lib.rs"]),
        ("backslash spelling", vec!["src\\lib.rs"]),
        ("real path dropped", vec![]),
    ];
    for (label, files) in aliased {
        let mut forged = genuine.clone();
        forged["analysis_coverage"]["corpus"]["analyzed_production_files"] = json!(files);
        let forged = serde_json::to_string(&forged).map_err(|err| err.to_string())?;
        let (gate, delta, after) = evaluate(&forged)?;
        assert_ne!(
            gate["analysis_scope"]["scope"], "rust_workspace_complete",
            "{label}: {gate}"
        );
        assert_eq!(delta["delta"]["resolved"], 0, "{label}: {delta}");
        assert_eq!(
            delta["delta"]["stale_baseline_entry"], before as u64,
            "{label}: {delta}"
        );
        assert_eq!(
            delta["items"].as_array().map(|items| {
                items
                    .iter()
                    .filter(|item| item["evaluation"] == "not_evaluated")
                    .count()
            }),
            Some(before),
            "{label}: {delta}",
        );
        assert_eq!(after, before, "{label}: debt must be retained");
    }
    ignore_remove_dir_all(root);
    Ok(())
}

#[test]
fn gate_and_baseline_fallback_identities_normalize_paths_identically() {
    for path in [
        "src/a/B.rs",
        "src\\a\\B.rs",
        "./src/a/B.rs",
        ".\\src\\a\\B.rs",
    ] {
        let gate = fallback_identity_for(Some(path), Some(7), Some("weakly_gripped"));
        let baseline =
            crate::output::baseline::fallback_identity(Some(path), Some(7), Some("weakly_gripped"));
        assert_eq!(gate, baseline, "{path}");
        assert_eq!(gate.as_deref(), Some("src/a/B.rs:7:weakly_gripped"));
    }
    assert_eq!(
        fallback_identity_for(Some("./a.rs"), Some(1), None).as_deref(),
        Some("a.rs:1:unknown")
    );
}

// -- fail-closed producer-disclosure and status-precedence regressions --

fn guidance_only_input(
    dir: &Path,
    name: &str,
    contents: &str,
) -> Result<GateEvaluateInput, String> {
    write_temp_json(dir, name, contents)?;
    Ok(GateEvaluateInput {
        root: dir.to_path_buf(),
        repo_exposure: None,
        pr_guidance: Some(PathBuf::from(name)),
        gap_ledger: None,
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode: GateMode::Acknowledgeable,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    })
}

/// A producer that reports a healthy-looking `advisory` status but discloses a
/// `tool_error` or `timeout` warning still emitted zero comments because it
/// failed. The warning alone must fail the gate closed, not pass.
#[test]
fn given_advisory_status_with_failure_warning_when_gate_evaluated_then_config_error()
-> Result<(), String> {
    for kind in ["tool_error", "timeout"] {
        let dir = temp_dir("gate-warning-only-producer-failure")?;
        let doc = format!(
            r#"{{"schema_version":"0.1","tool":"ripr","status":"advisory","comments":[],"warnings":[{{"kind":"{kind}","message":"boom"}}]}}"#
        );
        let input = guidance_only_input(&dir, "warn.json", &doc)?;
        let report = build_gate_decision_report(&input)?;
        assert_eq!(report.status, "config_error", "{kind}: must fail closed");
        assert!(gate_decision_should_fail(&report), "{kind}: must fail");
        assert!(
            report.config_errors.iter().any(|error| {
                error.contains("warn.json")
                    && error.contains("producer warnings contain tool_error or timeout")
            }),
            "{kind}: reason must cite the warning signal, got {:?}",
            report.config_errors,
        );
        assert!(report.decisions.is_empty(), "{kind}: no fake decisions");
        ignore_remove_dir_all(dir);
    }
    Ok(())
}

/// `incomplete` and `timeout` statuses are structurally valid but disclose an
/// unfinished producer; each must fail closed and name the status.
#[test]
fn given_incomplete_or_timeout_producer_status_when_gate_evaluated_then_config_error()
-> Result<(), String> {
    for status in ["incomplete", "timeout"] {
        let dir = temp_dir("gate-incomplete-producer-status")?;
        let doc = format!(
            r#"{{"schema_version":"0.1","tool":"ripr","status":"{status}","comments":[]}}"#
        );
        let input = guidance_only_input(&dir, "status.json", &doc)?;
        let report = build_gate_decision_report(&input)?;
        assert_eq!(report.status, "config_error", "{status}: must fail closed");
        assert!(gate_decision_should_fail(&report), "{status}: must fail");
        assert!(
            report.config_errors.iter().any(|error| {
                error.contains("status.json") && error.contains(&format!("status=\"{status}\""))
            }),
            "{status}: reason must cite the status, got {:?}",
            report.config_errors,
        );
        ignore_remove_dir_all(dir);
    }
    Ok(())
}

/// A warning of an unrelated kind must not be mistaken for a producer failure:
/// the discriminating negative for the failure-warning refusal above.
#[test]
fn given_advisory_status_with_benign_warning_when_gate_evaluated_then_not_config_error()
-> Result<(), String> {
    let dir = temp_dir("gate-benign-producer-warning")?;
    let doc = r#"{"schema_version":"0.1","tool":"ripr","status":"advisory","comments":[],"warnings":[{"kind":"note","message":"fyi"}]}"#;
    let input = guidance_only_input(&dir, "benign.json", doc)?;
    let report = build_gate_decision_report(&input)?;
    assert_ne!(report.status, "config_error", "{:?}", report.config_errors);
    assert!(report.config_errors.is_empty());
    assert!(!gate_decision_should_fail(&report));
    ignore_remove_dir_all(dir);
    Ok(())
}

/// #13894: a complete outcome carrying only the `requested_scope_excluded`
/// scope note is rendered by the real review-comments renderer and fed to the
/// gate, so the typed validator (`is_advisory_disclosure`) decides it. The
/// negative control is a partial outcome with a `language_scope_unsupported`
/// limitation, which must still fail closed.
#[test]
fn given_real_review_comments_with_requested_scope_note_when_gate_evaluated_then_not_config_error()
-> Result<(), String> {
    use crate::analysis_outcome::{
        AnalysisIdentity, AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcome,
        AnalysisOutcomeCounts, AnalysisOutcomeKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    let outcome = |kind: AnalysisOutcomeKind, limitation: AnalysisLimitationKind| {
        AnalysisOutcome::new(
            kind,
            AnalysisIdentity::default(),
            AnalysisOutcomeCounts {
                changed_file_count: 2,
                changed_line_count: 2,
                candidate_line_count: 1,
                probe_count: 1,
                finding_count: 0,
            },
            vec![
                AnalysisLimitation::new(
                    limitation,
                    AnalysisStage::DiffLoad,
                    AnalysisRecovery::new(AnalysisRecoveryKind::Retry, "rerun with a wider scope")?,
                )
                .with_affected_items(1)?
                .with_detail("1 changed file(s) were outside the requested scope: src/gen/a.rs")?,
            ],
        )
    };
    let dir = temp_dir("gate-requested-scope-note")?;

    let scoped = outcome(
        AnalysisOutcomeKind::CompleteNoFindings,
        AnalysisLimitationKind::RequestedScopeExcluded,
    )?;
    let doc = e2e_review_comments_doc_with_outcome(&["src/a.rs"], 0, Some(&scoped), |_| {})?;
    let value: Value = serde_json::from_str(&doc).map_err(|err| err.to_string())?;
    assert_eq!(
        value["analysis_outcome"]["outcome"]["limitations"][0]["kind"], "requested_scope_excluded",
        "the real renderer must carry the note: {doc}"
    );
    assert_eq!(value["analysis_outcome"]["analysis_complete"], true);
    let input = guidance_only_input(&dir, "scoped.json", &doc)?;
    let report = build_gate_decision_report(&input)?;
    assert_ne!(report.status, "config_error", "{:?}", report.config_errors);
    assert!(
        report.config_errors.is_empty(),
        "{:?}",
        report.config_errors
    );
    assert!(!gate_decision_should_fail(&report));

    let incomplete = outcome(
        AnalysisOutcomeKind::PartialWithLimitations,
        AnalysisLimitationKind::LanguageScopeUnsupported,
    )?;
    let doc = e2e_review_comments_doc_with_outcome(&["src/a.rs"], 0, Some(&incomplete), |_| {})?;
    let input = guidance_only_input(&dir, "incomplete.json", &doc)?;
    let report = build_gate_decision_report(&input)?;
    assert_eq!(
        report.status, "config_error",
        "negative control must fail closed"
    );
    assert!(gate_decision_should_fail(&report));
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn pr_guidance_document_defect_names_every_missing_or_malformed_field() {
    let defect = |value: Value| pr_guidance_document_defect(&value);

    // Both required fields absent: plural noun, both named.
    let both = defect(json!({"tool": "ripr", "status": "advisory"}));
    assert!(
        both.as_deref().is_some_and(|text| {
            text.starts_with("missing required fields")
                && text.contains("`schema_version`")
                && text.contains("`comments`")
        }),
        "{both:?}"
    );
    // Exactly one absent: singular noun.
    let one = defect(json!({"schema_version": "0.1", "tool": "ripr", "status": "advisory"}));
    assert!(
        one.as_deref()
            .is_some_and(|text| text.starts_with("missing required field `comments`")),
        "{one:?}"
    );
    // An empty schema marker and a non-array `comments` are both unusable.
    assert!(
        defect(json!({"schema_version": "", "comments": [], "tool": "ripr", "status": "advisory"}))
            .is_some_and(|text| text.contains("`schema_version`"))
    );
    assert!(
        defect(
            json!({"schema_version": "0.1", "comments": {}, "tool": "ripr", "status": "advisory"})
        )
        .is_some_and(|text| text.contains("expected a JSON array"))
    );
    // A non-string producer marker is rejected, not coerced.
    assert!(
        defect(json!({"schema_version": "0.1", "comments": [], "tool": 7, "status": "advisory"}))
            .is_some_and(|text| text.contains("field `tool` is 7"))
    );
    // A null status is rejected.
    assert!(
        defect(json!({"schema_version": "0.1", "comments": [], "tool": "ripr", "status": null}))
            .is_some_and(|text| text.contains("field `status` is null"))
    );
    // Every known status with a complete document is accepted.
    for status in PR_GUIDANCE_KNOWN_STATUSES {
        assert_eq!(
            defect(
                json!({"schema_version": "0.1", "comments": [], "tool": "ripr", "status": status})
            ),
            None,
            "{status}"
        );
    }
}

/// A blocked ledger discloses a failed producer only when it carries warnings;
/// a genuinely empty zero-gap ledger is `blocked` with no warnings and stays a
/// complete zero denominator.
#[test]
fn blocked_producer_outcome_requires_status_blocked_and_nonempty_warnings() {
    assert!(discloses_blocked_producer_outcome(&json!({
        "status": "blocked", "warnings": ["no records"]
    })));
    assert!(!discloses_blocked_producer_outcome(&json!({
        "status": "blocked", "warnings": []
    })));
    assert!(!discloses_blocked_producer_outcome(
        &json!({"status": "blocked"})
    ));
    assert!(!discloses_blocked_producer_outcome(&json!({
        "status": "complete", "warnings": ["x"]
    })));
    assert!(!discloses_blocked_producer_outcome(&json!({
        "status": 1, "warnings": ["x"]
    })));
}

#[test]
fn blocked_producer_warnings_keeps_only_string_entries_and_defaults_empty() {
    assert_eq!(
        blocked_producer_warnings(&json!({"warnings": ["a", 3, null, "b", {"k": "v"}]})),
        ["a", "b"]
    );
    assert!(blocked_producer_warnings(&json!({})).is_empty());
    assert!(blocked_producer_warnings(&json!({"warnings": "not-an-array"})).is_empty());
}

#[test]
fn incomplete_analysis_outcome_kind_prefers_typed_kind_and_defaults_to_incomplete() {
    assert_eq!(
        incomplete_analysis_outcome_kind(&json!({
            "analysis_outcome": {"analysis_complete": false, "outcome": {"kind": "unsupported_input"}}
        })),
        "unsupported_input"
    );
    assert_eq!(
        incomplete_analysis_outcome_kind(&json!({
            "analysis_outcome": {"analysis_complete": false}
        })),
        "incomplete"
    );
    // When the analysis itself is incomplete AND the document is bounded, the
    // analysis verdict wins over the bounded-document kind.
    assert_eq!(
        incomplete_analysis_outcome_kind(&json!({
            "analysis_outcome": {
                "analysis_complete": false,
                "document_complete": false,
                "outcome": {"kind": "timeout"}
            }
        })),
        "timeout"
    );
}

/// Exit-code precedence: a config error outranks a block, a block outranks
/// acknowledgement, and only a fully clean evaluation reads `pass`.
#[test]
fn top_level_status_precedence_orders_config_error_blocked_acknowledged_advisory_pass() {
    let blocking = GateSummary {
        blocking: 1,
        acknowledged: 1,
        advisory: 1,
        ..GateSummary::default()
    };
    let errors = vec!["bad input".to_string()];
    let warnings = vec!["w".to_string()];
    let clean = GateSummary::default();
    assert_eq!(
        top_level_status(&blocking, &warnings, &errors, GateMode::Acknowledgeable, 1),
        GATE_STATUS_CONFIG_ERROR
    );
    assert_eq!(
        top_level_status(&blocking, &[], &[], GateMode::Acknowledgeable, 0),
        GATE_STATUS_BLOCKED
    );
    // An exception-policy block alone also blocks, even in visible-only mode.
    assert_eq!(
        top_level_status(&clean, &[], &[], GateMode::VisibleOnly, 1),
        GATE_STATUS_BLOCKED
    );
    let acked = GateSummary {
        acknowledged: 1,
        advisory: 1,
        ..GateSummary::default()
    };
    assert_eq!(
        top_level_status(&acked, &warnings, &[], GateMode::Acknowledgeable, 0),
        "acknowledged"
    );
    let suppressed = GateSummary {
        suppressed: 1,
        ..GateSummary::default()
    };
    let unknown = GateSummary {
        unknown_confidence: 1,
        ..GateSummary::default()
    };
    for summary in [&suppressed, &unknown] {
        assert_eq!(
            top_level_status(summary, &[], &[], GateMode::Acknowledgeable, 0),
            "advisory"
        );
    }
    assert_eq!(
        top_level_status(&clean, &warnings, &[], GateMode::Acknowledgeable, 0),
        "advisory"
    );
    assert_eq!(
        top_level_status(&clean, &[], &[], GateMode::VisibleOnly, 0),
        "advisory"
    );
    assert_eq!(
        top_level_status(&clean, &[], &[], GateMode::Acknowledgeable, 0),
        "pass"
    );
}

/// #7445: `advisory_from_visible_only_posture_alone` is true only for a
/// visible-only `advisory` report that recorded nothing. Any advisory
/// evidence, a non-blocking exception-policy violation, an enforcing mode, or
/// another status withholds the Markdown posture note.
#[test]
fn visible_only_posture_note_requires_an_evidence_free_advisory_report() -> Result<(), String> {
    let note = presentation::VISIBLE_ONLY_POSTURE_NOTE;
    let dir = temp_dir("gate-posture-note")?;
    let guidance = write_temp_json(
        &dir,
        "clean-comments.json",
        r#"{"schema_version":"0.1","tool":"ripr","status":"advisory","comments":[]}"#,
    )?;
    let (_fixture, mut input) = fixture_input(GateMode::VisibleOnly)?;
    input.pr_guidance = Some(guidance);

    let clean = build_gate_decision_report(&input)?;
    assert_eq!(clean.summary, GateSummary::default());
    assert!(clean.warnings.is_empty(), "{:?}", clean.warnings);
    assert_eq!(clean.status, "advisory");
    assert!(advisory_from_visible_only_posture_alone(&clean));
    let markdown = render_gate_decision_markdown(&clean);
    assert_eq!(markdown.matches(note).count(), 1, "{markdown}");
    assert!(!render_gate_decision_json(&clean)?.contains(note));

    let mut warned = build_gate_decision_report(&input)?;
    warned.warnings.push("optional input missing".to_string());
    assert!(!advisory_from_visible_only_posture_alone(&warned));
    assert!(!render_gate_decision_markdown(&warned).contains(note));

    let mut suppressed = build_gate_decision_report(&input)?;
    suppressed.summary.suppressed = 1;
    assert!(!advisory_from_visible_only_posture_alone(&suppressed));
    let mut unknown = build_gate_decision_report(&input)?;
    unknown.summary.unknown_confidence = 1;
    assert!(!advisory_from_visible_only_posture_alone(&unknown));
    let mut advisory = build_gate_decision_report(&input)?;
    advisory.summary.advisory = 1;
    assert!(!advisory_from_visible_only_posture_alone(&advisory));

    // A non-blocking exception-policy violation is something to read.
    let mut reviewed = build_gate_decision_report(&input)?;
    reviewed.exception_policy = Some(exception_policy::ExceptionPolicyReport {
        path: "policy/quality-gate-exceptions.toml".to_string(),
        ledger_status: "active".to_string(),
        ledger_owner: None,
        due_review: exception_policy::DueReview::Warn,
        active: Vec::new(),
        violations: Vec::new(),
    });
    assert!(advisory_from_visible_only_posture_alone(&reviewed));
    if let Some(policy) = reviewed.exception_policy.as_mut() {
        policy
            .violations
            .push(exception_policy::ExceptionViolation {
                kind: "review_due".to_string(),
                exception_id: "EX-1".to_string(),
                detail: "review_after has passed".to_string(),
                blocking: false,
            });
    }
    assert!(!advisory_from_visible_only_posture_alone(&reviewed));
    assert!(!render_gate_decision_markdown(&reviewed).contains(note));

    // Another status, or an enforcing mode, never gets the note.
    let mut blocked = build_gate_decision_report(&input)?;
    blocked.status = GATE_STATUS_BLOCKED.to_string();
    assert!(!advisory_from_visible_only_posture_alone(&blocked));
    input.mode = GateMode::Acknowledgeable;
    let enforcing = build_gate_decision_report(&input)?;
    assert_eq!(enforcing.status, "pass");
    assert!(!advisory_from_visible_only_posture_alone(&enforcing));
    assert!(!render_gate_decision_markdown(&enforcing).contains(note));
    ignore_remove_dir_all(dir);
    Ok(())
}

#[test]
fn unavailable_package_remains_suppressed_with_its_source_gap_id() {
    let item = serde_json::json!({"reason":"unavailable_typescript_package_root","gap_id":"gap:pr:ts","canonical_gap_id":"gap:ts","file":"web/src/a.ts","line":3});
    let candidate = candidate_from_guidance_item("suppressed", &item, true);
    assert_eq!(candidate.source_id, "gap:pr:ts");
    assert_eq!(candidate.gap_id.as_deref(), Some("gap:pr:ts"));
    assert_eq!(candidate.canonical_gap_id.as_deref(), Some("gap:ts"));
    assert!(candidate.suppressed);
    assert!(candidate.route_facts.verify_command.is_none());
    assert!(!candidate.gap_ledger_gate_candidate);
}

/// #10166 review: a root nested under a parent workspace reads the parent's
/// manifest and lockfile, which the portable identity cannot describe, so the
/// ledger carries no portable identity and another path stays refused. The same
/// tree declaring its own `[workspace]` (and carrying its own lockfile) is
/// self-contained and crosses paths.
#[test]
fn e2e_ledger_coverage_of_a_root_nested_in_a_parent_workspace_stays_path_bound()
-> Result<(), String> {
    let parent_a = temp_dir("gate-portable-nested-a-10166")?;
    let parent_b = temp_dir("gate-portable-nested-b-10166")?;
    for parent in [&parent_a, &parent_b] {
        fs::write(
            parent.join("Cargo.toml"),
            "[workspace]\nmembers = [\"inner\"]\n",
        )
        .map_err(|err| err.to_string())?;
    }
    let (a, b) = (parent_a.join("inner"), parent_b.join("inner"));
    portable_write_tree(&a)?;
    // A member of the parent workspace: no `[workspace]` table of its own.
    fs::write(a.join("Cargo.toml"), PORTABLE_PACKAGE).map_err(|err| err.to_string())?;
    portable_copy_tree(&a, &b)?;
    let config = crate::config::load_for_root(&a).map_err(|err| err.to_string())?;
    let ledger = e2e_real_ledger_at(&a, &config)?;
    let captured: Value = serde_json::from_str(&ledger).map_err(|err| err.to_string())?;
    assert!(
        captured["analysis_coverage"]["corpus"]
            .get("portable_workspace_identity")
            .is_none(),
        "{captured}"
    );
    let (same, _) = portable_gate_at(&a, &ledger)?;
    assert_eq!(same["analysis_scope"]["scope"], "rust_workspace_complete");
    let (other, _) = portable_gate_at(&b, &ledger)?;
    assert_eq!(
        other["analysis_scope"]["scope"], "gap_ledger_artifact",
        "{other}"
    );
    ignore_remove_dir_all(parent_a);
    ignore_remove_dir_all(parent_b);
    Ok(())
}

/// #10166 review: the writer emits the portable identity the analysis captured
/// beside the corpus key; a lockfile or in-root Cargo configuration edit
/// between analysis and write does not make the artifact describe the newer
/// tree.
#[test]
fn e2e_repo_exposure_writes_the_portable_identity_captured_with_the_corpus_key()
-> Result<(), String> {
    let root = temp_dir("gate-portable-captured-10166")?;
    portable_write_tree(&root)?;
    let config = crate::config::load_for_root(&root).map_err(|err| err.to_string())?;
    let report = crate::analysis::inventory_classified_seams_report_at_with_config(&root, &config)?;
    let captured = report
        .portable_workspace_identity
        .clone()
        .ok_or("a self-contained tree captures an identity")?;
    // The tree moves after the analysis, before the artifact is written.
    fs::write(root.join("Cargo.lock"), "# moved after the analysis\n")
        .map_err(|err| err.to_string())?;
    // An in-root Cargo configuration edit is not re-read by the writer either.
    fs::create_dir_all(root.join(".cargo")).map_err(|err| err.to_string())?;
    fs::write(
        root.join(".cargo").join("config.toml"),
        "[env]\nMOVED_AFTER_ANALYSIS = \"1\"\n",
    )
    .map_err(|err| err.to_string())?;
    let moved =
        crate::analysis::seam_cache::portable_workspace_identity(&root, &config.languages().rust)
            .ok_or("the moved tree still has an identity")?;
    assert_ne!(captured, moved);
    let context = crate::agent::artifact::RepoExposureArtifactContext::for_repo_exposure(
        root.clone(),
        "draft".to_string(),
        None,
        &config,
    )?
    .with_rust_inventory(
        report.corpus_key.as_ref(),
        report.portable_workspace_identity.as_deref(),
        &report.analyzed_production_files,
    );
    let mut bytes = Vec::new();
    crate::output::repo_exposure::write_repo_exposure_json_with_context(
        &report.classified,
        report.limit_info.as_ref(),
        None,
        None,
        None,
        &report.evidence_limitations,
        crate::analysis::owner_opt_out::RepoOwnerOptOuts::default(),
        &context,
        &mut bytes,
    )?;
    let written: Value = serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
    assert_eq!(written["portable_workspace_identity"], json!(captured));
    ignore_remove_dir_all(root);
    Ok(())
}

#[path = "producer_build_identity_tests.rs"]
mod producer_build_identity_tests;
