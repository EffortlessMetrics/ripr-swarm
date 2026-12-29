#[cfg(unix)]
use super::measure::linked_target;
use super::measure::{
    CHECK_SCHEMA_VERSION, CheckAdmission, CheckSubject, DECLARED_PARTIAL_WARM_JSON,
    OUTCOME_CLAIM_BOUNDARY, PRODUCER_TOOL, PasteVerdict, Probe, WARM_CHECK_MODE,
    admit_check_document, builds_ripr_from_source, check_args_without_explicit_mode,
    check_contradictions, classify_replay, contradiction_outcome, extract_commands, git_path_text,
    hostile_outcome, parse_test_result, permissive_json_exit_zero, probe_result, record_warm_check,
    repo_exposure_contradictions, rss_sample, scan_check_contradictions, warm_check_args,
    warm_check_envs, warm_check_subject,
};
use super::*;
use crate::run::{MeasuredOutput, TimedOutput, capture_output_measured};

#[path = "compiler_tests.rs"]
mod compiler_tests;
mod consumer_checkout;
mod partial;
mod prepared_product;
#[path = "workload_tests.rs"]
mod workload_tests;

#[test]
fn scoreboard_json_compacts_only_dimensioned_case_contributions() -> Result<(), String> {
    let legacy = json!({"cases": [{
        "case_id": "case-1",
        "definition_sha256": "a".repeat(64),
        "denominator": 1,
        "numerator": 1,
    }]});
    assert_eq!(
        scoreboard_json_text(&legacy)?,
        serde_json::to_string_pretty(&legacy).map_err(|err| err.to_string())?,
        "legacy undimensioned evidence keeps the established layout"
    );

    let dimensioned = json!({"cases": [{
        "abstention_expected": false,
        "case_id": "case-1",
        "classification_cluster": [],
        "definition_sha256": "a".repeat(64),
        "denominator": 1,
        "numerator": 1,
        "origin": "upstream",
        "outcome": "abstained",
        "stop_reasons": ["static_probe_unknown"],
        "truth": "discriminated",
    }]});
    let rendered = scoreboard_json_text(&dimensioned)?;
    let case_line = rendered
        .lines()
        .find(|line| line.contains("\"case_id\":\"case-1\""))
        .ok_or("missing compact case line")?;
    assert!(case_line.contains("\"stop_reasons\":[\"static_probe_unknown\"]"));
    assert_eq!(
        rendered
            .lines()
            .filter(|line| line.contains("\"definition_sha256\""))
            .count(),
        1,
        "the dimensioned case is one line"
    );
    let reparsed: Value = serde_json::from_str(&rendered).map_err(|err| err.to_string())?;
    assert_eq!(reparsed, dimensioned);
    Ok(())
}

/// The committed config, resolved from the crate root so a test that moves
/// the working directory cannot break the lookup.
fn committed_config() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(DEFAULT_CONFIG)
}

const MINIMAL: &str = r#"
schema_version = "ripr-dx-scoreboards-v1"

[[corpus]]
id = "serde"
url = "https://github.com/serde-rs/serde"
sha = "dd18663450ec3ee38e35e3a4ee141932614e662c"

[[metric]]
id = "speed.warm_check_ms"
board = "speed"
title = "Warm check"
unit = "ms"
direction = "lower_is_better"
target = 2000
regression_pct = 25
regression_floor = 500
runner_dependent = true
source = "measured"
per_repo = true

[[metric]]
id = "ci.workflow_lines"
board = "ci"
title = "Workflow lines"
unit = "lines"
direction = "lower_is_better"
target = 150
regression_pct = 10
regression_floor = 20
runner_dependent = false
source = "measured"

[[metric]]
id = "first_run.friction_events"
board = "first_run"
title = "Friction"
unit = "events"
direction = "lower_is_better"
target = 0
regression_pct = 0
regression_floor = 0
runner_dependent = false
source = "ingest:first-run"
"#;

fn sample(metric: &str, repo: Option<&str>, outcome: SampleOutcome) -> Sample {
    Sample {
        metric: metric.to_string(),
        repo: repo.map(SampleRepo::named),
        outcome,
        detail: String::new(),
    }
}

fn all_boards() -> Vec<String> {
    BOARDS.iter().map(|board| (*board).to_string()).collect()
}

fn context(runner: &str) -> RunContext {
    RunContext {
        revision: "abc".to_string(),
        runner_class: runner.to_string(),
        rustc: Some("rustc-v1|1.95.0|59807616e1fa2540724bfbac14d7976d7e4a3860|x86_64-unknown-linux-gnu|22.1.2".to_string()),
        ..RunContext::default()
    }
}

/// Explicit retained workload metadata for numeric comparison controls. Tests
/// of missing evidence continue to use `context`, whose corpus is empty.
fn pinned_context(runner: &str, repos: &[&str]) -> RunContext {
    let mut context = context(runner);
    context.corpus = repos
        .iter()
        .map(|repo| {
            json!({
                "id": repo,
                "url": format!("https://example.invalid/{repo}"),
                "sha": "dd18663450ec3ee38e35e3a4ee141932614e662c",
                "base": "HEAD~1",
                "language": "rust",
                "expected_partial": null,
                "status": "measured",
            })
        })
        .collect();
    context
}

fn metric<'a>(report: &'a Value, id: &str) -> Result<&'a Value, String> {
    report["metrics"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["id"].as_str() == Some(id)))
        .ok_or_else(|| format!("metric {id} missing from report"))
}

#[test]
fn committed_scoreboards_config_parses_and_pins_full_shas() -> Result<(), String> {
    let config = load_config(&committed_config())?;
    assert!(
        config.corpus.len() >= 3,
        "corpus should name real repositories"
    );
    for board in BOARDS {
        assert!(
            config.metric.iter().any(|metric| metric.board == board),
            "board {board} has no metric"
        );
    }
    Ok(())
}

#[test]
fn config_rejects_short_sha_unknown_source_and_misprefixed_ids() {
    let short = MINIMAL.replace("dd18663450ec3ee38e35e3a4ee141932614e662c", "dd18663");
    assert!(parse_config(&short).is_err_and(|err| err.contains("40-character")));
    let source = MINIMAL.replace("source = \"ingest:first-run\"", "source = \"guess\"");
    assert!(parse_config(&source).is_err_and(|err| err.contains("unknown source")));
    let prefix = MINIMAL.replace("id = \"ci.workflow_lines\"", "id = \"workflow_lines\"");
    assert!(parse_config(&prefix).is_err_and(|err| err.contains("prefixed")));
    let duplicate = format!(
        "{MINIMAL}\n[[corpus]]\nid = \"serde\"\nurl = \"u\"\nsha = \"dd18663450ec3ee38e35e3a4ee141932614e662c\"\n"
    );
    assert!(parse_config(&duplicate).is_err_and(|err| err.contains("duplicate corpus")));
}

#[test]
fn ingest_accepts_its_own_source_and_refuses_measured_metrics() -> Result<(), String> {
    let config = parse_config(MINIMAL)?;
    let good = json!({
        "schema_version": INPUT_SCHEMA_VERSION,
        "source": "first-run",
        "metrics": [{"id": "first_run.friction_events", "value": 3, "evidence": "log.md"}],
    });
    let samples = parse_ingest(&good, &config)?;
    assert_eq!(samples.len(), 1);
    assert_eq!(
        samples.first().map(|s| s.outcome.clone()),
        Some(SampleOutcome::Value(3.0))
    );

    for id in ["ci.workflow_lines", "speed.warm_check_ms"] {
        let overwrite = json!({
            "schema_version": INPUT_SCHEMA_VERSION,
            "source": "first-run",
            "metrics": [{"id": id, "value": 1}],
        });
        assert!(parse_ingest(&overwrite, &config).is_err_and(|err| err.contains("sourced from")));
    }

    let wrong_schema = json!({"schema_version": "v0", "source": "first-run", "metrics": []});
    assert!(
        parse_ingest(&wrong_schema, &config).is_err_and(|err| err.contains(INPUT_SCHEMA_VERSION))
    );
    Ok(())
}

#[test]
fn zero_denominator_is_not_measured_not_a_perfect_rate() {
    let json = json!({"candidates": {"false_actionable": {"numerator": 0, "denominator": 0}}});
    let empty = ratio_sample("trust.x", "f.json", "candidates.false_actionable", &json);
    assert_eq!(empty.outcome, SampleOutcome::NotMeasured);

    let json = json!({"candidates": {"false_actionable": {"numerator": 1, "denominator": 4}}});
    let rate = ratio_sample("trust.x", "f.json", "candidates.false_actionable", &json);
    assert_eq!(rate.outcome, SampleOutcome::Value(0.25));
}

#[test]
fn metric_value_is_the_worst_repo_and_incomplete_never_meets_target() -> Result<(), String> {
    let config = parse_config(MINIMAL)?;
    let samples = vec![
        sample(
            "speed.warm_check_ms",
            Some("a"),
            SampleOutcome::Value(900.0),
        ),
        sample(
            "speed.warm_check_ms",
            Some("b"),
            SampleOutcome::Value(2600.0),
        ),
    ];
    let report = build_report(&config, &all_boards(), &samples, &context("r"), None, false);
    let row = metric(&report, "speed.warm_check_ms")?;
    assert_eq!(row["value"].as_f64(), Some(2600.0));
    assert_eq!(row["status"].as_str(), Some("below_target"));

    let fast_but_incomplete = vec![sample(
        "speed.warm_check_ms",
        Some("a"),
        SampleOutcome::Incomplete(10.0),
    )];
    let report = build_report(
        &config,
        &all_boards(),
        &fast_but_incomplete,
        &context("r"),
        None,
        false,
    );
    assert_eq!(
        metric(&report, "speed.warm_check_ms")?["status"].as_str(),
        Some("below_target")
    );
    Ok(())
}

#[test]
fn missing_ingest_is_not_measured_and_counted_in_rollup() -> Result<(), String> {
    let config = parse_config(MINIMAL)?;
    let samples = vec![sample(
        "ci.workflow_lines",
        None,
        SampleOutcome::Value(120.0),
    )];
    let report = build_report(&config, &all_boards(), &samples, &context("r"), None, false);
    let friction = metric(&report, "first_run.friction_events")?;
    assert_eq!(friction["status"].as_str(), Some("not_measured"));
    assert!(
        friction["reason"]
            .as_str()
            .is_some_and(|r| r.contains("--ingest"))
    );
    assert_eq!(report["rollup"]["meets_target"].as_u64(), Some(1));
    assert_eq!(report["rollup"]["not_measured"].as_u64(), Some(2));
    Ok(())
}

#[test]
fn gate_uses_the_larger_margin_and_skips_other_runner_classes() -> Result<(), String> {
    let config = parse_config(MINIMAL)?;
    let baseline_samples = vec![
        sample(
            "speed.warm_check_ms",
            Some("a"),
            SampleOutcome::Value(4000.0),
        ),
        sample("ci.workflow_lines", None, SampleOutcome::Value(100.0)),
    ];
    let baseline = build_report(
        &config,
        &all_boards(),
        &baseline_samples,
        &pinned_context("runner-a", &["a"]),
        None,
        false,
    );

    // 4000 -> 4900 is within 25% (1000); 100 -> 119 is within the 20-line floor.
    let within = vec![
        sample(
            "speed.warm_check_ms",
            Some("a"),
            SampleOutcome::Value(4900.0),
        ),
        sample("ci.workflow_lines", None, SampleOutcome::Value(119.0)),
    ];
    let report = build_report(
        &config,
        &all_boards(),
        &within,
        &pinned_context("runner-a", &["a"]),
        Some(&baseline),
        true,
    );
    assert_eq!(report["gate"]["status"].as_str(), Some("pass"));

    // 4000 -> 5100 exceeds 25%; 100 -> 121 exceeds the floor.
    let worse = vec![
        sample(
            "speed.warm_check_ms",
            Some("a"),
            SampleOutcome::Value(5100.0),
        ),
        sample("ci.workflow_lines", None, SampleOutcome::Value(121.0)),
    ];
    let report = build_report(
        &config,
        &all_boards(),
        &worse,
        &pinned_context("runner-a", &["a"]),
        Some(&baseline),
        true,
    );
    assert_eq!(report["gate"]["status"].as_str(), Some("fail"));
    assert_eq!(
        report["gate"]["regressions"].as_array().map(Vec::len),
        Some(2)
    );

    // On another runner class only the runner-independent metric is compared.
    let report = build_report(
        &config,
        &all_boards(),
        &worse,
        &pinned_context("runner-b", &["a"]),
        Some(&baseline),
        true,
    );
    assert_eq!(
        report["gate"]["regressions"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(
        metric(&report, "speed.warm_check_ms")?["baseline"]["comparable"].as_bool(),
        Some(false)
    );
    Ok(())
}

/// `MINIMAL` with ceilings on the `serde` row (#10914).
fn ceilinged_config(ceilings: &str) -> Result<Config, String> {
    parse_config(&MINIMAL.replacen(
        "sha = \"dd18663450ec3ee38e35e3a4ee141932614e662c\"\n",
        &format!(
            "sha = \"dd18663450ec3ee38e35e3a4ee141932614e662c\"\nceilings = {{ {ceilings} }}\n"
        ),
        1,
    ))
}

#[test]
fn a_ceilinged_row_fails_the_gate_above_its_ceiling_whatever_the_baseline() -> Result<(), String> {
    // #10914: a row cut under a bar stays guarded even when the baseline
    // cannot compare it (another runner class) or holds no baseline at all.
    let config = ceilinged_config("\"speed.warm_check_ms\" = 2000")?;
    let warm = |repo: &str, outcome| vec![sample("speed.warm_check_ms", Some(repo), outcome)];
    let baseline = build_report(
        &config,
        &all_boards(),
        &warm("serde", SampleOutcome::Value(1500.0)),
        &context("runner-a"),
        None,
        false,
    );
    let gate = |samples: &[Sample], runner: &str, baseline: Option<&Value>| {
        build_report(
            &config,
            &all_boards(),
            samples,
            &context(runner),
            baseline,
            true,
        )
    };

    let under = gate(
        &warm("serde", SampleOutcome::Value(1999.0)),
        "runner-a",
        Some(&baseline),
    );
    assert_eq!(
        under["gate"]["status"].as_str(),
        Some("pass_with_gaps"),
        "{}",
        under["gate"]
    );
    // 1500 -> 2100 is inside the 500 ms regression floor, but over the ceiling.
    for (runner, base) in [
        ("runner-a", Some(&baseline)),
        ("runner-b", Some(&baseline)),
        ("runner-a", None),
    ] {
        let over = gate(&warm("serde", SampleOutcome::Value(2100.0)), runner, base);
        assert_eq!(
            over["gate"]["status"].as_str(),
            Some("fail"),
            "{runner}: {}",
            over["gate"]
        );
        let breaches = over["gate"]["ceiling_breaches"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert_eq!(breaches.len(), 1, "{breaches:?}");
        assert_eq!(breaches[0]["repo"], "serde");
        assert_eq!(breaches[0]["value"], 2100.0);
        assert!(
            gate_failure_message(&over).contains("ceiling breached speed.warm_check_ms on serde")
        );
        assert!(
            render_markdown(&over)
                .contains("**Ceiling breached** `speed.warm_check_ms` on `serde`")
        );
    }
    // A ceilinged row that ran but produced no value is not under its ceiling.
    let incomplete = gate(
        &warm("serde", SampleOutcome::Incomplete(900.0)),
        "runner-a",
        Some(&baseline),
    );
    assert_eq!(incomplete["gate"]["status"].as_str(), Some("fail"));
    let unmeasured = gate(
        &warm("serde", SampleOutcome::NotMeasured),
        "runner-a",
        Some(&baseline),
    );
    assert_eq!(unmeasured["gate"]["status"].as_str(), Some("fail"));
    // Another row's value, or no sample of the row (a heavy row left out of
    // the run), is not this row's breach.
    let other = gate(
        &warm("tokio", SampleOutcome::Value(9000.0)),
        "runner-b",
        Some(&baseline),
    );
    assert_eq!(
        other["gate"]["ceiling_breaches"].as_array().map(Vec::len),
        Some(0)
    );
    // A row the run selected (another of its metrics has a sample) whose
    // ceilinged metric has no sample at all is a missing measurement.
    let missing = gate(
        &[sample(
            "first_run.friction_events",
            Some("serde"),
            SampleOutcome::Value(1.0),
        )],
        "runner-a",
        Some(&baseline),
    );
    assert_eq!(
        missing["gate"]["status"].as_str(),
        Some("fail"),
        "{}",
        missing["gate"]
    );
    let breaches = missing["gate"]["ceiling_breaches"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert_eq!(breaches.len(), 1, "{breaches:?}");
    assert_eq!(breaches[0]["repo"], "serde");
    assert!(breaches[0]["value"].is_null());
    // A row the run selected (recorded in its corpus) with no samples at all
    // differs from a row the run left out, which has neither.
    let mut selected = context("runner-a");
    selected
        .corpus
        .push(json!({"id": "serde", "status": "complete"}));
    let silent = build_report(&config, &all_boards(), &[], &selected, None, true);
    assert_eq!(
        silent["gate"]["status"].as_str(),
        Some("fail"),
        "{}",
        silent["gate"]
    );
    assert_eq!(
        silent["gate"]["ceiling_breaches"].as_array().map(Vec::len),
        Some(1)
    );
    let left_out = build_report(
        &config,
        &all_boards(),
        &[],
        &context("runner-a"),
        None,
        true,
    );
    assert_eq!(
        left_out["gate"]["ceiling_breaches"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );
    // Without --gate a breach is reported but nothing fails.
    let ungated = build_report(
        &config,
        &all_boards(),
        &warm("serde", SampleOutcome::Value(2100.0)),
        &context("runner-a"),
        None,
        false,
    );
    assert_eq!(ungated["gate"]["status"].as_str(), Some("not_run"));
    Ok(())
}

#[test]
fn a_ceiling_must_name_a_measured_per_repo_lower_is_better_metric() -> Result<(), String> {
    for (ceilings, message) in [
        (
            "\"speed.warm_check_mss\" = 2000",
            "unknown metric `speed.warm_check_mss`",
        ),
        (
            "\"ci.workflow_lines\" = 150",
            "needs a measured per-repo lower_is_better metric",
        ),
        (
            "\"first_run.friction_events\" = 1",
            "needs a measured per-repo lower_is_better metric",
        ),
        ("\"speed.warm_check_ms\" = 0", "must be a positive number"),
    ] {
        match ceilinged_config(ceilings) {
            Err(error) if error.contains(message) => {}
            other => return Err(format!("{ceilings}: expected `{message}`, got {other:?}")),
        }
    }
    Ok(())
}

#[test]
fn gate_fails_on_a_broken_instrument_even_without_baseline() -> Result<(), String> {
    let config = parse_config(MINIMAL)?;
    let samples = vec![sample("ci.workflow_lines", None, SampleOutcome::Failed)];
    let report = build_report(&config, &all_boards(), &samples, &context("r"), None, true);
    assert_eq!(report["gate"]["status"].as_str(), Some("fail"));
    let clean = vec![sample(
        "ci.workflow_lines",
        None,
        SampleOutcome::Value(10.0),
    )];
    let report = build_report(&config, &all_boards(), &clean, &context("r"), None, true);
    assert_eq!(report["gate"]["status"].as_str(), Some("no_baseline"));
    Ok(())
}

#[test]
fn gate_fails_when_no_selected_metric_is_comparable() -> Result<(), String> {
    let config = parse_config(MINIMAL)?;
    let boards = vec!["first_run".to_string()];
    let baseline = build_report(
        &config,
        &boards,
        &[sample(
            "first_run.friction_events",
            None,
            SampleOutcome::Value(0.0),
        )],
        &context("r"),
        None,
        false,
    );
    // No ingest receipt this run: the only selected metric is not measured,
    // so the gate has zero comparable evidence and must not pass.
    let report = build_report(&config, &boards, &[], &context("r"), Some(&baseline), true);
    assert_eq!(report["gate"]["status"].as_str(), Some("fail"));
    assert_eq!(report["gate"]["zero_evidence_boards"], json!(["first_run"]));
    assert!(gate_failure_message(&report).contains("first_run"));
    // A comparable selected metric keeps the gate passing as before.
    let measured = build_report(
        &config,
        &boards,
        &[sample(
            "first_run.friction_events",
            None,
            SampleOutcome::Value(0.0),
        )],
        &context("r"),
        Some(&baseline),
        true,
    );
    assert_eq!(measured["gate"]["status"].as_str(), Some("pass"));
    // A mixed run passes when another selected board was measured, and the
    // zero-evidence field stays empty: it names only boards the gate
    // failed for, never a board beside a passing gate.
    let mixed_boards = vec!["first_run".to_string(), "ci".to_string()];
    let mixed_baseline = build_report(
        &config,
        &mixed_boards,
        &[sample(
            "ci.workflow_lines",
            None,
            SampleOutcome::Value(100.0),
        )],
        &context("r"),
        None,
        false,
    );
    let mixed = build_report(
        &config,
        &mixed_boards,
        &[sample(
            "ci.workflow_lines",
            None,
            SampleOutcome::Value(100.0),
        )],
        &context("r"),
        Some(&mixed_baseline),
        true,
    );
    assert_eq!(mixed["gate"]["status"].as_str(), Some("pass"));
    assert_eq!(mixed["gate"]["zero_evidence_boards"], json!([]));
    // An ungated run never names zero-evidence boards either: the field is
    // the gate's failure record, so `not_run` keeps it empty.
    let ungated = build_report(&config, &boards, &[], &context("r"), Some(&baseline), false);
    assert_eq!(ungated["gate"]["status"].as_str(), Some("not_run"));
    assert_eq!(ungated["gate"]["zero_evidence_boards"], json!([]));
    Ok(())
}

#[test]
fn gate_pass_with_gaps_when_missing_evidence_exceeds_half() -> Result<(), String> {
    // Threshold boundary: at or below half stays a plain pass.
    assert_eq!(gate_pass_status(66, 20, 13), "pass");
    assert_eq!(gate_pass_status(66, 37, 17), "pass_with_gaps");
    assert_eq!(gate_pass_status(0, 0, 0), "pass");

    let config = parse_config(MINIMAL)?;
    let baseline = build_report(
        &config,
        &all_boards(),
        &[
            sample(
                "speed.warm_check_ms",
                Some("a"),
                SampleOutcome::Value(1000.0),
            ),
            sample("ci.workflow_lines", None, SampleOutcome::Value(100.0)),
            sample("first_run.friction_events", None, SampleOutcome::Value(0.0)),
        ],
        &context("runner-a"),
        None,
        false,
    );
    // Only one of three metrics is measured this run: the other two are
    // not_measured and, holding baseline values, also uncompared (the per-repository
    // metric is listed both as uncomparable and for its baseline repository missing
    // from this run, so the entries count three), so the
    // regression gate passes only with gaps named in the headline.
    let report = build_report(
        &config,
        &all_boards(),
        &[sample(
            "ci.workflow_lines",
            None,
            SampleOutcome::Value(100.0),
        )],
        &context("runner-a"),
        Some(&baseline),
        true,
    );
    assert_eq!(
        report["gate"]["status"].as_str(),
        Some("pass_with_gaps"),
        "{}",
        report["gate"]
    );
    assert_eq!(
        report["gate"]["counts"],
        json!({
            "meets_target": 1,
            "below_target": 0,
            "not_measured": 2,
            "failed": 0,
            "uncompared": 3,
            "total": 3,
        })
    );
    let markdown = render_markdown(&report);
    assert!(
        markdown.contains("1 meet target")
            && markdown.contains("0 below target")
            && markdown.contains("2 not measured")
            && markdown.contains("0 failed")
            && markdown.contains("3 not compared")
            && markdown.contains("Gate: `pass_with_gaps`"),
        "{markdown}"
    );
    Ok(())
}

#[test]
fn committed_baseline_rollup_would_not_read_as_plain_pass() -> Result<(), String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("metrics/dx-scoreboard/baseline.json");
    let text = std::fs::read_to_string(&path).map_err(|err| err.to_string())?;
    let baseline: Value = serde_json::from_str(&text).map_err(|err| err.to_string())?;
    // The committed baseline is the dishonest headline this fixes: it says
    // `pass` while most of its metrics carry no measured comparison.
    assert_eq!(baseline["gate"]["status"].as_str(), Some("pass"));
    let total = baseline["metrics"].as_array().map_or(0, Vec::len) as u64;
    let not_measured = baseline["metrics"].as_array().map_or(0, |rows| {
        rows.iter()
            .filter(|row| row["status"].as_str() == Some("not_measured"))
            .count()
    }) as u64;
    let uncompared = baseline["gate"]["uncompared"]
        .as_array()
        .map_or(0, Vec::len) as u64;
    assert_eq!(
        gate_pass_status(total, not_measured, uncompared),
        "pass_with_gaps",
        "committed baseline: {total} metrics, {not_measured} not_measured, {uncompared} uncompared"
    );
    Ok(())
}

#[test]
fn repo_view_groups_per_repo_samples() -> Result<(), String> {
    let config = parse_config(MINIMAL)?;
    let samples = vec![sample(
        "speed.warm_check_ms",
        Some("serde"),
        SampleOutcome::Value(700.0),
    )];
    let report = build_report(&config, &all_boards(), &samples, &context("r"), None, false);
    let serde = report["repos"]
        .as_array()
        .and_then(|repos| repos.first())
        .ok_or("repo row missing")?;
    assert_eq!(serde["id"].as_str(), Some("serde"));
    assert_eq!(serde["status"].as_str(), Some("meets_target"));
    assert!(render_markdown(&report).contains("## By repository"));
    Ok(())
}

#[test]
fn extract_commands_reads_spans_labels_and_bash_fences_but_not_powershell() {
    let text = "\
ripr progress: analyzing [diff]
  ripr explain --root '/tmp/a b' --base 'HEAD~1' probe:x
  repair this seam: ripr agent repair --root '/r' --seam-id 1 --phase before
Regeneration command: `ripr check --root '/r' --format json > '/r/out.json'`
Regeneration command (PowerShell): `ripr check --root '/r''s' --format json`
- Cache size: 8 KB (run `ripr cache status` for details)
```bash
ripr agent repair --root '/fence' --phase before
```
```powershell
ripr agent repair --root '/ps''s' --phase before
```
";
    let commands = extract_commands(text);
    assert_eq!(
        commands,
        vec![
            "ripr explain --root '/tmp/a b' --base 'HEAD~1' probe:x".to_string(),
            "ripr agent repair --root '/r' --seam-id 1 --phase before".to_string(),
            "ripr check --root '/r' --format json > '/r/out.json'".to_string(),
            "ripr agent repair --root '/fence' --phase before".to_string(),
        ]
    );
}

#[test]
fn classify_replay_separates_bound_unbound_and_split_roots() {
    let root = "/tmp/x/dx paste $(touch PWNED) it's \"q\"";
    let bound = format!("explain\0--root\0{root}\0probe:x\0");
    assert_eq!(
        classify_replay(true, Some(bound.as_bytes()), Some("/tmp/caller"), root).0,
        PasteVerdict::Bound
    );
    let via_cd = b"check\0--format\0json\0";
    assert_eq!(
        classify_replay(true, Some(via_cd), Some(root), root).0,
        PasteVerdict::Bound
    );
    assert_eq!(
        classify_replay(true, Some(via_cd), Some("/tmp/caller"), root).0,
        PasteVerdict::Unbound
    );
    let split = b"check\0--root\0/tmp/x/dx\0paste\0";
    let split_root = b"check\0--root\0/tmp/x/dx paste its q\0";
    assert_eq!(
        classify_replay(true, Some(split), Some("/tmp/caller"), root).0,
        PasteVerdict::Unsafe
    );
    assert_eq!(
        classify_replay(true, Some(split_root), Some("/tmp/caller"), root).0,
        PasteVerdict::Unsafe
    );
    assert_eq!(
        classify_replay(false, None, None, root).0,
        PasteVerdict::Unsafe
    );
    // Reaching ripr with the root intact is not enough if the line then fails.
    assert_eq!(
        classify_replay(false, Some(bound.as_bytes()), Some("/tmp/caller"), root).0,
        PasteVerdict::Unbound
    );
}

#[test]
fn contradiction_rules_fire_only_on_self_inconsistent_rows() -> Result<(), String> {
    let exposure = json!({"seams": [
        {"file": "a.rs", "line": 1, "evidence": {"reach": "no"}, "related_tests_total": 81},
        {"file": "b.rs", "line": 2, "evidence": {"reach": "no"}, "related_tests_total": 0},
        {"file": "c.rs", "line": 3, "evidence": {"reach": "yes"}, "related_tests_total": 4},
    ]});
    assert_eq!(repo_exposure_contradictions(&exposure).0, 1);

    // Proximity relations are listed beside `reach: no` by design (#6866).
    let listed = |reason: &str| {
        json!({"seams": [{"file": "d.rs", "line": 4, "evidence": {"reach": "no"},
            "related_tests_total": 1,
            "related_tests": [{"name": "t", "relation_reason": reason}]}]})
    };
    for proximity in ["same_test_file", "same_module", "assertion_target_affinity"] {
        assert_eq!(
            repo_exposure_contradictions(&listed(proximity)).0,
            0,
            "{proximity}"
        );
    }
    for reaching in [
        "direct_owner_call",
        "helper_owner_call",
        "re_export_chain_followed",
    ] {
        assert_eq!(
            repo_exposure_contradictions(&listed(reaching)).0,
            1,
            "{reaching}"
        );
    }
    // A capped window can hide a reaching test ranked behind the listed ones.
    let capped = json!({"seams": [{"file": "e.rs", "line": 5, "evidence": {"reach": "no"},
        "related_tests_total": 9,
        "related_tests": vec![json!({"name": "t", "relation_reason": "same_test_file"}); 8]}]});
    assert_eq!(repo_exposure_contradictions(&capped).0, 1);
    // A relation this scan cannot read is not read as clean.
    assert_eq!(
        repo_exposure_contradictions(&listed("brand_new_relation")).0,
        1
    );

    let check = json!({"findings": [
        {"id": "p1", "classification": "no_static_path", "related_tests_total": 2, "evidence": []},
        {"id": "p2", "classification": "static_unknown", "related_tests_total": 0,
         "evidence": ["Related tests were found, but no assertion appears to observe the changed value"]},
        {"id": "p3", "classification": "weakly_exposed", "related_tests_total": 3,
         "evidence": ["Related tests were found, but no assertion appears to observe the changed value"]},
    ]});
    let (count, examples) = check_contradictions(&check)?;
    assert_eq!(count, 2);
    assert!(examples.iter().any(|e| e.starts_with("R2 p1")));
    assert!(examples.iter().any(|e| e.starts_with("R3 p2")));
    assert!(
        check_contradictions(&json!({})).is_err_and(|err| err.contains("missing a findings array"))
    );
    Ok(())
}

#[test]
fn source_build_detection_ignores_comments() {
    assert!(builds_ripr_from_source(
        "    run: cargo install ripr --version 0.11.0 --locked\n"
    ));
    assert!(!builds_ripr_from_source(
        "      # an uncached `cargo install ripr` recompiles for minutes\n"
    ));
    assert!(!builds_ripr_from_source(
        "  url=\"https://github.com/o/ripr/releases/download/v1/a.tar.gz\"\n  cargo install ripr --version 1 --locked\n"
    ));
}

#[test]
fn vm_hwm_parses_kilobytes() {
    let status = "Name:\tripr\nVmPeak:\t  900 kB\nVmHWM:\t   2048 kB\nVmRSS:\t 1000 kB\n";
    assert_eq!(crate::run::parse_vm_hwm_bytes(status), Some(2048 * 1024));
    assert_eq!(crate::run::parse_vm_hwm_bytes("Name:\tx\n"), None);
}

#[test]
fn parse_options_rejects_unknown_boards() {
    assert!(
        parse_options(&["--boards".to_string(), "speed,vibes".to_string()])
            .is_err_and(|err| err.contains("unknown board"))
    );
    let parsed = parse_options(&["--boards".to_string(), "ci,paste".to_string()]);
    assert!(parsed.is_ok_and(|options| options.boards == vec!["ci", "paste"]));
}

fn first_run_config() -> Result<Config, String> {
    parse_config(&MINIMAL.replace(
        "[[metric]]\nid = \"first_run.friction_events\"",
        "[[metric]]\nid = \"first_run.install_seconds\"\nboard = \"first_run\"\ntitle = \"i\"\nunit = \"s\"\ndirection = \"lower_is_better\"\ntarget = 120\nregression_pct = 25\nregression_floor = 30\nrunner_dependent = true\nsource = \"ingest:first-run\"\n\n[[metric]]\nid = \"first_run.time_to_first_useful_result_s\"\nboard = \"first_run\"\ntitle = \"t\"\nunit = \"s\"\ndirection = \"lower_is_better\"\ntarget = 300\nregression_pct = 25\nregression_floor = 60\nrunner_dependent = true\nsource = \"ingest:first-run\"\n\n[[metric]]\nid = \"first_run.decisive_verdicts\"\nboard = \"first_run\"\ntitle = \"d\"\nunit = \"cases\"\ndirection = \"higher_is_better\"\ntarget = 2\nregression_pct = 0\nregression_floor = 0\nrunner_dependent = false\nsource = \"ingest:first-run\"\n\n[[metric]]\nid = \"first_run.unknown_verdicts\"\nboard = \"first_run\"\ntitle = \"u\"\nunit = \"cases\"\ndirection = \"lower_is_better\"\ntarget = 0\nregression_pct = 0\nregression_floor = 0\nrunner_dependent = false\nsource = \"ingest:first-run\"\n\n[[metric]]\nid = \"first_run.friction_events\"",
    ))
}

#[test]
fn the_archive_install_route_never_feeds_the_source_install_metric() -> Result<(), String> {
    let config = first_run_config()?;
    let mut receipt = first_run_receipt(false);
    if let Some(setup) = receipt["setup"].as_array_mut() {
        setup.push(json!({"step": "install_archive", "secs": 1.5, "exit": 0, "friction": []}));
    }
    let samples = parse_ingest(&receipt, &config)?;
    // A 1.5 s download must not become the source-install sample or start the
    // time-to-first-result clock that a compile baseline is compared against.
    assert!(
        !samples
            .iter()
            .any(|s| s.metric == "first_run.install_seconds"
                || s.metric == "first_run.time_to_first_useful_result_s")
    );

    // With both routes in one receipt only the source install is counted.
    if let Some(setup) = receipt["setup"].as_array_mut() {
        setup.push(json!({"step": "install_published", "secs": 128.0, "exit": 0, "friction": []}));
    }
    let samples = parse_ingest(&receipt, &config)?;
    let install = samples
        .iter()
        .find(|s| s.metric == "first_run.install_seconds")
        .map(|s| s.outcome.clone());
    assert_eq!(install, Some(SampleOutcome::Value(128.0)));
    Ok(())
}

fn first_run_receipt(with_install: bool) -> Value {
    let mut setup = vec![json!({"step": "fetch_sources", "secs": 0.2, "exit": 0, "friction": []})];
    if with_install {
        setup.push(json!({"step": "install_published", "secs": 128.0, "exit": 0, "friction": []}));
    }
    json!({
        "schema_version": "first_run.v1",
        "ripr": "ripr 0.11.0",
        "setup": setup,
        "cases": [
            {"case": "semver", "verdict": "infection_unknown", "verdict_reading": "unresolved", "steps": [
                {"step": "doctor", "secs": 0.5, "exit": 0, "friction": []},
                {"step": "check", "secs": 1.5, "exit": 0, "friction": []},
                {"step": "init_ci", "secs": 0.1, "exit": 0, "friction": ["workflow is 2374 lines"]},
            ]},
            {"case": "bytesize", "verdict": "weakly_exposed", "verdict_reading": "agrees with the tests", "steps": [
                {"step": "check", "secs": 2.0, "exit": 2, "friction": ["check exited 2"]},
            ]},
        ],
    })
}

#[test]
fn first_run_receipt_counts_install_through_first_successful_check() -> Result<(), String> {
    let config = first_run_config()?;
    let samples = parse_ingest(&first_run_receipt(true), &config)?;
    let find = |metric: &str, repo: Option<&str>| {
        samples
            .iter()
            .find(|s| s.metric == metric && s.repo_name() == repo)
            .map(|s| s.outcome.clone())
    };
    assert_eq!(
        find("first_run.time_to_first_useful_result_s", Some("semver")),
        Some(SampleOutcome::Value(130.0))
    );
    assert_eq!(
        find("first_run.time_to_first_useful_result_s", Some("bytesize")),
        Some(SampleOutcome::Incomplete(130.0))
    );
    assert_eq!(
        find("first_run.install_seconds", None),
        Some(SampleOutcome::Value(128.0))
    );
    assert_eq!(
        find("first_run.friction_events", None),
        Some(SampleOutcome::Value(2.0))
    );
    assert_eq!(
        find("first_run.unknown_verdicts", None),
        Some(SampleOutcome::Value(1.0))
    );
    // An unknown verdict never counts as decisive, whatever its reading.
    assert_eq!(
        find("first_run.decisive_verdicts", None),
        Some(SampleOutcome::Value(1.0))
    );

    // A receipt from before `verdict_reading`, or one missing a case's
    // reading, leaves the count unmeasured instead of reading as a drop.
    let mut old_receipt = first_run_receipt(true);
    if let Some(cases) = old_receipt["cases"].as_array_mut() {
        for case in cases.iter_mut() {
            case.as_object_mut()
                .map(|fields| fields.remove("verdict_reading"));
        }
    }
    let samples = parse_ingest(&old_receipt, &config)?;
    assert!(
        !samples
            .iter()
            .any(|s| s.metric == "first_run.decisive_verdicts")
    );
    let mut one_missing = first_run_receipt(true);
    if let Some(cases) = one_missing["cases"].as_array_mut()
        && let Some(first) = cases.first_mut()
    {
        first
            .as_object_mut()
            .map(|fields| fields.remove("verdict_reading"));
    }
    let samples = parse_ingest(&one_missing, &config)?;
    assert!(
        !samples
            .iter()
            .any(|s| s.metric == "first_run.decisive_verdicts")
    );

    // An install step with no duration must not pass as a faster install.
    let mut partial = first_run_receipt(true);
    if let Some(setup) = partial["setup"].as_array_mut() {
        setup.push(json!({"step": "install_extra", "exit": 0, "friction": []}));
    }
    let samples = parse_ingest(&partial, &config)?;
    assert_eq!(
        samples
            .iter()
            .find(|s| s.metric == "first_run.install_seconds")
            .map(|s| s.outcome.clone()),
        Some(SampleOutcome::Incomplete(128.0))
    );

    // Without a timed install the journey metric stays unmeasured.
    let samples = parse_ingest(&first_run_receipt(false), &config)?;
    assert!(
        !samples
            .iter()
            .any(|s| s.metric == "first_run.time_to_first_useful_result_s"
                || s.metric == "first_run.install_seconds")
    );

    // An install step with no duration at all is an incomplete sample, not a
    // missing one, so a previously timed install cannot drop out unnoticed.
    let mut untimed = first_run_receipt(false);
    if let Some(setup) = untimed["setup"].as_array_mut() {
        setup.push(json!({"step": "install_published", "exit": 0, "friction": []}));
    }
    let samples = parse_ingest(&untimed, &config)?;
    assert_eq!(
        samples
            .iter()
            .find(|s| s.metric == "first_run.install_seconds")
            .map(|s| s.outcome.clone()),
        Some(SampleOutcome::Incomplete(0.0))
    );

    // A failed install writes no cases; its timing still becomes an
    // incomplete install sample and no case-dependent metric appears.
    let failed = json!({
        "schema_version": "first_run.v1",
        "ripr": "ripr 0.11.0",
        "setup": [{"step": "install_published", "secs": 20.0, "exit": 101, "friction": []}],
        "cases": [],
    });
    let samples = parse_ingest(&failed, &config)?;
    assert_eq!(samples.len(), 1);
    assert_eq!(
        samples
            .first()
            .map(|s| (s.metric.as_str(), s.outcome.clone())),
        Some(("first_run.install_seconds", SampleOutcome::Incomplete(20.0)))
    );

    // A receipt with an install step but no `cases` array is malformed, not
    // an install-failed walk.
    let no_cases = json!({
        "schema_version": "first_run.v1",
        "ripr": "r",
        "setup": [{"step": "install_published", "secs": 20.0, "exit": 0, "friction": []}],
    });
    let rejected = parse_ingest(&no_cases, &config).err();
    assert!(rejected.is_some_and(|e| e.contains("cases array")));

    // No install step and no cases is still rejected.
    let empty = json!({"schema_version": "first_run.v1", "ripr": "r", "setup": [], "cases": []});
    let rejected = parse_ingest(&empty, &config).err();
    assert!(rejected.is_some_and(|e| e.contains("non-empty cases")));
    Ok(())
}

#[test]
fn shared_corpus_manifest_maps_fast_tier_to_default_runs() -> Result<(), String> {
    let manifest = json!({
        "kind": "ripr_rust_corpus_manifest",
        "corpus_version": "2026-10-04.1",
        "repos": [
            {"id": "serde", "url": "u", "tier": "fast",
             "sha": "9d3410e3f4e38f9ea1a798e7ae9fab71577ab31b",
             "base_sha": "b7dbf7e3cb53bc9b9442047229e4f125bb07783e"},
            {"id": "tokio", "url": "u", "tier": "full",
             "sha": "9d3410e3f4e38f9ea1a798e7ae9fab71577ab31b"},
        ],
    });
    let (version, corpus) = corpus_from_manifest(&manifest)?;
    assert_eq!(version, "2026-10-04.1");
    assert_eq!(corpus.len(), 2);
    assert!(
        corpus
            .first()
            .is_some_and(|serde| !serde.heavy && serde.base_sha.is_some())
    );
    assert!(
        corpus
            .get(1)
            .is_some_and(|tokio| tokio.heavy && tokio.base_sha.is_none())
    );
    assert!(corpus_from_manifest(&json!({"kind": "other"})).is_err_and(|e| e.contains("kind")));
    Ok(())
}

#[test]
fn mutation_spot_check_receipt_maps_agreement_and_join_coverage() -> Result<(), String> {
    let receipt = json!({
        "schema_version": "ripr-mutation-spot-check-v2",
        "scored_families": {
            "claims_discriminator": {"agreement_rate": 1.0, "mutants_scored": 14},
            "claims_no_discriminator": {"agreement_rate": 0.043, "mutants_scored": 23},
        },
        "repos": [
            {"name": "atuin", "revision": "90f590b9", "cargo_mutants_version": "27.1.0",
             "mutant_set_sha256": "aa", "cargo_mutants_args": null,
             "pairings": {"canonical_precise": 2, "records_total": 86, "seam_precise": 80},
             "calibration_metrics": {"mutants_total": 86}},
            {"name": "semver", "revision": "280ebcb6", "cargo_mutants_version": "27.1.0",
             "mutant_set_sha256": "bb", "cargo_mutants_args": null,
             "pairings": {"canonical_precise": 170, "records_total": 1659},
             "calibration_metrics": {"mutants_total": 1659}},
        ],
        "pilot_top_recommendations": {"scored": 39, "precision": 0.385, "by_tier": {"seam": {"confirmed": 2, "refuted": 5}, "owner": {"confirmed": 13, "refuted": 19}}, "repos": [{"name": "semver"}, {"name": "humantime"}]},
    });
    let input = mutation_spot_check_to_input(&receipt)?;
    let value = |id: &str| {
        input["metrics"]
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["id"].as_str() == Some(id)))
            .and_then(|row| row["value"].as_f64())
    };
    assert_eq!(value("trust.discriminator_claim_agreement"), Some(1.0));
    assert_eq!(value("trust.gap_claim_agreement"), Some(0.043));
    assert!(
        value("trust.mutation_join_coverage").is_some_and(|v| (v - 172.0 / 1745.0).abs() < 1e-9)
    );
    assert_eq!(
        value("trust.pilot_top_recommendation_precision"),
        Some(0.385)
    );
    let pilot_evidence = input["metrics"].as_array().and_then(|rows| {
        rows.iter()
            .find(|row| row["id"] == "trust.pilot_top_recommendation_precision")
            .and_then(|row| row["evidence"].as_str())
    });
    // The pilot row carries the receipt version and the pooled population
    // like the agreement rows, so its baseline guard is the same (#6311).
    assert!(
        pilot_evidence.is_some_and(|evidence| evidence.starts_with(
            "ripr-mutation-spot-check-v2: 39 pilot recommendations scored (seam 2/7, line 0/0, owner 13/32) over semver, humantime population=["
        )),
        "{pilot_evidence:?}"
    );

    let evidence = |input: &Value| input["evidence"].as_str().unwrap_or_default().to_string();
    assert!(
        !evidence(&input).contains("cargo-mutants arguments"),
        "{}",
        evidence(&input)
    );

    let config = load_config(&committed_config())?;
    let samples = parse_ingest(&receipt, &config)?;
    assert_eq!(samples.len(), 4);

    let mut empty_args = receipt.clone();
    empty_args["repos"][0]["cargo_mutants_args"] = json!([]);
    let input = mutation_spot_check_to_input(&empty_args)?;
    assert!(
        !evidence(&input).contains("cargo-mutants arguments"),
        "{}",
        evidence(&input)
    );

    let mut sampled = receipt.clone();
    sampled["repos"][0]["cargo_mutants_args"] = json!(["--re=decode"]);
    let caveat = "1 of 2 repositories ran with cargo-mutants arguments";
    let input = mutation_spot_check_to_input(&sampled)?;
    assert!(evidence(&input).contains(caveat), "{}", evidence(&input));
    // Ingest publishes each row's own evidence, so the caveat must reach
    // every sample, not only the top-level evidence.
    let samples = parse_ingest(&sampled, &config)?;
    assert_eq!(samples.len(), 4);
    for sample in &samples {
        assert!(sample.detail.contains(caveat), "{}", sample.detail);
    }
    let unsampled = parse_ingest(&receipt, &config)?;
    assert!(
        unsampled
            .iter()
            .all(|sample| !sample.detail.contains("cargo-mutants arguments"))
    );

    // A baseline row recorded from a v1 receipt is not a like-for-like
    // trend, so it is not compared; one recorded from v2 is.
    let current = build_report(
        &config,
        &["trust".to_string()],
        &unsampled,
        &context("r"),
        None,
        false,
    );
    let mut v1_baseline = current.clone();
    for row in v1_baseline["metrics"].as_array_mut().into_iter().flatten() {
        for sample in row["samples"].as_array_mut().into_iter().flatten() {
            sample["detail"] =
                json!("ingested from mutation-spot-check: 14 seam-precise mutants scored");
        }
    }
    for (baseline, comparable) in [(&v1_baseline, false), (&current, true)] {
        let report = build_report(
            &config,
            &["trust".to_string()],
            &unsampled,
            &context("r"),
            Some(baseline),
            true,
        );
        for id in [
            "trust.discriminator_claim_agreement",
            "trust.gap_claim_agreement",
            "trust.mutation_join_coverage",
            "trust.pilot_top_recommendation_precision",
        ] {
            assert_eq!(
                metric(&report, id)?["baseline"]["comparable"].as_bool(),
                Some(comparable),
                "{id}"
            );
        }
    }

    // Every row names the population it pooled, as one JSON value.
    let names = |detail: &str| -> Option<Vec<String>> {
        let start = detail.find(" population=")? + " population=".len();
        let population: Value = serde_json::from_str(&detail[start..]).ok()?;
        population.as_array().map(|members| {
            members
                .iter()
                .map(|member| member["name"].as_str().unwrap_or_default().to_string())
                .collect()
        })
    };
    for sample in &unsampled {
        assert_eq!(
            names(&sample.detail),
            Some(vec!["atuin".to_string(), "semver".to_string()]),
            "{}",
            sample.detail
        );
    }

    // A pooled rate over a different population is not a trend: swapping a
    // repository, moving a revision, or changing the cargo-mutants arguments
    // or version each make the baseline incomparable (#6311). Repository
    // order alone does not.
    let comparable_against = |receipt: &Value| -> Result<Vec<Option<bool>>, String> {
        let samples = parse_ingest(receipt, &config)?;
        let report = build_report(
            &config,
            &["trust".to_string()],
            &samples,
            &context("r"),
            Some(&current),
            true,
        );
        [
            "trust.discriminator_claim_agreement",
            "trust.gap_claim_agreement",
            "trust.mutation_join_coverage",
            "trust.pilot_top_recommendation_precision",
        ]
        .iter()
        .map(|id| Ok(metric(&report, id)?["baseline"]["comparable"].as_bool()))
        .collect()
    };
    let mut reordered = receipt.clone();
    if let Some(repos) = reordered["repos"].as_array_mut() {
        repos.reverse();
    }
    assert_eq!(comparable_against(&reordered)?, vec![Some(true); 4]);
    let mut swapped = receipt.clone();
    swapped["repos"][1]["name"] = json!("ripgrep");
    let mut moved = receipt.clone();
    moved["repos"][0]["revision"] = json!("0123abcd");
    let mut upgraded = receipt.clone();
    upgraded["repos"][1]["cargo_mutants_version"] = json!("27.2.0");
    // A supplied mutants.out whose arguments went unrecorded (null) is not
    // the same population as a run this harness started with none ([]),
    // and a different mutant set is a different population whatever the
    // recorded arguments say.
    let mut recorded = receipt.clone();
    recorded["repos"][0]["cargo_mutants_args"] = json!([]);
    let mut reselected = receipt.clone();
    reselected["repos"][0]["mutant_set_sha256"] = json!("cc");
    // An argument that mimics the population marker cannot hide the rest.
    let mut marker = receipt.clone();
    marker["repos"][0]["cargo_mutants_args"] = json!([" population=[]"]);
    // A different harness timeout turns slow caught mutants into timeouts.
    let mut timed = receipt.clone();
    timed["repos"][0]["mutant_timeout_secs"] = json!(5);
    for changed in [
        &swapped,
        &moved,
        &upgraded,
        &sampled,
        &recorded,
        &reselected,
        &marker,
        &timed,
    ] {
        assert_eq!(comparable_against(changed)?, vec![Some(false); 4]);
    }
    // An unrecorded cargo-mutants version could hide an instrument change,
    // so it is not comparable even against a baseline that also lacks it.
    let mut unversioned = receipt.clone();
    unversioned["repos"][1]["cargo_mutants_version"] = Value::Null;
    let unversioned_samples = parse_ingest(&unversioned, &config)?;
    let unversioned_baseline = build_report(
        &config,
        &["trust".to_string()],
        &unversioned_samples,
        &context("r"),
        None,
        false,
    );
    let report = build_report(
        &config,
        &["trust".to_string()],
        &unversioned_samples,
        &context("r"),
        Some(&unversioned_baseline),
        true,
    );
    assert_eq!(
        metric(&report, "trust.gap_claim_agreement")?["baseline"]["comparable"].as_bool(),
        Some(false)
    );
    for (field, malformed) in [
        ("cargo_mutants_version", json!("")),
        ("cargo_mutants_version", json!(27)),
        ("mutant_timeout_secs", json!(0)),
        ("mutant_timeout_secs", json!("60")),
    ] {
        let mut bad = receipt.clone();
        bad["repos"][0][field] = malformed;
        assert!(mutation_spot_check_to_input(&bad).is_err(), "{field}");
    }
    let samples = parse_ingest(&swapped, &config)?;
    let report = build_report(
        &config,
        &["trust".to_string()],
        &samples,
        &context("r"),
        Some(&current),
        true,
    );
    let reason = metric(&report, "trust.gap_claim_agreement")?["baseline"]["reason"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(
        reason.contains(r#""name":"semver""#) && reason.contains(r#""name":"ripgrep""#),
        "{reason}"
    );

    // Argument vectors compare as vectors, not as text joined by spaces.
    let mut split = receipt.clone();
    split["repos"][0]["cargo_mutants_args"] = json!(["--re=a", "--exclude=b"]);
    let mut joined = receipt.clone();
    joined["repos"][0]["cargo_mutants_args"] = json!(["--re=a --exclude=b"]);
    let split_report = build_report(
        &config,
        &["trust".to_string()],
        &parse_ingest(&split, &config)?,
        &context("r"),
        None,
        false,
    );
    let report = build_report(
        &config,
        &["trust".to_string()],
        &parse_ingest(&joined, &config)?,
        &context("r"),
        Some(&split_report),
        true,
    );
    assert_eq!(
        metric(&report, "trust.gap_claim_agreement")?["baseline"]["comparable"].as_bool(),
        Some(false)
    );

    // A v2 baseline written before rows named their population cannot show
    // it measured the same repositories, so it is not compared either.
    let mut unrecorded = current.clone();
    for row in unrecorded["metrics"].as_array_mut().into_iter().flatten() {
        for sample in row["samples"].as_array_mut().into_iter().flatten() {
            sample["detail"] = json!(
                "ingested from mutation-spot-check: ripr-mutation-spot-check-v2: 14 canonical precise mutants scored"
            );
        }
    }
    let report = build_report(
        &config,
        &["trust".to_string()],
        &unsampled,
        &context("r"),
        Some(&unrecorded),
        true,
    );
    assert_eq!(
        metric(&report, "trust.mutation_join_coverage")?["baseline"]["comparable"].as_bool(),
        Some(false)
    );

    // v1 operator-text pairings measure a different population, so a v1
    // receipt is refused rather than read through a key fallback.
    let mut v1 = receipt.clone();
    v1["schema_version"] = json!("ripr-mutation-spot-check-v1");
    assert!(
        parse_ingest(&v1, &config)
            .is_err_and(|e| e.contains("re-run `cargo xtask mutation-spot-check`"))
    );

    // A receipt from before the pilot section, or with nothing scored, adds
    // no pilot row rather than a misleading zero.
    // A run with a repository's pilot unavailable measured a smaller
    // population, so it publishes no pilot row either.
    for section in [
        None,
        Some(json!({"scored": 0, "precision": null})),
        Some(json!({"scored": 39, "precision": 0.4, "unavailable_repos": 1})),
    ] {
        let mut older = receipt.clone();
        match section {
            Some(section) => older["pilot_top_recommendations"] = section,
            None => {
                older
                    .as_object_mut()
                    .map(|map| map.remove("pilot_top_recommendations"));
            }
        }
        let rows = mutation_spot_check_to_input(&older)?;
        assert!(rows["metrics"].as_array().is_some_and(|rows| {
            rows.iter()
                .all(|row| row["id"] != "trust.pilot_top_recommendation_precision")
        }));
    }
    // A present section with an unreadable count is a malformed receipt.
    let mut malformed = receipt.clone();
    malformed["pilot_top_recommendations"]["unavailable_repos"] = json!("1");
    if mutation_spot_check_to_input(&malformed).is_ok() {
        return Err("accepted a string unavailable_repos".to_string());
    }
    for scored in [json!(null), json!("39"), json!(-1)] {
        let mut malformed = receipt.clone();
        malformed["pilot_top_recommendations"]["scored"] = scored.clone();
        if mutation_spot_check_to_input(&malformed).is_ok() {
            return Err(format!("accepted pilot scored {scored}"));
        }
    }
    Ok(())
}

#[test]
fn strict_recall_of_missed_is_informational_and_flagged_carries_the_target() -> Result<(), String> {
    // The 0.8 bar belongs only to flagged-or-unknown recall; strict ungripped
    // recall is informational (target 0, regression floor only), so its
    // ~11% checked-in value is never reported as below target (#12900).
    let config = load_config(&committed_config())?;
    let metric = |id: &str| {
        config
            .metric
            .iter()
            .find(|metric| metric.id == id)
            .ok_or_else(|| format!("{id} missing from scoreboards.toml"))
    };
    let strict = metric("trust.mutation_recall_of_missed")?;
    assert!(
        strict.target.abs() < f64::EPSILON,
        "strict recall must carry no target bar, got {}",
        strict.target
    );
    assert!(
        strict.title.contains("informational"),
        "strict recall title must note it is informational: {}",
        strict.title
    );
    assert!((strict.regression_floor - 0.05).abs() < 1e-9);
    let flagged = metric("trust.mutation_recall_flagged_or_unknown")?;
    assert!((flagged.target - 0.8).abs() < 1e-9);
    assert!((flagged.regression_floor - 0.05).abs() < 1e-9);
    Ok(())
}

#[test]
fn mutation_spot_check_receipt_generates_recall_and_no_seam_rows() -> Result<(), String> {
    // Small fixture mirroring the checked-in receipt's shape (#12900): the
    // rows must be computed from counts, so removing or miscomputing the
    // generation changes these exact values and fails.
    let receipt = json!({
        "schema_version": "ripr-mutation-spot-check-v2",
        "scored_families": {
            "claims_discriminator": {"agreement_rate": 1.0, "mutants_scored": 14},
            "claims_no_discriminator": {"agreement_rate": 0.043, "mutants_scored": 23},
        },
        "repos": [
            {"name": "atuin", "revision": "90f590b9", "cargo_mutants_version": "27.1.0",
             "mutant_set_sha256": "aa", "cargo_mutants_args": null,
             "pairings": {"canonical_precise": 2, "records_total": 86},
             "calibration_metrics": {"mutants_total": 86}},
        ],
        "recall_of_missed": {
            "missed_total": 322,
            "ungripped_missed": 34,
            "ungripped_share_of_missed": 0.106,
            "flagged_or_unknown_missed": 189,
            "flagged_or_unknown_share_of_missed": 0.587,
        },
        "seam_coverage": {
            "mutants_total": 1745,
            "no_containing_seam": 843,
            "no_containing_seam_share": 0.483,
        },
    });
    let input = mutation_spot_check_to_input(&receipt)?;
    let value = |id: &str| {
        input["metrics"]
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["id"].as_str() == Some(id)))
            .and_then(|row| row["value"].as_f64())
    };
    assert!(
        value("trust.mutation_recall_of_missed").is_some_and(|v| (v - 34.0 / 322.0).abs() < 1e-9),
        "{input}"
    );
    assert!(
        value("trust.mutation_recall_flagged_or_unknown")
            .is_some_and(|v| (v - 189.0 / 322.0).abs() < 1e-9),
        "{input}"
    );
    assert!(
        value("trust.mutation_no_seam_share").is_some_and(|v| (v - 843.0 / 1745.0).abs() < 1e-9),
        "{input}"
    );
    let evidence_of = |id: &str| {
        input["metrics"].as_array().and_then(|rows| {
            rows.iter()
                .find(|row| row["id"].as_str() == Some(id))
                .and_then(|row| row["evidence"].as_str().map(str::to_string))
        })
    };
    assert!(
        evidence_of("trust.mutation_recall_of_missed")
            .is_some_and(|e| e.contains("34 of 322 runtime-missed mutants flagged ungripped")),
        "{input}"
    );
    assert!(
        evidence_of("trust.mutation_no_seam_share")
            .is_some_and(|e| e.contains("843 of 1745 mutants have no containing static seam")),
        "{input}"
    );

    // The generated rows must be declared metrics: ingest admits them.
    let config = load_config(&committed_config())?;
    let samples = parse_ingest(&receipt, &config)?;
    assert_eq!(samples.len(), 6, "{samples:?}");
    for id in [
        "trust.mutation_recall_of_missed",
        "trust.mutation_recall_flagged_or_unknown",
        "trust.mutation_no_seam_share",
    ] {
        assert!(samples.iter().any(|s| s.metric == id), "{id}: {samples:?}");
    }

    // A stored share that disagrees with the counts is hand-derived drift.
    let mut drifted = receipt.clone();
    drifted["recall_of_missed"]["ungripped_share_of_missed"] = json!(0.5);
    assert!(
        mutation_spot_check_to_input(&drifted).is_err_and(|err| err.contains("disagrees with"))
    );
    let mut drifted = receipt.clone();
    drifted["seam_coverage"]["no_containing_seam"] = json!(2000);
    assert!(
        mutation_spot_check_to_input(&drifted)
            .is_err_and(|err| err.contains("counts 2000 of only 1745"))
    );
    let mut missing = receipt.clone();
    missing["recall_of_missed"]
        .as_object_mut()
        .map(|map| map.remove("ungripped_missed"));
    assert!(
        mutation_spot_check_to_input(&missing)
            .is_err_and(|err| err.contains("needs ungripped_missed"))
    );

    // Older receipts without the sections simply omit the rows.
    let mut older = receipt.clone();
    older
        .as_object_mut()
        .map(|map| map.remove("recall_of_missed"));
    older.as_object_mut().map(|map| map.remove("seam_coverage"));
    let rows = mutation_spot_check_to_input(&older)?;
    assert!(rows["metrics"].as_array().is_some_and(|rows| {
        rows.iter().all(|row| {
            !matches!(
                row["id"].as_str(),
                Some(
                    "trust.mutation_recall_of_missed"
                        | "trust.mutation_recall_flagged_or_unknown"
                        | "trust.mutation_no_seam_share"
                )
            )
        })
    }));
    // A zero denominator claims no figure.
    let mut empty = receipt.clone();
    empty["recall_of_missed"]["missed_total"] = json!(0);
    empty["recall_of_missed"]["ungripped_missed"] = json!(0);
    empty["recall_of_missed"]["flagged_or_unknown_missed"] = json!(0);
    empty["recall_of_missed"]["ungripped_share_of_missed"] = json!(null);
    empty["recall_of_missed"]["flagged_or_unknown_share_of_missed"] = json!(null);
    let rows = mutation_spot_check_to_input(&empty)?;
    assert!(rows["metrics"].as_array().is_some_and(|rows| {
        rows.iter()
            .all(|row| row["id"] != "trust.mutation_recall_of_missed")
    }));
    // A positive numerator over a zero denominator is impossible, not a
    // figure to omit: 0/0 above is omitted, 1/0 must fail ingest.
    let mut impossible = receipt.clone();
    impossible["recall_of_missed"]["missed_total"] = json!(0);
    impossible["recall_of_missed"]["ungripped_missed"] = json!(1);
    assert!(
        mutation_spot_check_to_input(&impossible)
            .is_err_and(|err| err.contains("counts 1 of only 0"))
    );
    let mut impossible = receipt.clone();
    impossible["seam_coverage"]["mutants_total"] = json!(0);
    impossible["seam_coverage"]["no_containing_seam"] = json!(1);
    assert!(
        mutation_spot_check_to_input(&impossible)
            .is_err_and(|err| err.contains("counts 1 of only 0"))
    );
    Ok(())
}

#[test]
fn genre_keys_do_not_change_mutation_spot_check_ingest() -> Result<(), String> {
    // Additive-v2 genre retention: a v2 receipt with genre cross-tabs ingests
    // to exactly the same input (and samples) as the same receipt without them.
    let receipt = json!({
        "schema_version": "ripr-mutation-spot-check-v2",
        "scored_families": {
            "claims_discriminator": {"agreement_rate": 1.0, "mutants_scored": 14},
            "claims_no_discriminator": {"agreement_rate": 0.043, "mutants_scored": 23},
        },
        "repos": [
            {"name": "atuin", "revision": "90f590b9", "cargo_mutants_version": "27.1.0",
             "mutant_set_sha256": "aa", "cargo_mutants_args": null,
             "pairings": {"canonical_precise": 2, "records_total": 86},
             "calibration_metrics": {"mutants_total": 86}},
        ],
    });
    let mut with_genre = receipt.clone();
    with_genre["outcomes_by_disposition_and_genre"] =
        json!({"canonical_precise": {"BinaryOperator": {"caught": 2}}});
    with_genre["outcomes_by_grip_class_and_genre"] =
        json!({"strongly_gripped": {"BinaryOperator": {"caught": 2}}});
    with_genre["genre_outcomes_by_language"] = json!({"rust": {
        "outcomes_by_disposition_and_genre": with_genre["outcomes_by_disposition_and_genre"].clone(),
        "outcomes_by_grip_class_and_genre": with_genre["outcomes_by_grip_class_and_genre"].clone(),
    }});
    with_genre["repos"][0]["outcomes_by_disposition_and_genre"] =
        json!({"canonical_precise": {"BinaryOperator": {"caught": 2}}});
    with_genre["repos"][0]["outcomes_by_grip_class_and_genre"] =
        json!({"strongly_gripped": {"BinaryOperator": {"caught": 2}}});
    with_genre["synthetic_diff_verdict"] = json!({
        "outcomes_by_disposition_and_genre": {"canonical_precise": {"EqualityOperator": {"caught": 1}}},
        "outcomes_by_grip_class_and_genre": {"strongly_gripped": {"EqualityOperator": {"caught": 1}}},
    });
    assert_eq!(
        mutation_spot_check_to_input(&with_genre)?,
        mutation_spot_check_to_input(&receipt)?
    );
    let config = load_config(&committed_config())?;
    let without = parse_ingest(&receipt, &config)?;
    let with = parse_ingest(&with_genre, &config)?;
    assert_eq!(with.len(), without.len());
    for (a, b) in with.iter().zip(&without) {
        assert_eq!(a.metric, b.metric);
        assert_eq!(a.detail, b.detail);
    }
    Ok(())
}

#[test]
fn a_receipt_counting_more_ungripped_than_flagged_or_unknown_fails_ingest() {
    // The producer's flagged-or-unknown class includes ungripped, so this
    // receipt is contradictory even though each ratio is internally
    // consistent (#12900).
    let receipt = json!({
        "schema_version": "ripr-mutation-spot-check-v2",
        "scored_families": {
            "claims_discriminator": {"agreement_rate": 1.0, "mutants_scored": 14},
            "claims_no_discriminator": {"agreement_rate": 0.043, "mutants_scored": 23},
        },
        "repos": [
            {"name": "atuin", "revision": "90f590b9", "cargo_mutants_version": "27.1.0",
             "mutant_set_sha256": "aa", "cargo_mutants_args": null,
             "pairings": {"canonical_precise": 2, "records_total": 86},
             "calibration_metrics": {"mutants_total": 86}},
        ],
        "recall_of_missed": {
            "missed_total": 10,
            "ungripped_missed": 2,
            "ungripped_share_of_missed": 0.2,
            "flagged_or_unknown_missed": 1,
            "flagged_or_unknown_share_of_missed": 0.1,
        },
        "seam_coverage": {
            "mutants_total": 1745,
            "no_containing_seam": 843,
            "no_containing_seam_share": 0.483,
        },
    });
    assert!(
        mutation_spot_check_to_input(&receipt)
            .is_err_and(|error| error.contains("counts 2 ungripped of 1 flagged-or-unknown"))
    );
}

#[test]
fn a_non_object_spot_check_section_fails_with_its_name() {
    // A present-but-malformed section must name itself. Indexing a string
    // yields Null, which would otherwise report a missing integer key and
    // hide that the section itself is the problem.
    let receipt = json!({
        "schema_version": "ripr-mutation-spot-check-v2",
        "scored_families": {
            "claims_discriminator": {"agreement_rate": 1.0, "mutants_scored": 14},
            "claims_no_discriminator": {"agreement_rate": 0.043, "mutants_scored": 23},
        },
        "repos": [
            {"name": "atuin", "revision": "90f590b9", "cargo_mutants_version": "27.1.0",
             "mutant_set_sha256": "aa", "cargo_mutants_args": null,
             "pairings": {"canonical_precise": 2, "records_total": 86},
             "calibration_metrics": {"mutants_total": 86}},
        ],
        "recall_of_missed": "n/a",
    });
    assert!(
        mutation_spot_check_to_input(&receipt)
            .is_err_and(|err| err.contains("`recall_of_missed` must be a JSON object")),
        "a non-object section must name itself"
    );
}

#[test]
fn mutation_spot_check_checked_in_receipt_generates_issue_12900_values() -> Result<(), String> {
    // Pin the generation against the real checked-in receipt: 34/322 strict
    // recall (~11%), 189/322 flagged-or-unknown, 843/1745 no-seam (~48%).
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../metrics/public-proof/mutation-spot-check.json");
    let text = fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
    let receipt: Value =
        serde_json::from_str(&text).map_err(|err| format!("{}: {err}", path.display()))?;
    let input = mutation_spot_check_to_input(&receipt)?;
    let value = |id: &str| {
        input["metrics"]
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["id"].as_str() == Some(id)))
            .and_then(|row| row["value"].as_f64())
    };
    assert!(
        value("trust.mutation_recall_of_missed").is_some_and(|v| (v - 34.0 / 322.0).abs() < 1e-9),
        "{input}"
    );
    assert!(
        value("trust.mutation_recall_flagged_or_unknown")
            .is_some_and(|v| (v - 189.0 / 322.0).abs() < 1e-9),
        "{input}"
    );
    assert!(
        value("trust.mutation_no_seam_share").is_some_and(|v| (v - 843.0 / 1745.0).abs() < 1e-9),
        "{input}"
    );
    Ok(())
}

#[test]
fn a_config_without_the_generated_rows_still_loads_the_checked_in_receipt() -> Result<(), String> {
    // #12900 added three trust rows. A `--config` written before them never
    // declared them, and ingest rejects an undeclared metric, so the
    // projection must drop exactly those three and keep every other row
    // strict: an undeclared pre-#12900 metric still fails.
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../metrics/public-proof/mutation-spot-check.json");
    let text = fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
    let receipt: Value =
        serde_json::from_str(&text).map_err(|err| format!("{}: {err}", path.display()))?;
    let mut config = parse_config(include_str!(
        "../../../../benchmarks/dx_scoreboard/scoreboards.toml"
    ))?;
    config
        .metric
        .retain(|metric| !GENERATED_RECALL_ROWS.contains(&metric.id.as_str()));
    let samples = parse_ingest(&receipt, &config)?;
    let ids: Vec<&str> = samples
        .iter()
        .map(|sample| sample.metric.as_str())
        .collect();
    for id in GENERATED_RECALL_ROWS {
        assert!(
            !ids.contains(&id),
            "{id} persisted through a config that never declared it: {ids:?}"
        );
    }
    assert!(
        ids.contains(&"trust.discriminator_claim_agreement"),
        "the pre-#12900 rows must still load: {ids:?}"
    );
    Ok(())
}

#[test]
fn checked_in_spot_check_receipt_still_yields_its_recorded_figures() -> Result<(), String> {
    let receipt: Value = serde_json::from_str(include_str!(
        "../../../../metrics/public-proof/mutation-spot-check.json"
    ))
    .map_err(|err| err.to_string())?;
    assert_eq!(receipt["schema_version"], "ripr-mutation-spot-check-v2");
    // Genre keys are additive in v2: whether the checked-in receipt has
    // been refreshed to carry them or not, its recorded figures stand.
    assert_eq!(receipt["recall_of_missed"]["ungripped_missed"], 34);
    assert_eq!(receipt["recall_of_missed"]["missed_total"], 322);
    assert_eq!(
        receipt["recall_of_missed"]["flagged_or_unknown_missed"],
        189
    );
    assert_eq!(receipt["seam_coverage"]["no_containing_seam"], 843);
    assert_eq!(receipt["seam_coverage"]["mutants_total"], 1745);
    // It still ingests, and adding genre keys changes no ingested metric.
    let plain = mutation_spot_check_to_input(&receipt)?;
    let mut with_genre = receipt.clone();
    with_genre["outcomes_by_disposition_and_genre"] =
        json!({"canonical_precise": {"BinaryOperator": {"caught": 1}}});
    assert_eq!(mutation_spot_check_to_input(&with_genre)?, plain);
    Ok(())
}

#[test]
fn a_slower_install_fails_the_gate_against_a_same_runner_baseline() -> Result<(), String> {
    // Slack is max(baseline * regression_pct/100, regression_floor) from the
    // committed first_run.install_seconds row. Hard-coding 158 s / 170 s here
    // would keep passing after those margins change.
    let config = parse_config(include_str!(
        "../../../../benchmarks/dx_scoreboard/scoreboards.toml"
    ))?;
    let install = config
        .metric
        .iter()
        .find(|metric| metric.id == "first_run.install_seconds")
        .ok_or("first_run.install_seconds missing from scoreboards.toml")?;
    if install.regression_additive {
        return Err(
            "first_run.install_seconds uses additive slack; this test derives max(pct, floor)"
                .to_string(),
        );
    }
    if !install.runner_dependent {
        return Err("first_run.install_seconds must be runner_dependent".to_string());
    }
    let pct = install.regression_pct;
    let floor = install.regression_floor;
    // The receipt also emits time_to_first_useful_result_s, which moves with
    // install duration. Gate only the parsed install metric so a larger
    // install slack cannot fail the other row.
    let mut gate_config = config.clone();
    gate_config
        .metric
        .retain(|metric| metric.id == "first_run.install_seconds");
    let boards = vec!["first_run".to_string()];
    let with_install = |secs: f64| -> Result<Vec<Sample>, String> {
        let mut receipt = first_run_receipt(true);
        let steps = receipt["setup"]
            .as_array_mut()
            .ok_or("receipt setup missing")?;
        for step in steps.iter_mut() {
            if step["step"].as_str() == Some("install_published") {
                step["secs"] = json!(secs);
            }
        }
        parse_ingest(&receipt, &config)
    };
    let baseline_samples = parse_ingest(&first_run_receipt(true), &config)?;
    let baseline_secs = baseline_samples
        .iter()
        .find(|sample| sample.metric == "first_run.install_seconds")
        .and_then(|sample| match sample.outcome {
            SampleOutcome::Value(value) => Some(value),
            _ => None,
        })
        .ok_or("first_run receipt did not yield a completed install_seconds sample")?;
    let slack = (baseline_secs * pct / 100.0).max(floor);
    if slack < 1.0 {
        return Err(
            "first_run.install_seconds slack is under 1 s; cannot place \
             just-inside/just-outside samples"
                .to_string(),
        );
    }
    // Stay 1 s off the allowed worsening so an exact-boundary sample cannot
    // fail from floating-point rounding of pct * baseline.
    let inside = baseline_secs + slack - 1.0;
    let outside = baseline_secs + slack + 1.0;
    let baseline = build_report(
        &gate_config,
        &boards,
        &baseline_samples,
        &context("runner-a"),
        None,
        false,
    );
    let gate = |secs: f64, runner: &str| -> Result<Value, String> {
        Ok(build_report(
            &gate_config,
            &boards,
            &with_install(secs)?,
            &context(runner),
            Some(&baseline),
            true,
        ))
    };
    assert_eq!(
        gate(inside, "runner-a")?["gate"]["status"].as_str(),
        Some("pass")
    );
    let slower = gate(outside, "runner-a")?;
    assert_eq!(slower["gate"]["status"].as_str(), Some("fail"));
    assert!(
        gate_failure_message(&slower).contains("first_run.install_seconds"),
        "{}",
        gate_failure_message(&slower)
    );
    // A different runner class is never compared for a wall-time metric.
    assert_eq!(
        gate(outside, "runner-b")?["gate"]["status"].as_str(),
        Some("pass_with_gaps")
    );
    Ok(())
}

#[test]
fn the_nightly_row_receipt_gates_a_slower_walk_and_a_failed_step() -> Result<(), String> {
    // The nightly lane ingests first-run-rows.jsonl because only the row
    // converter emits walk seconds and failed steps; the summary receipt cannot
    // fail the gate on either.
    let config = parse_config(include_str!(
        "../../../../benchmarks/dx_scoreboard/scoreboards.toml"
    ))?;
    let boards = vec!["first_run".to_string()];
    let rows = |walk: f64, check_exit: i32| -> Result<Vec<Sample>, String> {
        let text = [
            r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"_setup","step":"install_published","metric":"secs","value":40.0,"budget":null,"better":"lower"}"#.to_string(),
            r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"_setup","step":"install_published","metric":"exit","value":0,"budget":0,"better":"equal"}"#.to_string(),
            format!(r#"{{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"check","metric":"secs","value":{walk},"budget":60,"better":"lower"}}"#),
            format!(r#"{{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"check","metric":"exit","value":{check_exit},"budget":0,"better":"equal"}}"#),
        ]
        .join("\n");
        parse_ingest(&parse_ingest_text(&text)?, &config)
    };
    let baseline = build_report(
        &config,
        &boards,
        &rows(5.0, 0)?,
        &context("runner-a"),
        None,
        false,
    );
    let gate = |walk: f64, exit: i32| -> Result<Value, String> {
        Ok(build_report(
            &config,
            &boards,
            &rows(walk, exit)?,
            &context("runner-a"),
            Some(&baseline),
            true,
        ))
    };
    assert_eq!(gate(5.0, 0)?["gate"]["status"].as_str(), Some("pass"));
    let slower = gate(20.0, 0)?;
    assert_eq!(slower["gate"]["status"].as_str(), Some("fail"));
    assert!(
        gate_failure_message(&slower).contains("first_run.walk_secs"),
        "{}",
        gate_failure_message(&slower)
    );
    let failed = gate(5.0, 1)?;
    assert_eq!(failed["gate"]["status"].as_str(), Some("fail"));
    assert!(
        gate_failure_message(&failed).contains("first_run.failed_steps"),
        "{}",
        gate_failure_message(&failed)
    );
    Ok(())
}

#[test]
fn the_nightly_row_receipt_gates_a_slower_install() -> Result<(), String> {
    // The nightly lane ingests first-run-rows.jsonl. The summary-receipt
    // test already gates a slower install; this one uses the row converter
    // the lane actually reads. Slack is max(baseline * regression_pct/100,
    // regression_floor) from the committed first_run.install_seconds row.
    let config = parse_config(include_str!(
        "../../../../benchmarks/dx_scoreboard/scoreboards.toml"
    ))?;
    let install = config
        .metric
        .iter()
        .find(|metric| metric.id == "first_run.install_seconds")
        .ok_or("first_run.install_seconds missing from scoreboards.toml")?;
    if install.regression_additive {
        return Err(
            "first_run.install_seconds uses additive slack; this test derives max(pct, floor)"
                .to_string(),
        );
    }
    if !install.runner_dependent {
        return Err("first_run.install_seconds must be runner_dependent".to_string());
    }
    let pct = install.regression_pct;
    let floor = install.regression_floor;
    // The row converter also emits time_to_first_useful_result_s, which moves
    // with install duration. Gate only the parsed install metric so a larger
    // install slack cannot fail the other row.
    let mut gate_config = config.clone();
    gate_config
        .metric
        .retain(|metric| metric.id == "first_run.install_seconds");
    let boards = vec!["first_run".to_string()];
    let rows = |install_secs: f64| -> Result<Vec<Sample>, String> {
        let text = [
            format!(r#"{{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"_setup","step":"install_published","metric":"secs","value":{install_secs},"budget":null,"better":"lower"}}"#),
            r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"_setup","step":"install_published","metric":"exit","value":0,"budget":0,"better":"equal"}"#.to_string(),
            r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"check","metric":"secs","value":5.0,"budget":60,"better":"lower"}"#.to_string(),
            r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"check","metric":"exit","value":0,"budget":0,"better":"equal"}"#.to_string(),
        ]
        .join("\n");
        parse_ingest(&parse_ingest_text(&text)?, &config)
    };
    let baseline_samples = rows(40.0)?;
    let baseline_secs = baseline_samples
        .iter()
        .find(|sample| sample.metric == "first_run.install_seconds")
        .and_then(|sample| match sample.outcome {
            SampleOutcome::Value(value) => Some(value),
            _ => None,
        })
        .ok_or("first-run rows did not yield a completed install_seconds sample")?;
    let slack = (baseline_secs * pct / 100.0).max(floor);
    if slack < 1.0 {
        return Err(
            "first_run.install_seconds slack is under 1 s; cannot place \
             just-inside/just-outside samples"
                .to_string(),
        );
    }
    // Stay 1 s off the allowed worsening so an exact-boundary sample cannot
    // fail from floating-point rounding of pct * baseline.
    let inside = baseline_secs + slack - 1.0;
    let outside = baseline_secs + slack + 1.0;
    let baseline = build_report(
        &gate_config,
        &boards,
        &baseline_samples,
        &context("runner-a"),
        None,
        false,
    );
    let gate = |secs: f64, runner: &str| -> Result<Value, String> {
        Ok(build_report(
            &gate_config,
            &boards,
            &rows(secs)?,
            &context(runner),
            Some(&baseline),
            true,
        ))
    };
    assert_eq!(
        gate(inside, "runner-a")?["gate"]["status"].as_str(),
        Some("pass")
    );
    let slower = gate(outside, "runner-a")?;
    assert_eq!(slower["gate"]["status"].as_str(), Some("fail"));
    assert!(
        gate_failure_message(&slower).contains("first_run.install_seconds"),
        "{}",
        gate_failure_message(&slower)
    );
    // A different runner class is never compared for a wall-time metric.
    assert_eq!(
        gate(outside, "runner-b")?["gate"]["status"].as_str(),
        Some("pass_with_gaps")
    );
    Ok(())
}

#[test]
fn first_run_rows_map_to_gates_and_list_verdicts() {
    let text = [
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"_setup","step":"install_published","metric":"secs","value":40.0,"budget":null,"better":"lower"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"_setup","step":"install_published","metric":"exit","value":0,"budget":0,"better":"equal"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"doctor","metric":"secs","value":0.5,"budget":5,"better":"lower"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"doctor","metric":"exit","value":0,"budget":0,"better":"equal"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"check","metric":"secs","value":12.0,"budget":10,"better":"lower"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"check","metric":"exit","value":0,"budget":0,"better":"equal"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"check","metric":"verdict","value":"infection_unknown","budget":null,"better":"review_on_change"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"check","metric":"verdict_reading","value":"unresolved","budget":null,"better":"review_on_change"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"pilot","metric":"secs","value":1.0,"budget":30,"better":"lower"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"pilot","metric":"exit","value":2,"budget":0,"better":"equal"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"init_ci","metric":"workflow_lines","value":2374,"budget":1500,"better":"lower"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"init_ci","metric":"friction_count","value":2,"budget":0,"better":"lower"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"init_ci","metric":"exit","value":0,"budget":0,"better":"equal"}"#,
    ]
    .join("\n");
    let value = parse_ingest_text(&text).unwrap_or_default();
    let converted = first_run_rows_to_input(&value).unwrap_or_default();
    let get = |id: &str| -> Vec<Value> {
        converted["metrics"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| row["id"].as_str() == Some(id))
            .cloned()
            .collect()
    };
    assert_eq!(get("first_run.failed_steps")[0]["value"], json!(1));
    // Only the slow `check` step is over its time budget; the 2374-line
    // workflow is counted on its own metric.
    assert_eq!(get("first_run.over_budget_steps")[0]["value"], json!(1));
    assert_eq!(
        get("first_run.over_budget_steps")[0]["evidence"],
        json!("step-occurrences-v1: a/check secs 12 > 10")
    );
    assert_eq!(get("first_run.over_budget_workflows")[0]["value"], json!(1));
    assert_eq!(
        get("first_run.over_budget_workflows")[0]["evidence"],
        json!("a/init_ci workflow_lines 2374 > 1500")
    );
    assert_eq!(get("first_run.friction_events")[0]["value"], json!(2.0));
    assert_eq!(get("first_run.unknown_verdicts")[0]["value"], json!(1));
    assert_eq!(
        get("first_run.unknown_verdicts")[0]["evidence"],
        json!("verdicts: a=infection_unknown")
    );
    assert_eq!(get("first_run.decisive_verdicts")[0]["value"], json!(0));
    assert_eq!(
        get("first_run.decisive_verdicts")[0]["evidence"],
        json!("readings: a=unresolved")
    );
    // One case with steps and no reading row is an incomplete sample, and a
    // file with no readings at all publishes no count.
    let cut_off = [
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"check","metric":"secs","value":1.0,"budget":10,"better":"lower"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"check","metric":"exit","value":0,"budget":0,"better":"equal"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"check","metric":"verdict_reading","value":"agrees with the tests","budget":null,"better":"review_on_change"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"b","step":"check","metric":"secs","value":1.0,"budget":10,"better":"lower"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"b","step":"check","metric":"exit","value":0,"budget":0,"better":"equal"}"#,
    ];
    let partial = parse_ingest_text(&cut_off.join("\n")).unwrap_or_default();
    let partial = first_run_rows_to_input(&partial).unwrap_or_default();
    let count = partial["metrics"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["id"].as_str() == Some("first_run.decisive_verdicts"))
        .cloned()
        .unwrap_or_default();
    assert_eq!(count["value"], json!(1));
    assert_eq!(count["completed"], json!(false));
    let none = parse_ingest_text(&[cut_off[0], cut_off[1]].join("\n")).unwrap_or_default();
    let none = first_run_rows_to_input(&none).unwrap_or_default();
    assert!(
        !none["metrics"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|row| row["id"].as_str() == Some("first_run.decisive_verdicts"))
    );
    assert_eq!(get("first_run.walk_secs")[0]["value"], json!(13.5));
    // install 40 + doctor 0.5 + check 12 = first useful result at 52.5 s
    let first = &get("first_run.time_to_first_useful_result_s")[0];
    assert_eq!(first["value"], json!(52.5));
    assert_eq!(first["completed"], json!(true));
    // The install alone is its own row, so a slower compile regresses it even
    // when the walk after it stays fast.
    let install = &get("first_run.install_seconds")[0];
    assert_eq!(install["value"], json!(40.0));
    assert_eq!(install["completed"], json!(true));
    assert!(
        parse_ingest_text("{\"schema\":\"other\"}\nnot json")
            .is_err_and(|err| err.contains("line 1"))
    );
}

#[test]
fn first_run_rows_count_a_dual_budget_breach_once_per_step_occurrence() {
    // Rows exactly as `scoreboard_rows` exports them for one `check` step
    // whose receipt `budget_breaches` carries both a secs and a
    // stdout_lines breach: ingestion must agree with the public-proof
    // renderer (one step occurrence), not count breached metric rows.
    let text = [
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"check","metric":"secs","value":12.0,"budget":10,"better":"lower"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"check","metric":"exit","value":0,"budget":0,"better":"equal"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"check","metric":"stdout_lines","value":61,"budget":60,"better":"lower"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"check","metric":"friction_count","value":2,"budget":0,"better":"lower"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"init_ci","metric":"secs","value":0.1,"budget":30,"better":"lower"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"init_ci","metric":"exit","value":0,"budget":0,"better":"equal"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"init_ci","metric":"workflow_lines","value":2374,"budget":1500,"better":"lower"}"#,
    ]
    .join("\n");
    let value = parse_ingest_text(&text).unwrap_or_default();
    let converted = first_run_rows_to_input(&value).unwrap_or_default();
    let get = |id: &str| -> Vec<Value> {
        converted["metrics"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| row["id"].as_str() == Some(id))
            .cloned()
            .collect()
    };
    assert_eq!(get("first_run.over_budget_steps")[0]["value"], json!(1));
    // Both evidence entries stay attached to the single counted occurrence.
    assert_eq!(
        get("first_run.over_budget_steps")[0]["evidence"],
        json!("step-occurrences-v1: a/check secs 12 > 10, a/check stdout_lines 61 > 60")
    );
    // Workflow size stays on its own metric.
    assert_eq!(get("first_run.over_budget_workflows")[0]["value"], json!(1));
}

#[test]
fn first_run_rows_count_repeated_step_occurrences_separately() {
    let row = |metric: &str, value: &str, budget: &str| {
        format!(
            r#"{{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"check","metric":"{metric}","value":{value},"budget":{budget},"better":"lower"}}"#
        )
    };
    // Two occurrences of `check`, each breaching both budgets: 2, not 4.
    let dual_twice = [
        row("secs", "12.0", "10"),
        row("exit", "0", "0"),
        row("stdout_lines", "61", "60"),
        row("secs", "13.0", "10"),
        row("exit", "0", "0"),
        row("stdout_lines", "62", "60"),
    ]
    .join("\n");
    let converted = first_run_rows_to_input(&parse_ingest_text(&dual_twice).unwrap_or_default())
        .unwrap_or_default();
    let steps_row = converted["metrics"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["id"].as_str() == Some("first_run.over_budget_steps"))
        .cloned()
        .unwrap_or_default();
    assert_eq!(steps_row["value"], json!(2));
    assert_eq!(
        steps_row["evidence"],
        json!(
            "step-occurrences-v1: a/check secs 12 > 10, a/check stdout_lines 61 > 60, a/check secs 13 > 10, a/check stdout_lines 62 > 60"
        )
    );
    // First occurrence breaches only stdout, second only secs: the
    // non-breaching rows still separate the occurrences, so this is 2.
    let split = [
        row("secs", "5.0", "10"),
        row("exit", "0", "0"),
        row("stdout_lines", "61", "60"),
        row("secs", "12.0", "10"),
        row("exit", "0", "0"),
        row("stdout_lines", "10", "60"),
    ]
    .join("\n");
    let converted =
        first_run_rows_to_input(&parse_ingest_text(&split).unwrap_or_default()).unwrap_or_default();
    let steps_row = converted["metrics"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["id"].as_str() == Some("first_run.over_budget_steps"))
        .cloned()
        .unwrap_or_default();
    assert_eq!(steps_row["value"], json!(2));
}

#[test]
fn first_run_rows_single_budget_and_missing_rows_have_no_phantom_count() {
    let text = [
        // Null budgets: measured, but nothing can breach.
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"doctor","metric":"secs","value":99.0,"budget":null,"better":"lower"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"doctor","metric":"exit","value":0,"budget":0,"better":"equal"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"doctor","metric":"stdout_lines","value":999,"budget":null,"better":"lower"}"#,
        // One budget breached, the other row missing entirely: counts 1.
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"check","metric":"secs","value":12.0,"budget":10,"better":"lower"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"check","metric":"exit","value":0,"budget":0,"better":"equal"}"#,
        // Under budget with no stdout row: no phantom occurrence.
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"pilot","metric":"secs","value":1.0,"budget":30,"better":"lower"}"#,
        r#"{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"pilot","metric":"exit","value":0,"budget":0,"better":"equal"}"#,
    ]
    .join("\n");
    let value = parse_ingest_text(&text).unwrap_or_default();
    let converted = first_run_rows_to_input(&value).unwrap_or_default();
    let steps_row = converted["metrics"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["id"].as_str() == Some("first_run.over_budget_steps"))
        .cloned()
        .unwrap_or_default();
    assert_eq!(steps_row["value"], json!(1));
    assert_eq!(
        steps_row["evidence"],
        json!("step-occurrences-v1: a/check secs 12 > 10")
    );
}

#[test]
fn first_run_rows_missing_first_stdout_row_does_not_merge_occurrences() {
    let row = |metric: &str, value: &str, budget: &str| {
        format!(
            r#"{{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"a","step":"check","metric":"{metric}","value":{value},"budget":{budget},"better":"lower"}}"#
        )
    };
    // First occurrence breaches only secs and has no stdout_lines row;
    // second breaches only stdout. The second occurrence's stdout row
    // belongs to the occurrence started by the second secs row, not to
    // the earliest occurrence that has not seen stdout yet: 2, not 1.
    let text = [
        row("secs", "12.0", "10"),
        row("exit", "0", "0"),
        row("secs", "5.0", "10"),
        row("exit", "0", "0"),
        row("stdout_lines", "61", "60"),
    ]
    .join("\n");
    let converted =
        first_run_rows_to_input(&parse_ingest_text(&text).unwrap_or_default()).unwrap_or_default();
    let steps_row = converted["metrics"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["id"].as_str() == Some("first_run.over_budget_steps"))
        .cloned()
        .unwrap_or_default();
    assert_eq!(steps_row["value"], json!(2));
    assert_eq!(
        steps_row["evidence"],
        json!("step-occurrences-v1: a/check secs 12 > 10, a/check stdout_lines 61 > 60")
    );
}

#[test]
fn first_run_over_budget_baseline_from_breached_row_grain_is_not_compared() -> Result<(), String> {
    let config = parse_config(
        r#"
schema_version = "ripr-dx-scoreboards-v1"

[[corpus]]
id = "serde"
url = "https://github.com/serde-rs/serde"
sha = "dd18663450ec3ee38e35e3a4ee141932614e662c"

[[metric]]
id = "first_run.over_budget_steps"
board = "first_run"
title = "First-run steps over budget"
unit = "steps"
direction = "lower_is_better"
target = 0
regression_pct = 0
regression_floor = 0
runner_dependent = false
source = "ingest:first-run"
"#,
    )?;
    let boards = vec!["first_run".to_string()];
    let with_detail = |value: f64, detail: &str| Sample {
        metric: "first_run.over_budget_steps".to_string(),
        repo: None,
        outcome: SampleOutcome::Value(value),
        detail: detail.to_string(),
    };
    // Pre-change baseline: one dual breach counted as 2 breached rows.
    // Current: two single-breach occurrences also count 2. Comparing
    // across grains would hide the added over-budget step.
    let old_baseline = build_report(
        &config,
        &boards,
        &[with_detail(
            2.0,
            "ingested from first-run: a/check secs 12 > 10, a/check stdout_lines 61 > 60",
        )],
        &context("r"),
        None,
        false,
    );
    let current = vec![with_detail(
        2.0,
        "ingested from first-run: step-occurrences-v1: a/check secs 12 > 10, a/pilot stdout_lines 61 > 60",
    )];
    let report = build_report(
        &config,
        &boards,
        &current,
        &context("r"),
        Some(&old_baseline),
        true,
    );
    let row = metric(&report, "first_run.over_budget_steps")?;
    assert_eq!(row["baseline"]["comparable"].as_bool(), Some(false));
    let reason = row["baseline"]["reason"].as_str().unwrap_or_default();
    assert!(reason.contains("step-occurrences-v1"), "{reason}");
    assert_eq!(report["gate"]["status"].as_str(), Some("pass_with_gaps"));
    assert!(
        report["gate"]["uncompared"]
            .as_array()
            .is_some_and(|items| items
                .iter()
                .any(|item| item["metric"] == "first_run.over_budget_steps")),
        "{}",
        report["gate"]
    );
    // A baseline recorded at the step-occurrence grain still compares,
    // and a rise past its zero margin still regresses.
    let new_baseline = build_report(
        &config,
        &boards,
        &[with_detail(
            1.0,
            "ingested from first-run: step-occurrences-v1: a/check secs 12 > 10",
        )],
        &context("r"),
        None,
        false,
    );
    let report = build_report(
        &config,
        &boards,
        &current,
        &context("r"),
        Some(&new_baseline),
        true,
    );
    let row = metric(&report, "first_run.over_budget_steps")?;
    assert_eq!(row["baseline"]["comparable"].as_bool(), Some(true));
    assert_eq!(row["baseline"]["regressed"].as_bool(), Some(true));
    Ok(())
}

#[test]
fn losing_completion_regresses_on_any_runner_class() -> Result<(), String> {
    let config = parse_config(MINIMAL)?;
    let base = vec![sample(
        "speed.warm_check_ms",
        Some("a"),
        SampleOutcome::Value(1000.0),
    )];
    let baseline = build_report(
        &config,
        &all_boards(),
        &base,
        &context("runner-a"),
        None,
        false,
    );
    // A check that now exits early looks faster than the baseline.
    let broken = vec![sample(
        "speed.warm_check_ms",
        Some("a"),
        SampleOutcome::Incomplete(50.0),
    )];
    for runner in ["runner-a", "runner-b"] {
        let report = build_report(
            &config,
            &all_boards(),
            &broken,
            &context(runner),
            Some(&baseline),
            true,
        );
        assert_eq!(report["gate"]["status"].as_str(), Some("fail"), "{runner}");
    }
    Ok(())
}

#[test]
fn losing_completion_is_judged_per_repo() -> Result<(), String> {
    let config = parse_config(MINIMAL)?;
    // Repo `a` was already incomplete in the baseline; `b` completed.
    let base = vec![
        sample(
            "speed.warm_check_ms",
            Some("a"),
            SampleOutcome::Incomplete(50.0),
        ),
        sample(
            "speed.warm_check_ms",
            Some("b"),
            SampleOutcome::Value(1000.0),
        ),
    ];
    let baseline = build_report(
        &config,
        &all_boards(),
        &base,
        &pinned_context("runner-a", &["a", "b"]),
        None,
        false,
    );
    let current = vec![
        sample(
            "speed.warm_check_ms",
            Some("a"),
            SampleOutcome::Incomplete(50.0),
        ),
        sample(
            "speed.warm_check_ms",
            Some("b"),
            SampleOutcome::Incomplete(40.0),
        ),
    ];
    for runner in ["runner-a", "runner-b"] {
        let report = build_report(
            &config,
            &all_boards(),
            &current,
            &pinned_context(runner, &["a", "b"]),
            Some(&baseline),
            true,
        );
        assert_eq!(report["gate"]["status"].as_str(), Some("fail"), "{runner}");
        let repos = report["gate"]["regressions"][0]["regressed_repos"]
            .as_array()
            .ok_or("regressed_repos missing")?;
        assert_eq!(repos.len(), 1, "{runner}");
        assert_eq!(repos[0]["repo"], json!("b"), "{runner}");
        assert!(gate_failure_message(&report).contains("b: did not complete"));
    }
    Ok(())
}

#[test]
fn a_repo_new_to_the_corpus_is_listed_not_gated_unless_it_stops_short() -> Result<(), String> {
    let config = parse_config(MINIMAL)?;
    let base = vec![sample(
        "speed.warm_check_ms",
        Some("a"),
        SampleOutcome::Value(1000.0),
    )];
    let baseline = build_report(
        &config,
        &all_boards(),
        &base,
        &pinned_context("r", &["a"]),
        None,
        false,
    );
    let run = |new: SampleOutcome| {
        let current = vec![
            sample(
                "speed.warm_check_ms",
                Some("a"),
                SampleOutcome::Value(1000.0),
            ),
            sample("speed.warm_check_ms", Some("c"), new),
        ];
        build_report(
            &config,
            &all_boards(),
            &current,
            &pinned_context("r", &["a", "c"]),
            Some(&baseline),
            true,
        )
    };
    // A heavier new repository is slower than the old worst but regressed nothing.
    let slower = run(SampleOutcome::Value(9000.0));
    assert_eq!(slower["gate"]["status"].as_str(), Some("pass_with_gaps"));
    let row = slower["metrics"]
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r["id"] == "speed.warm_check_ms"))
        .ok_or("warm check row missing")?;
    assert_eq!(row["baseline"]["new_repos"], json!(["c"]));
    assert_eq!(row["baseline"]["delta"], json!(0.0));
    assert!(render_markdown(&slower).contains("not in baseline: c"));
    // A new repository that stops short still fails, and says why.
    let broken = run(SampleOutcome::Incomplete(40.0));
    assert_eq!(broken["gate"]["status"].as_str(), Some("fail"));
    assert!(gate_failure_message(&broken).contains("c: new in this run and did not complete"));
    Ok(())
}

#[test]
fn gate_lists_baseline_metrics_it_could_not_compare() -> Result<(), String> {
    let config = parse_config(MINIMAL)?;
    let base = vec![
        sample("ci.workflow_lines", None, SampleOutcome::Value(100.0)),
        sample(
            "speed.warm_check_ms",
            Some("a"),
            SampleOutcome::Value(1000.0),
        ),
    ];
    let baseline = build_report(&config, &all_boards(), &base, &context("r"), None, false);
    let current = vec![sample(
        "ci.workflow_lines",
        None,
        SampleOutcome::Value(100.0),
    )];
    let report = build_report(
        &config,
        &all_boards(),
        &current,
        &context("r"),
        Some(&baseline),
        true,
    );
    assert_eq!(report["gate"]["status"].as_str(), Some("pass_with_gaps"));
    let uncompared = report["gate"]["uncompared"]
        .as_array()
        .ok_or("uncompared list missing")?;
    assert!(
        uncompared
            .iter()
            .any(|item| item["metric"] == "speed.warm_check_ms")
    );
    assert!(render_markdown(&report).contains("Not compared with the baseline"));
    Ok(())
}

#[test]
fn manifest_corpus_entries_must_pin_full_shas_and_unique_ids() {
    let entry = |id: &str, sha: &str| CorpusEntry {
        id: id.to_string(),
        url: "u".to_string(),
        sha: sha.to_string(),
        base_sha: None,
        note: String::new(),
        heavy: false,
        language: None,
        ceilings: BTreeMap::new(),
        expected_partial: None,
        size_tier: None,
        memory_ratchet: None,
    };
    let full = "9d3410e3f4e38f9ea1a798e7ae9fab71577ab31b";
    assert_eq!(validate_corpus(&[entry("a", full)]), Ok(()));
    assert!(validate_corpus(&[entry("a", "main")]).is_err_and(|e| e.contains("40-character")));
    assert!(
        validate_corpus(&[entry("a", full), entry("a", full)])
            .is_err_and(|e| e.contains("duplicate"))
    );
}

#[test]
fn archive_install_rows_do_not_become_the_source_install_metric() -> Result<(), String> {
    let row = |case: &str, step: &str, metric: &str, value: &str| {
        format!(
            r#"{{"schema":"first_run_row.v1","ripr":"ripr 0.10.0","case":"{case}","step":"{step}","metric":"{metric}","value":{value},"budget":null,"better":"lower"}}"#
        )
    };
    let text = [
        row("_setup", "install_archive", "secs", "1.5"),
        row("_setup", "install_archive", "exit", "0"),
        row("semver", "check", "secs", "0.5"),
        row("semver", "check", "exit", "0"),
    ]
    .join("\n");
    let input = first_run_rows_to_input(&parse_ingest_text(&text)?)?;
    let ids: Vec<&str> = input["metrics"]
        .as_array()
        .map(|metrics| metrics.iter().filter_map(|m| m["id"].as_str()).collect())
        .unwrap_or_default();
    assert!(!ids.contains(&"first_run.install_seconds"), "{ids:?}");
    assert!(
        !ids.contains(&"first_run.time_to_first_useful_result_s"),
        "{ids:?}"
    );
    assert!(ids.contains(&"first_run.walk_secs"), "{ids:?}");
    Ok(())
}

#[test]
fn first_run_rows_fail_closed_on_malformed_or_cut_off_input() {
    let row = |body: &str| format!(r#"{{"schema":"first_run_row.v1",{body}}}"#);
    let convert =
        |text: String| parse_ingest_text(&text).and_then(|value| first_run_rows_to_input(&value));
    // A bare row and a non-numeric exit reject the file instead of counting 0.
    assert!(convert(row(r#""ripr":"r""#)).is_err_and(|e| e.contains("non-empty `case`")));
    assert!(
        convert(row(
            r#""case":"a","step":"check","metric":"exit","value":"2""#
        ))
        .is_err_and(|e| e.contains("value must be a number"))
    );
    // Only setup rows: nothing was walked.
    assert!(
        convert(row(
            r#""case":"_setup","step":"fetch","metric":"exit","value":0"#
        ))
        .is_err_and(|e| e.contains("no case rows"))
    );
    // A failed install writes only setup rows; its timing still lands as an
    // incomplete install sample, and no per-case metric appears.
    let failed_install_text = [
        row(
            r#""ripr":"r","case":"_setup","step":"install_published","metric":"secs","value":20.0"#,
        ),
        row(r#""ripr":"r","case":"_setup","step":"install_published","metric":"exit","value":101"#),
    ]
    .join("\n");
    let install_rows = convert(failed_install_text.clone()).map(|input| {
        input["metrics"]
            .as_array()
            .map(|rows| {
                rows.iter()
                    .filter(|r| r["id"].as_str() == Some("first_run.install_seconds"))
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    });
    let measured_nothing = convert(failed_install_text.clone()).map(|input| {
        input["metrics"].as_array().is_some_and(|rows| {
            rows.iter().all(|r| {
                !matches!(
                    r["id"].as_str(),
                    Some("first_run.friction_events" | "first_run.unknown_verdicts")
                )
            })
        })
    });
    assert_eq!(measured_nothing, Ok(true));
    assert!(install_rows.is_ok_and(|rows| rows.len() == 1
        && rows[0]["value"] == json!(20.0)
        && rows[0]["completed"] == json!(false)));
    // A step cut off before its exit row counts as failed.
    let cut = [
        row(r#""case":"a","step":"check","metric":"exit","value":0"#),
        row(r#""case":"a","step":"pilot","metric":"secs","value":3.0"#),
    ]
    .join("\n");
    let failed = convert(cut).map(|input| {
        input["metrics"]
            .as_array()
            .and_then(|rows| {
                rows.iter()
                    .find(|r| r["id"] == "first_run.failed_steps")
                    .cloned()
            })
            .unwrap_or_default()
    });
    assert!(failed.is_ok_and(
        |row| row["value"] == json!(1) && row["evidence"] == json!("a/pilot no exit recorded")
    ));
}

#[test]
fn first_useful_result_stops_at_the_first_check_that_exits_zero() -> Result<(), String> {
    let row = |body: &str| format!(r#"{{"schema":"first_run_row.v1",{body}}}"#);
    // Summary rows first, as the walk's export writes them.
    let text = [
        row(r#""case":"a","step":"check","metric":"verdict","value":"infection_unknown""#),
        row(r#""case":"a","step":"init_ci","metric":"workflow_lines","value":1154,"budget":1500"#),
        row(r#""case":"_setup","step":"install","metric":"secs","value":10.0"#),
        row(r#""case":"_setup","step":"install","metric":"exit","value":0"#),
        row(r#""case":"a","step":"check","metric":"secs","value":1.0"#),
        row(r#""case":"a","step":"check","metric":"exit","value":1"#),
        row(r#""case":"a","step":"fix","metric":"secs","value":2.0"#),
        row(r#""case":"a","step":"fix","metric":"exit","value":0"#),
        row(r#""case":"a","step":"check","metric":"secs","value":4.0"#),
        row(r#""case":"a","step":"check","metric":"exit","value":0"#),
    ]
    .join("\n");
    let input = first_run_rows_to_input(&parse_ingest_text(&text)?)?;
    let first = input["metrics"]
        .as_array()
        .and_then(|rows| {
            rows.iter()
                .find(|r| r["id"] == "first_run.time_to_first_useful_result_s")
        })
        .ok_or("time to first useful result missing")?;
    assert_eq!(first["value"], json!(17.0));
    assert_eq!(first["completed"], json!(true));
    Ok(())
}

#[test]
fn repeated_step_rows_pair_in_order_when_exits_come_last() -> Result<(), String> {
    let row = |body: &str| format!(r#"{{"schema":"first_run_row.v1",{body}}}"#);
    // Both timings of a repeated `check` arrive before both exits.
    let text = [
        row(r#""case":"_setup","step":"install","metric":"secs","value":10.0"#),
        row(r#""case":"_setup","step":"install","metric":"exit","value":0"#),
        row(r#""case":"a","step":"check","metric":"secs","value":1.0"#),
        row(r#""case":"a","step":"check","metric":"secs","value":4.0"#),
        row(r#""case":"a","step":"check","metric":"exit","value":1"#),
        row(r#""case":"a","step":"check","metric":"exit","value":0"#),
    ]
    .join("\n");
    let input = first_run_rows_to_input(&parse_ingest_text(&text)?)?;
    let get = |id: &str| {
        input["metrics"]
            .as_array()
            .and_then(|rows| rows.iter().find(|r| r["id"] == id).cloned())
            .unwrap_or_default()
    };
    // Only the first run exited nonzero; neither run is left without an exit.
    assert_eq!(get("first_run.failed_steps")["value"], json!(1));
    assert_eq!(
        get("first_run.failed_steps")["evidence"],
        json!("a/check exit 1")
    );
    assert_eq!(
        get("first_run.time_to_first_useful_result_s")["value"],
        json!(15.0)
    );
    Ok(())
}

#[test]
fn gate_compares_every_repository_not_just_the_worst() -> Result<(), String> {
    let config = parse_config(MINIMAL)?;
    let samples = |a: f64, b: f64| {
        vec![
            sample("speed.warm_check_ms", Some("a"), SampleOutcome::Value(a)),
            sample("speed.warm_check_ms", Some("b"), SampleOutcome::Value(b)),
        ]
    };
    let baseline = build_report(
        &config,
        &all_boards(),
        &samples(4000.0, 100.0),
        &pinned_context("r", &["a", "b"]),
        None,
        false,
    );
    // The worst repository is unchanged; `b` grew 30x.
    let report = build_report(
        &config,
        &all_boards(),
        &samples(4000.0, 3000.0),
        &pinned_context("r", &["a", "b"]),
        Some(&baseline),
        true,
    );
    assert_eq!(report["gate"]["status"].as_str(), Some("fail"));
    let repos = &metric(&report, "speed.warm_check_ms")?["baseline"]["regressed_repos"];
    assert_eq!(repos[0]["repo"], json!("b"));
    let entry = &report["gate"]["regressions"][0];
    assert!(entry.get("current").is_none());
    let detail = "b: baseline 100.0 -> current 3000.0 (allowed worsening 500.0)";
    assert!(gate_failure_message(&report).contains(detail));
    assert!(render_markdown(&report).contains(detail));
    Ok(())
}

#[test]
fn additive_margin_allows_pct_plus_floor() -> Result<(), String> {
    let mut config = parse_config(MINIMAL)?;
    let def = config
        .metric
        .iter_mut()
        .find(|m| m.id == "speed.warm_check_ms")
        .ok_or("metric missing")?;
    def.regression_pct = 50.0;
    def.regression_floor = 0.5;
    def.regression_additive = true;
    // 1.5x plus 0.5 of a 2.0 baseline is 3.5.
    assert!(allowed_worsening(def, 2.0) > 1.49 && allowed_worsening(def, 2.0) < 1.51);
    def.regression_additive = false;
    assert!(allowed_worsening(def, 2.0) > 0.99 && allowed_worsening(def, 2.0) < 1.01);
    Ok(())
}

#[test]
fn baseline_must_be_a_scoreboard_report() {
    assert!(check_baseline(json!({"metrics": []})).is_err_and(|e| e.contains("schema_version")));
    assert!(
        check_baseline(json!({"schema_version": "ripr-dx-scoreboard-v1"}))
            .is_err_and(|e| e.contains("metrics"))
    );
}

#[test]
fn malformed_mutation_and_generic_receipts_are_rejected() {
    assert!(
        mutation_spot_check_to_input(&json!({"repos": []}))
            .is_err_and(|e| e.contains("scored_families"))
    );
    let receipt = json!({
        "scored_families": {
            "claims_discriminator": {"agreement_rate": 1.0, "mutants_scored": 1},
            "claims_no_discriminator": {"agreement_rate": 0.5, "mutants_scored": 1},
        },
        "repos": [{"name": "a", "revision": "abc", "mutant_set_sha256": "aa", "cargo_mutants_args": null,
                   "pairings": {"seam_precise": 5}, "calibration_metrics": {"mutants_total": 9}}],
    });
    // A v1-shaped repo row must not fall back to its `seam_precise` count.
    assert!(
        mutation_spot_check_to_input(&receipt)
            .is_err_and(|e| e.contains("pairings.canonical_precise"))
    );
    let mut receipt = receipt;
    receipt["repos"][0]["pairings"] = json!({"canonical_precise": 5, "records_total": 8});
    assert!(
        mutation_spot_check_to_input(&receipt)
            .is_err_and(|e| e.contains("calibration_metrics.mutants_total differs"))
    );
    receipt["repos"][0]["pairings"]["records_total"] = json!(9);
    // A rate that cannot name the repositories it pooled is not ingested.
    for (field, bad) in [
        ("name", json!("")),
        ("revision", json!("")),
        ("mutant_set_sha256", Value::Null),
        ("cargo_mutants_args", json!("--re=a")),
        ("cargo_mutants_args", json!([1])),
    ] {
        let mut anonymous = receipt.clone();
        anonymous["repos"][0][field] = bad;
        assert!(
            mutation_spot_check_to_input(&anonymous)
                .is_err_and(|e| e.contains("needs a name, revision, mutant_set_sha256")),
            "{field}"
        );
    }
    assert!(mutation_spot_check_to_input(&receipt).is_ok_and(|input| {
        input["metrics"]
            .as_array()
            .is_some_and(|rows| rows.len() == 3)
    }));
    assert!(
        first_run_to_input(&json!({"schema_version": "first_run.v1", "cases": []}))
            .is_err_and(|e| e.contains("non-empty"))
    );
}

#[test]
fn hostile_repo_counts_come_from_the_libtest_summary() {
    let ok = "running 15 tests\n...\ntest result: ok. 15 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 9.1s\n";
    assert_eq!(parse_test_result(ok), Some((15, 0)));
    let bad = "test result: FAILED. 13 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out\n";
    assert_eq!(parse_test_result(bad), Some((13, 2)));
    // A build failure prints no summary: not "zero failures".
    assert_eq!(parse_test_result("error[E0061]: oops\n"), None);
}

#[test]
fn a_step_without_a_duration_leaves_the_walk_incomplete() -> Result<(), String> {
    let row = |body: &str| format!(r#"{{"schema":"first_run_row.v1",{body}}}"#);
    let text = [
        row(r#""case":"_setup","step":"install","metric":"secs","value":10.0"#),
        row(r#""case":"_setup","step":"install","metric":"exit","value":0"#),
        row(r#""case":"a","step":"doctor","metric":"secs","value":1.0"#),
        row(r#""case":"a","step":"doctor","metric":"exit","value":0"#),
        // `check` exited 0 but its secs row was lost.
        row(r#""case":"a","step":"check","metric":"exit","value":0"#),
    ]
    .join("\n");
    let input = first_run_rows_to_input(&parse_ingest_text(&text)?)?;
    let get = |id: &str| {
        input["metrics"]
            .as_array()
            .and_then(|rows| rows.iter().find(|r| r["id"] == id).cloned())
            .unwrap_or_default()
    };
    assert_eq!(get("first_run.walk_secs")["completed"], json!(false));
    assert_eq!(
        get("first_run.walk_secs")["evidence"],
        json!("no secs row for: check")
    );
    assert_eq!(
        get("first_run.time_to_first_useful_result_s")["completed"],
        json!(false)
    );
    Ok(())
}

#[test]
fn a_baseline_repo_missing_from_the_run_is_listed_not_passed() -> Result<(), String> {
    let config = parse_config(MINIMAL)?;
    let base = vec![
        sample(
            "speed.warm_check_ms",
            Some("a"),
            SampleOutcome::Value(1000.0),
        ),
        sample(
            "speed.warm_check_ms",
            Some("b"),
            SampleOutcome::Value(1000.0),
        ),
    ];
    let baseline = build_report(
        &config,
        &all_boards(),
        &base,
        &pinned_context("r", &["a", "b"]),
        None,
        false,
    );
    let current = vec![sample(
        "speed.warm_check_ms",
        Some("a"),
        SampleOutcome::Value(1000.0),
    )];
    let report = build_report(
        &config,
        &all_boards(),
        &current,
        &pinned_context("r", &["a"]),
        Some(&baseline),
        true,
    );
    let uncompared = report["gate"]["uncompared"]
        .as_array()
        .ok_or("uncompared list missing")?;
    assert!(uncompared.iter().any(|item| {
        item["metric"] == "speed.warm_check_ms"
            && item["reason"]
                .as_str()
                .is_some_and(|reason| reason.ends_with("not measured this run: b"))
    }));
    Ok(())
}

fn measured(timed_out: bool, peak_rss_bytes: Option<u64>) -> MeasuredOutput {
    MeasuredOutput {
        output: TimedOutput {
            status: None,
            stdout: String::new(),
            stderr: String::new(),
            duration: std::time::Duration::from_millis(5),
            timed_out,
        },
        peak_rss_bytes,
    }
}

#[test]
fn the_peak_of_an_incomplete_run_is_not_a_value() {
    let sample = |metric: &str, outcome: SampleOutcome, detail: String| Sample {
        metric: metric.to_string(),
        repo: Some(SampleRepo::named("r")),
        outcome,
        detail,
    };
    let run = measured(false, Some(64 * 1024 * 1024));
    let done = rss_sample(&sample, "speed.warm_check_peak_rss_mb", &run, true);
    assert!(matches!(done.outcome, SampleOutcome::Value(mb) if (mb - 64.0).abs() < 1e-9));
    let cut = rss_sample(&sample, "speed.warm_check_peak_rss_mb", &run, false);
    assert!(matches!(cut.outcome, SampleOutcome::Incomplete(mb) if (mb - 64.0).abs() < 1e-9));
    assert!(cut.detail.contains("did not complete"));
}

#[test]
fn contradictions_from_one_source_are_incomplete() {
    let (outcome, detail) = contradiction_outcome(Some((0, Vec::new())), &["warm check JSON"]);
    assert!(matches!(outcome, SampleOutcome::Incomplete(n) if n.abs() < 1e-9));
    assert_eq!(detail, "not scanned: warm check JSON");
    let (outcome, _) = contradiction_outcome(Some((2, vec!["x".to_string()])), &[]);
    assert!(matches!(outcome, SampleOutcome::Value(n) if (n - 2.0).abs() < 1e-9));
}

#[test]
fn missing_pilot_exposure_is_a_trust_gate_completion_loss() -> Result<(), String> {
    let id = "trust.self_contradictions";
    let repo = "fixture";
    let config = load_config(&committed_config())?;
    let boards = vec!["trust".to_string()];
    let context = pinned_context("r", &[repo]);
    let make_sample = |contradictions, missing_sources| {
        let (outcome, detail) = contradiction_outcome(contradictions, missing_sources);
        Sample {
            detail,
            ..sample(id, Some(repo), outcome)
        }
    };

    let pilot = json!({"seams": [{"evidence": {"reach": "yes"}, "related_tests_total": 1}]});
    let (pilot_count, pilot_examples) = repo_exposure_contradictions(&pilot);
    let (warm_count, _) = check_contradictions(&json!({"findings": []}))?;
    let complete = make_sample(Some((pilot_count + warm_count, pilot_examples)), &[]);
    let baseline = build_report(&config, &boards, &[complete], &context, None, false);
    assert_eq!(
        metric(&baseline, id)?["samples"][0]["status"],
        "meets_target"
    );

    let missing = make_sample(None, &["pilot repo-exposure.json", "warm check JSON"]);
    let report = build_report(
        &config,
        &boards,
        &[missing],
        &context,
        Some(&baseline),
        true,
    );
    let row = metric(&report, id)?;
    assert_eq!(row["samples"][0]["status"], "incomplete");
    assert_eq!(
        row["samples"][0]["detail"],
        "not scanned: pilot repo-exposure.json, warm check JSON"
    );
    assert_eq!(report["gate"]["status"], "fail");
    assert_eq!(
        row["baseline"]["regressed_repos"],
        json!([{"repo": repo, "reason": "did not complete where the baseline did"}])
    );

    let skipped = make_sample(None, &[]);
    let report = build_report(
        &config,
        &boards,
        &[skipped],
        &context,
        Some(&baseline),
        true,
    );
    let row = metric(&report, id)?;
    assert_eq!(row["samples"][0]["status"], "not_measured");
    assert_eq!(report["gate"]["regressions"], json!([]));
    Ok(())
}

#[test]
fn a_hung_bad_input_probe_is_not_a_refusal() {
    assert_eq!(probe_result(&measured(true, None)), Probe::TimedOut);
    // No exit status and no timeout: ended by a signal, which is a refusal.
    assert_eq!(probe_result(&measured(false, None)), Probe::Refused);
}

#[cfg(unix)]
#[test]
fn a_symlinked_target_is_never_cleared() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("dx-linked-target-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let checkout = root.join("checkout");
    let outside = root.join("outside");
    std::fs::create_dir_all(&checkout).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&outside).map_err(|e| e.to_string())?;
    assert_eq!(linked_target(&checkout), None);
    std::fs::create_dir_all(checkout.join("target")).map_err(|e| e.to_string())?;
    assert_eq!(linked_target(&checkout), None);
    std::os::unix::fs::symlink(&outside, checkout.join("target/ripr"))
        .map_err(|e| e.to_string())?;
    let reason = linked_target(&checkout);
    // A symlinked `target` itself is refused too, not only `target/ripr`.
    let other = root.join("other");
    std::fs::create_dir_all(&other).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(&outside, other.join("target")).map_err(|e| e.to_string())?;
    let linked_parent = linked_target(&other);
    let _ = std::fs::remove_dir_all(&root);
    assert!(linked_parent.is_some());
    assert!(
        reason.is_some_and(|r| r.contains("refusing to clear") && r.contains("remove the link"))
    );
    Ok(())
}

fn smoke_receipt(rows: &[(&str, &str, u64)]) -> Value {
    json!({
        "schema_version": "ripr-rust-corpus-smoke-v1",
        "corpus_version": "2026-10-04.5",
        "tier": "fast",
        "repos": rows
            .iter()
            .map(|(id, status, ms)| {
                let mut row = json!({"id": id, "status": status, "duration_ms": ms});
                if *status == "not_fetched" {
                    row["reason"] = json!("missing checkout");
                } else {
                    row["findings"] = json!(2);
                }
                row
            })
            .collect::<Vec<_>>(),
    })
}

fn corpus_gate(base: &Value, current: &Value) -> Result<Value, String> {
    let config = load_config(&committed_config())?;
    let boards = vec!["corpus".to_string()];
    let base = parse_ingest(base, &config)?;
    let baseline = build_report(&config, &boards, &base, &context("r"), None, false);
    let current = parse_ingest(current, &config)?;
    Ok(build_report(
        &config,
        &boards,
        &current,
        &context("r"),
        Some(&baseline),
        true,
    ))
}

#[test]
fn a_corpus_repo_that_stops_analyzing_fails_the_gate() -> Result<(), String> {
    // `c` failed closed in the baseline too, so it is not a new failure.
    let base = smoke_receipt(&[
        ("a", "analyzed", 900),
        ("b", "analyzed", 1200),
        ("c", "diff_scope_oversized", 40),
    ]);
    let same = corpus_gate(&base, &base)?;
    assert_eq!(same["gate"]["status"].as_str(), Some("pass"));

    let current = smoke_receipt(&[
        ("a", "analyzed", 900),
        ("b", "timed_out", 600_000),
        ("c", "diff_scope_oversized", 40),
    ]);
    let report = corpus_gate(&base, &current)?;
    assert_eq!(report["gate"]["status"].as_str(), Some("fail"));
    let regressions = report["gate"]["regressions"]
        .as_array()
        .ok_or("regressions missing")?;
    assert!(
        regressions
            .iter()
            .any(|r| r["metric"] == "corpus.not_analyzed"),
        "{regressions:?}"
    );
    let text = regressions.iter().map(Value::to_string).collect::<String>();
    assert!(text.contains("\"b\""), "{text}");
    assert!(!text.contains("\"c\""), "{text}");
    Ok(())
}

#[test]
fn a_negative_ingested_value_is_refused() -> Result<(), String> {
    let config = load_config(&committed_config())?;
    let input = json!({
        "schema_version": INPUT_SCHEMA_VERSION,
        "source": "install",
        "metrics": [{"id": "ci.install_seconds", "value": -0.5}],
    });
    assert!(parse_ingest(&input, &config).is_err_and(|e| e.contains("negative")));
    let fine = json!({
        "schema_version": INPUT_SCHEMA_VERSION,
        "source": "install",
        "metrics": [{"id": "ci.install_seconds", "value": 0.97}],
    });
    assert_eq!(parse_ingest(&fine, &config)?.len(), 1);
    Ok(())
}

#[test]
fn an_unknown_ingested_metric_is_refused_with_where_to_declare_it() -> Result<(), String> {
    let config = load_config(&committed_config())?;
    let input = json!({
        "schema_version": INPUT_SCHEMA_VERSION,
        "source": "agent-as-user",
        "metrics": [{"id": "agent.not_declared", "value": 1}],
    });
    assert!(parse_ingest(&input, &config).is_err_and(|e| e.contains("scoreboards.toml")));
    // The agent-as-user stub-route counts are declared.
    let stub_route = json!({
        "schema_version": INPUT_SCHEMA_VERSION,
        "source": "agent-as-user",
        "metrics": [
            {"id": "agent.stub_calls", "value": 5},
            {"id": "agent.stub_calls_producing_stub", "value": 0},
        ],
    });
    assert_eq!(parse_ingest(&stub_route, &config)?.len(), 2);
    Ok(())
}

#[test]
fn a_review_only_count_that_moves_with_unchanged_evidence_is_listed() -> Result<(), String> {
    let config = load_config(&committed_config())?;
    let boards = vec!["agent".to_string()];
    let receipt = |calls: u64| {
        json!({
            "schema_version": INPUT_SCHEMA_VERSION,
            "source": "agent-as-user",
            "metrics": [{"id": "agent.stub_calls", "value": calls}],
        })
    };
    let base = parse_ingest(&receipt(5), &config)?;
    let baseline = build_report(&config, &boards, &base, &context("r"), None, false);
    let current = parse_ingest(&receipt(8), &config)?;
    let report = build_report(
        &config,
        &boards,
        &current,
        &context("r"),
        Some(&baseline),
        true,
    );
    assert_eq!(
        report["gate"]["status"].as_str(),
        Some("pass_with_gaps"),
        "{}",
        report["gate"]
    );
    let review = report["gate"]["review"].to_string();
    assert!(review.contains("agent.stub_calls"), "{review}");
    let rendered = render_markdown(&report);
    assert!(
        rendered.contains("`agent.stub_calls` changed: baseline [5.0] → current [8.0]"),
        "{rendered}"
    );
    Ok(())
}

#[test]
fn a_status_flip_is_listed_next_to_a_lost_completion() -> Result<(), String> {
    let base = smoke_receipt(&[("a", "analyzed", 900), ("b", "analyzed", 1200)]);
    let current = smoke_receipt(&[("a", "timed_out", 600_000), ("b", "not_fetched", 0)]);
    let report = corpus_gate(&base, &current)?;
    let regression = report["gate"]["regressions"]
        .as_array()
        .and_then(|all| all.iter().find(|r| r["metric"] == "corpus.not_analyzed"))
        .ok_or("corpus.not_analyzed regression missing")?;
    let repos: Vec<&str> = regression["regressed_repos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r["repo"].as_str())
        .collect();
    assert_eq!(repos, ["b", "a"], "{regression}");
    Ok(())
}

#[test]
fn a_corpus_repo_that_was_not_fetched_is_lost_completion_not_a_pass() -> Result<(), String> {
    let base = smoke_receipt(&[("a", "analyzed", 900), ("b", "analyzed", 1200)]);
    let current = smoke_receipt(&[("a", "analyzed", 900), ("b", "not_fetched", 0)]);
    let input = rust_corpus_smoke_to_input(&current)?;
    let rows = input["metrics"].as_array().ok_or("metrics missing")?;
    assert!(rows.iter().filter(|row| row["repo"] == "b").all(|row| {
        row["completed"] == false
            && row["evidence"]
                .as_str()
                .is_some_and(|e| e.contains("missing checkout"))
    }));
    let report = corpus_gate(&base, &current)?;
    assert_eq!(report["gate"]["status"].as_str(), Some("fail"));
    Ok(())
}

#[test]
fn a_smoke_receipt_without_repos_is_refused() {
    let empty = json!({"schema_version": "ripr-rust-corpus-smoke-v1", "repos": []});
    assert!(rust_corpus_smoke_to_input(&empty).is_err_and(|e| e.contains("repos")));
    let unnamed =
        json!({"schema_version": "ripr-rust-corpus-smoke-v1", "repos": [{"status": "analyzed"}]});
    assert!(rust_corpus_smoke_to_input(&unnamed).is_err_and(|e| e.contains("needs an id")));
}

#[test]
fn libtest_summary_counts_are_read_by_label_not_position() {
    let line = "test result: FAILED. 123 passed; 45 failed; 6 ignored; 7 measured; 890 filtered out; finished in 1.0s\n";
    assert_eq!(parse_test_result(line), Some((123, 45)));
}

#[cfg(unix)]
#[test]
fn a_probe_ended_by_a_signal_is_a_refusal_not_a_clean_exit() {
    use std::os::unix::process::ExitStatusExt;
    let mut run = measured(false, None);
    run.output.status = Some(std::process::ExitStatus::from_raw(9));
    assert_eq!(probe_result(&run), Probe::Refused);
    run.output.status = Some(std::process::ExitStatus::from_raw(0));
    assert_eq!(probe_result(&run), Probe::ExitedZero);
}

#[test]
fn a_negative_first_run_duration_is_refused() {
    let row = |body: &str| format!(r#"{{"schema":"first_run_row.v1",{body}}}"#);
    let text = [
        row(r#""case":"a","step":"check","metric":"secs","value":-100.0"#),
        row(r#""case":"a","step":"check","metric":"exit","value":0"#),
    ]
    .join("\n");
    let parsed = parse_ingest_text(&text);
    let converted = parsed.and_then(|value| first_run_rows_to_input(&value));
    assert!(converted.is_err_and(|e| e.contains("negative")));
}

#[test]
fn a_hostile_run_with_no_tests_is_not_zero_failures() {
    let none = "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 15 filtered out\n";
    let (outcome, detail) = hostile_outcome(parse_test_result(none), "");
    assert!(matches!(outcome, SampleOutcome::Failed), "{detail}");
    let (outcome, _) = hostile_outcome(Some((13, 2)), "");
    assert!(matches!(outcome, SampleOutcome::Value(n) if (n - 2.0).abs() < 1e-9));
}

#[test]
fn the_gate_message_reports_the_compared_value_not_a_new_repos_worst() -> Result<(), String> {
    let config = parse_config(MINIMAL)?;
    let base = vec![sample(
        "speed.warm_check_ms",
        Some("a"),
        SampleOutcome::Value(1000.0),
    )];
    let baseline = build_report(
        &config,
        &all_boards(),
        &base,
        &pinned_context("r", &["a"]),
        None,
        false,
    );
    let current = vec![
        sample(
            "speed.warm_check_ms",
            Some("a"),
            SampleOutcome::Value(3000.0),
        ),
        sample(
            "speed.warm_check_ms",
            Some("new"),
            SampleOutcome::Value(9000.0),
        ),
    ];
    let report = build_report(
        &config,
        &all_boards(),
        &current,
        &pinned_context("r", &["a", "new"]),
        Some(&baseline),
        true,
    );
    let regression = report["gate"]["regressions"]
        .as_array()
        .and_then(|all| all.first())
        .ok_or("regression missing")?;
    assert_eq!(regression["current"].as_f64(), Some(3000.0), "{regression}");
    Ok(())
}

#[test]
fn a_slower_fail_closed_repo_is_not_a_time_regression() -> Result<(), String> {
    let base = smoke_receipt(&[("a", "analyzed", 900), ("c", "diff_scope_oversized", 40)]);
    let current = smoke_receipt(&[("a", "analyzed", 900), ("c", "diff_scope_oversized", 9000)]);
    let report = corpus_gate(&base, &current)?;
    assert_eq!(
        report["gate"]["status"].as_str(),
        Some("pass"),
        "{}",
        report["gate"]
    );
    Ok(())
}

#[test]
fn a_repo_that_starts_completing_again_is_not_a_time_regression() -> Result<(), String> {
    // The baseline's fail-closed sample records 0 ms; recovery must not be
    // compared against that placeholder.
    let base = smoke_receipt(&[("a", "analyzed", 900), ("c", "diff_scope_oversized", 40)]);
    // c recovers slower than a, so it would also be the compared worst.
    let current = smoke_receipt(&[("a", "analyzed", 900), ("c", "analyzed", 4000)]);
    let report = corpus_gate(&base, &current)?;
    assert_eq!(
        report["gate"]["status"].as_str(),
        Some("pass"),
        "{}",
        report["gate"]
    );
    let row = report["metrics"]
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r["id"] == "corpus.check_ms"))
        .ok_or("corpus.check_ms row missing")?;
    assert_eq!(
        row["baseline"]["recovered_repos"],
        json!(["c"]),
        "{}",
        row["baseline"]
    );
    // A repository the baseline never sampled is new, not recovered.
    let grown = smoke_receipt(&[
        ("a", "analyzed", 900),
        ("c", "analyzed", 800),
        ("d", "analyzed", 700),
    ]);
    let report = corpus_gate(&base, &grown)?;
    let row = report["metrics"]
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r["id"] == "corpus.check_ms"))
        .ok_or("corpus.check_ms row missing")?;
    assert_eq!(row["baseline"]["recovered_repos"], json!(["c"]));
    assert_eq!(row["baseline"]["new_repos"], json!(["d"]));
    let rendered = render_markdown(&report);
    assert!(
        rendered.contains("not in baseline: d; completed again: c"),
        "{rendered}"
    );
    // A repository that completed in both runs still regresses on time.
    let slower = smoke_receipt(&[("a", "analyzed", 9000), ("c", "analyzed", 4000)]);
    let report = corpus_gate(&base, &slower)?;
    assert_eq!(
        report["gate"]["status"].as_str(),
        Some("fail"),
        "{}",
        report["gate"]
    );
    Ok(())
}

#[test]
fn a_recovery_is_listed_next_to_a_lost_completion_and_when_nothing_compares() -> Result<(), String>
{
    let row_of = |report: &Value| -> Result<Value, String> {
        report["metrics"]
            .as_array()
            .and_then(|rows| rows.iter().find(|r| r["id"] == "corpus.check_ms"))
            .cloned()
            .ok_or_else(|| "corpus.check_ms row missing".to_string())
    };
    // a stops completing while c starts again: the gate fails for a and still
    // lists c.
    let base = smoke_receipt(&[("a", "analyzed", 900), ("c", "diff_scope_oversized", 40)]);
    let swapped = smoke_receipt(&[("a", "diff_scope_oversized", 40), ("c", "analyzed", 900)]);
    let report = corpus_gate(&base, &swapped)?;
    assert_eq!(report["gate"]["status"].as_str(), Some("fail"));
    assert_eq!(
        row_of(&report)?["baseline"]["recovered_repos"],
        json!(["c"])
    );
    // Only c, which recovered, completed: nothing compares, and the Markdown
    // cell still names the recovery.
    let only_c = smoke_receipt(&[("c", "diff_scope_oversized", 40)]);
    let report = corpus_gate(&only_c, &smoke_receipt(&[("c", "analyzed", 900)]))?;
    let row = row_of(&report)?;
    assert_eq!(
        row["baseline"]["comparable"],
        json!(false),
        "{}",
        row["baseline"]
    );
    let rendered = render_markdown(&report);
    assert!(rendered.contains("completed again: c"), "{rendered}");
    Ok(())
}

#[test]
fn an_analyzed_smoke_row_without_a_duration_is_refused() -> Result<(), String> {
    let receipt = json!({
        "schema_version": "ripr-rust-corpus-smoke-v1",
        "repos": [{"id": "a", "status": "analyzed", "findings": 1}],
    });
    assert!(rust_corpus_smoke_to_input(&receipt).is_err_and(|e| e.contains("duration_ms")));
    let negative = json!({
        "schema_version": "ripr-rust-corpus-smoke-v1",
        "repos": [{"id": "a", "status": "analyzed", "duration_ms": -5, "findings": 1}],
    });
    assert!(rust_corpus_smoke_to_input(&negative).is_err_and(|e| e.contains("duration_ms")));
    // A fail-closed row has no time to compare, so a missing one is fine.
    let closed = json!({
        "schema_version": "ripr-rust-corpus-smoke-v1",
        "repos": [{"id": "c", "status": "diff_scope_oversized"}],
    });
    rust_corpus_smoke_to_input(&closed)?;
    Ok(())
}

#[test]
fn pilot_ranking_receipt_maps_pooled_cuts_and_marks_a_lost_crate_incomplete() -> Result<(), String>
{
    let cut = |picks: u64, confirmed: u64, refuted: u64, distinct: u64| {
        json!({
            "picks": picks,
            "confirmed": confirmed,
            "refuted": refuted,
            "unscored": picks - confirmed - refuted,
            "precision": confirmed as f64 / (confirmed + refuted) as f64,
            "scored_share": (confirmed + refuted) as f64 / picks as f64,
            "distinct_functions": distinct,
            "distinct_function_share": distinct as f64 / picks as f64,
        })
    };
    let receipt = json!({
        "schema_version": "ripr-pilot-ranking-v1",
        "corpus_version": "2026-10-04.1",
        "status": "complete",
        "repos_total": 5,
        "unavailable_repos": 0,
        "pooled": {"top5": cut(25, 8, 12, 20), "top10": cut(50, 13, 22, 40)},
    });
    let config = load_config(&committed_config())?;
    let samples = parse_ingest(&receipt, &config)?;
    let value = |id: &str| {
        samples
            .iter()
            .find(|sample| sample.metric == id)
            .map(|sample| sample.outcome.clone())
    };
    assert_eq!(
        value("ranking.pilot_precision_top5"),
        Some(SampleOutcome::Value(0.4))
    );
    assert_eq!(
        value("ranking.pilot_precision_top10"),
        Some(SampleOutcome::Value(13.0 / 35.0))
    );
    assert_eq!(
        value("ranking.pilot_scored_share_top10"),
        Some(SampleOutcome::Value(0.7))
    );
    assert_eq!(
        value("ranking.pilot_distinct_function_share_top10"),
        Some(SampleOutcome::Value(0.8))
    );
    assert_eq!(
        value("ranking.pilot_picks_top10"),
        Some(SampleOutcome::Value(50.0))
    );
    assert_eq!(
        value("ranking.pilot_refuted_top10"),
        Some(SampleOutcome::Value(22.0))
    );
    assert_eq!(
        value("ranking.pilot_confirmed_top5"),
        Some(SampleOutcome::Value(8.0))
    );
    assert_eq!(
        value("ranking.pilot_refuted_top5"),
        Some(SampleOutcome::Value(12.0))
    );
    assert_eq!(
        value("ranking.pilot_confirmed_top10"),
        Some(SampleOutcome::Value(13.0))
    );
    assert!(
        samples
            .iter()
            .all(|sample| sample.repo_name() == Some("pilot-ranking corpus 2026-10-04.1"))
    );
    assert!(
        samples
            .iter()
            .all(|sample| sample.detail.contains("over 5 of 5 repositories"))
    );
    assert!(samples.iter().any(|sample| sample.metric
        == "ranking.pilot_distinct_function_share_top10"
        && sample.detail.contains("40 distinct functions in 50 picks")));

    // Each precision row shows its own cut's tier split, and a split that
    // does not account for exactly the cut's judged picks is refused.
    let mut tiered = receipt.clone();
    tiered["pooled"]["top5"]["by_tier"] = json!({
        "seam": {"confirmed": 1, "refuted": 1},
        "line": {"confirmed": 5, "refuted": 4},
        "owner": {"confirmed": 2, "refuted": 7},
    });
    let samples = parse_ingest(&tiered, &config)?;
    assert!(samples.iter().any(|sample| {
        sample.metric == "ranking.pilot_precision_top5"
            && sample
                .detail
                .contains("(by tier: seam 1/2, line 5/9, owner 2/9)")
    }));
    tiered["pooled"]["top5"]["by_tier"]["owner"]["refuted"] = json!(8);
    assert!(parse_ingest(&tiered, &config).is_err_and(|err| err.contains("judges 21 picks")));

    // A crate that could not be fetched or scored changes the population, so
    // every row is incomplete instead of a rate the gate compares as like for
    // like.
    let mut lost = receipt.clone();
    lost["status"] = json!("incomplete");
    lost["unavailable_repos"] = json!(1);
    let samples = parse_ingest(&lost, &config)?;
    assert_eq!(samples.len(), 9);
    assert!(
        samples
            .iter()
            .all(|sample| matches!(sample.outcome, SampleOutcome::Incomplete(_))),
    );

    // Nothing scored is no precision, not a perfect or zero one.
    let mut unscored = receipt.clone();
    unscored["pooled"]["top5"] = json!({
        "picks": 25, "confirmed": 0, "refuted": 0, "unscored": 25,
        "precision": null, "scored_share": 0.0,
        "distinct_functions": 20, "distinct_function_share": 0.8,
    });
    let samples = parse_ingest(&unscored, &config)?;
    assert!(
        samples
            .iter()
            .any(|sample| sample.metric == "ranking.pilot_precision_top5"
                && matches!(sample.outcome, SampleOutcome::Incomplete(_)))
    );

    let mut malformed = receipt.clone();
    malformed["pooled"]["top10"]["precision"] = json!(1.5);
    assert!(parse_ingest(&malformed, &config).is_err_and(|err| err.contains("its counts give")));
    // In range but not what the counts say: 13 confirmed of 35 is not 1.0.
    let mut inconsistent = receipt.clone();
    inconsistent["pooled"]["top10"]["precision"] = json!(1.0);
    assert!(parse_ingest(&inconsistent, &config).is_err_and(|err| err.contains("its counts give")));
    let mut hidden = receipt.clone();
    hidden["pooled"]["top10"]["precision"] = Value::Null;
    assert!(parse_ingest(&hidden, &config).is_err_and(|err| err.contains("its counts give")));
    let mut overcounted = receipt;
    overcounted["pooled"]["top10"]["confirmed"] = json!(40);
    assert!(parse_ingest(&overcounted, &config).is_err_and(|err| err.contains("more confirmed")));
    Ok(())
}

fn ranking_receipt(corpus: &str, picks: u64, confirmed: u64, scored: u64) -> Value {
    let cut = json!({
        "picks": picks,
        "confirmed": confirmed,
        "refuted": scored - confirmed,
        "unscored": picks - scored,
        "precision": confirmed as f64 / scored as f64,
        "scored_share": scored as f64 / picks as f64,
        "distinct_functions": picks,
        "distinct_function_share": 1.0,
    });
    json!({
        "schema_version": "ripr-pilot-ranking-v1",
        "scoring_rule_id": "fixture-rule",
        "corpus_version": corpus,
        "status": "complete",
        "repos_total": 5,
        "unavailable_repos": 0,
        "pooled": {"top5": cut.clone(), "top10": cut},
    })
}

#[test]
fn ranking_gate_compares_only_same_scoring_rule() -> Result<(), String> {
    let config = load_config(&committed_config())?;
    let boards = vec!["ranking".to_string()];
    let report = |receipt: &Value, baseline: Option<&Value>| -> Result<Value, String> {
        let samples = parse_ingest(receipt, &config)?;
        Ok(build_report_with_options(
            &config,
            &boards,
            &samples,
            &context("r"),
            baseline,
            true,
            true,
        ))
    };
    let receipt = ranking_receipt("same", 10, 4, 8);
    let base = report(&receipt, None)?;
    let mut other = receipt.clone();
    other["scoring_rule_id"] = json!("other-rule");
    let mut legacy = receipt.clone();
    legacy
        .as_object_mut()
        .ok_or("receipt object")?
        .remove("scoring_rule_id");
    let legacy_base = report(&legacy, None)?;
    let mut mixed_base = base.clone();
    for row in mixed_base["metrics"].as_array_mut().ok_or("metrics")? {
        let samples = row["samples"].as_array_mut().ok_or("samples")?;
        let mut other_sample = samples[0].clone();
        other_sample["scoring_rule_id"] = json!("other-rule");
        samples.push(other_sample);
    }
    for (current, baseline) in [
        (&other, &base),
        (&legacy, &base),
        (&receipt, &legacy_base),
        (&legacy, &legacy_base),
        (&receipt, &mixed_base),
    ] {
        let result = report(current, Some(baseline))?;
        assert_eq!(result["gate"]["failure_kind"], "completeness_failed");
        assert_eq!(result["gate"]["regressions"], json!([]));
        let metrics = result["metrics"].as_array().ok_or("metrics")?;
        assert_eq!(metrics.len(), 9);
        for row in metrics {
            let pairing = &row["baseline"];
            assert_eq!(pairing["comparable"], false);
            assert!(
                pairing["reason"]
                    .as_str()
                    .is_some_and(|r| r.contains("scoring rule"))
            );
            assert!(pairing["delta"].is_null());
        }
    }
    let mut better = ranking_receipt("same", 10, 5, 8);
    better["claim_boundary"] = json!("edited explanation");
    assert_eq!(report(&better, Some(&base))?["gate"]["status"], "pass");
    let worse = report(&ranking_receipt("same", 10, 3, 8), Some(&base))?;
    assert_eq!(worse["gate"]["failure_kind"], "regression");
    assert!(
        worse["gate"]["regressions"]
            .as_array()
            .ok_or("regressions")?
            .iter()
            .any(|r| r["metric"] == "ranking.pilot_precision_top10")
    );
    Ok(())
}

#[test]
fn ranking_gate_isolates_corpora_and_refuses_ambiguous_samples() -> Result<(), String> {
    let config = load_config(&committed_config())?;
    let report = |receipts: &[&Value], baseline: Option<&Value>| -> Result<Value, String> {
        let mut samples = Vec::new();
        for receipt in receipts {
            samples.extend(parse_ingest(receipt, &config)?);
        }
        Ok(build_report_with_options(
            &config,
            &["ranking".into()],
            &samples,
            &context("r"),
            baseline,
            true,
            true,
        ))
    };
    let a = ranking_receipt("A", 30, 7, 14);
    let a_loss = ranking_receipt("A", 29, 6, 13);
    let mut b = ranking_receipt("B", 30, 7, 14);
    b["scoring_rule_id"] = json!("B-rule");
    let base = report(&[&a, &b], None)?;
    assert_eq!(report(&[&b, &a], Some(&base))?["gate"]["status"], "pass");
    let control = report(&[&a_loss, &b], Some(&base))?;
    let expected = &control["gate"]["regressions"];
    let share = expected
        .as_array()
        .and_then(|rows| {
            rows.iter()
                .find(|r| r["metric"] == "ranking.pilot_scored_share_top10")
        })
        .ok_or("corpus A scored-share regression")?;
    assert_eq!(share["allowed_worsening"], json!(0.015));
    assert_eq!(
        share["regressed_repos"][0]["repo"],
        "pilot-ranking corpus A"
    );
    let mut drift = b.clone();
    drift["scoring_rule_id"] = json!("new-B-rule");
    let mut legacy = b.clone();
    legacy["scoring_rule_id"] = Value::Null;
    let old_order = report(&[&a, &b, &drift], None)?;
    let new_order = report(&[&drift, &b, &a], None)?;
    for (current, baseline) in [
        (vec![&a_loss, &drift], &base),
        (vec![&a_loss, &legacy], &base),
        (vec![&a_loss, &b, &b], &base),
        (vec![&a_loss, &b], &old_order),
        (vec![&a_loss, &b], &new_order),
    ] {
        let result = report(&current, Some(baseline))?;
        assert_eq!(&result["gate"]["regressions"], expected);
        assert_eq!(result["gate"]["failure_kind"], "regression");
        for row in result["metrics"].as_array().ok_or("metrics")? {
            let excluded = row["baseline"]["uncompared_repos"]
                .as_array()
                .ok_or("exclusions")?;
            assert_eq!(excluded.len(), 1);
            assert_eq!(excluded[0]["repo"], "pilot-ranking corpus B");
        }
    }
    assert_eq!(
        report(&[&a, &drift], Some(&base))?["gate"]["failure_kind"],
        "completeness_failed"
    );
    for name in [Value::Null, json!(""), json!("  ")] {
        let mut anonymous = a.clone();
        anonymous["corpus_version"] = name;
        let baseline = report(&[&anonymous], None)?;
        let result = report(&[&anonymous], Some(&baseline))?;
        assert_eq!(result["gate"]["failure_kind"], "completeness_failed");
        assert_eq!(result["gate"]["regressions"], json!([]));
    }
    Ok(())
}

/// The committed floors must fail a single pick moving the wrong way, even
/// in the tightest case where every top-10 pick is judged (one flip moves
/// precision by exactly 0.02), and any lost pick.
#[test]
fn ranking_gate_fails_one_flipped_pick_and_one_lost_pick() -> Result<(), String> {
    let receipt =
        |picks: u64, confirmed: u64, scored: u64| ranking_receipt("test", picks, confirmed, scored);
    let config = load_config(&committed_config())?;
    let boards = vec!["ranking".to_string()];
    let report = |value: &Value, baseline: Option<&Value>| -> Result<Value, String> {
        let samples = parse_ingest(value, &config)?;
        Ok(build_report(
            &config,
            &boards,
            &samples,
            &context("r"),
            baseline,
            true,
        ))
    };
    let regressed = |report: &Value| {
        report["gate"]["regressions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| row["metric"].as_str().map(str::to_string))
            .collect::<Vec<_>>()
    };
    // 3 -> 2 confirmed of 50 judged: the case a 0.02 floor let through.
    let baseline = report(&receipt(50, 3, 50), None)?;
    assert!(regressed(&report(&receipt(50, 3, 50), Some(&baseline))?).is_empty());
    let flipped = regressed(&report(&receipt(50, 2, 50), Some(&baseline))?);
    assert!(
        flipped.contains(&"ranking.pilot_precision_top10".to_string()),
        "{flipped:?}"
    );
    let lost = regressed(&report(&receipt(49, 3, 49), Some(&baseline))?);
    assert!(
        lost.contains(&"ranking.pilot_picks_top10".to_string()),
        "{lost:?}"
    );

    // An unscored pick turning refuted moves precision by less than one
    // pick's step (13/35 to 13/36); the refuted count still fails it.
    let base = report(&receipt(50, 13, 35), None)?;
    let worse = regressed(&report(&receipt(50, 13, 36), Some(&base))?);
    assert!(
        !worse.contains(&"ranking.pilot_precision_top10".to_string())
            && worse.contains(&"ranking.pilot_refuted_top10".to_string()),
        "{worse:?}"
    );

    // A baseline from another answer key is reported uncompared, never
    // compared as the same population.
    // The run is worse on every axis, so any compared row would regress.
    let other = report(&ranking_receipt("other", 50, 3, 50), None)?;
    let crossed = report(&receipt(40, 1, 40), Some(&other))?;
    assert!(regressed(&crossed).is_empty(), "{}", crossed["gate"]);
    let uncompared: std::collections::BTreeSet<&str> = crossed["gate"]["uncompared"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row["metric"].as_str())
        .filter(|metric| metric.starts_with("ranking."))
        .collect();
    assert_eq!(uncompared.len(), 9, "{}", crossed["gate"]);
    Ok(())
}

/// The refuted counts may rise by the picks the run admitted (7167): the
/// stale baseline (top 5: 1 confirmed, 11 refuted of 21 picks; top 10: 1/16 of
/// 32) against the grown run (3/14 of 24; 7/19 of 39) must pass, while a
/// refuted pick that was not admitted by growth, a worse mix and a shrinking
/// pick count must still fail.
#[test]
fn ranking_gate_allows_refuted_counts_to_grow_with_admitted_picks_only() -> Result<(), String> {
    let cut = |picks: u64, confirmed: u64, refuted: u64| {
        let scored = confirmed + refuted;
        json!({
            "picks": picks,
            "confirmed": confirmed,
            "refuted": refuted,
            "unscored": picks - scored,
            "precision": confirmed as f64 / scored as f64,
            "scored_share": scored as f64 / picks as f64,
            "distinct_functions": picks,
            "distinct_function_share": 1.0,
        })
    };
    let receipt = |top5: Value, top10: Value| {
        json!({
            "schema_version": "ripr-pilot-ranking-v1",
            "scoring_rule_id": "fixture-rule",
            "corpus_version": "test",
            "status": "complete",
            "repos_total": 5,
            "unavailable_repos": 0,
            "pooled": {"top5": top5, "top10": top10},
        })
    };
    let config = load_config(&committed_config())?;
    let boards = vec!["ranking".to_string()];
    let report = |value: &Value, baseline: Option<&Value>| -> Result<Value, String> {
        let samples = parse_ingest(value, &config)?;
        Ok(build_report(
            &config,
            &boards,
            &samples,
            &context("r"),
            baseline,
            true,
        ))
    };
    let regressed = |report: &Value| {
        report["gate"]["regressions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| row["metric"].as_str().map(str::to_string))
            .collect::<Vec<_>>()
    };
    let baseline = report(&receipt(cut(21, 1, 11), cut(32, 1, 16)), None)?;

    // The stale-baseline run from #8903: precision and shares improve and the
    // refuted counts rise by fewer than the picks added.
    let grown = report(&receipt(cut(24, 3, 14), cut(39, 7, 19)), Some(&baseline))?;
    assert!(regressed(&grown).is_empty(), "{}", grown["gate"]);

    // The same baseline still catches a refuted count above what growth adds:
    // 4 more refuted top-5 picks for 3 more picks.
    let beyond = regressed(&report(
        &receipt(cut(24, 3, 15), cut(39, 7, 19)),
        Some(&baseline),
    )?);
    assert_eq!(beyond, vec!["ranking.pilot_refuted_top5".to_string()]);

    // Without growth the count is as strict as before: one more refuted pick
    // at the same pick count fails.
    let flat = regressed(&report(
        &receipt(cut(21, 1, 11), cut(32, 1, 17)),
        Some(&baseline),
    )?);
    assert!(
        flat.contains(&"ranking.pilot_refuted_top10".to_string()),
        "{flat:?}"
    );

    // A shrinking pick count earns no margin either.
    let shrunk = regressed(&report(
        &receipt(cut(20, 1, 12), cut(32, 1, 16)),
        Some(&baseline),
    )?);
    assert!(
        shrunk.contains(&"ranking.pilot_refuted_top5".to_string()),
        "{shrunk:?}"
    );

    // From the refreshed baseline, three more picks that are all refuted pass
    // the refuted counts (they are admitted growth) but drag top-10 precision
    // from 7/26 to 7/29, past its floor, so the precision row still fails.
    let fresh = report(&receipt(cut(24, 3, 14), cut(39, 7, 19)), None)?;
    let diluted = regressed(&report(
        &receipt(cut(27, 3, 17), cut(42, 7, 22)),
        Some(&fresh),
    )?);
    assert_eq!(diluted, vec!["ranking.pilot_precision_top10".to_string()]);
    Ok(())
}

/// Across repositories each one's own verdict decides a growth-allowance
/// metric: an unchanged repository must not revoke another's allowance, and a
/// repository that worsens without admitting picks must still fail.
#[test]
fn pick_growth_allowance_is_judged_per_repository() -> Result<(), String> {
    let config = load_config(&committed_config())?;
    let def = config
        .metric
        .iter()
        .find(|def| def.id == "ranking.pilot_refuted_top10")
        .ok_or("refuted metric is configured")?;
    let sample = |repo: &str, refuted: u64, picks: u64| {
        json!({
            "repo": repo,
            "status": "below_target",
            "value": refuted as f64,
            "detail": format!("0 confirmed, {refuted} refuted of {picks} picks"),
            "scoring_rule_id": "fixture-rule",
        })
    };
    let row = |a: (u64, u64), b: (u64, u64)| {
        let worst = a.0.max(b.0) as f64;
        json!({
            "id": def.id,
            "value": worst,
            "samples": [sample("a", a.0, a.1), sample("b", b.0, b.1)],
        })
    };
    let compare = |now: &Value, before: &Value| {
        compare_with_baseline(def, now, &context("r"), Some(&json!({"metrics": [before]})))
    };
    let before = row((0, 5), (10, 20));
    // Only repository b admitted picks (20 -> 22) and its refuted count rose
    // by that many; repository a is unchanged.
    let grown = compare(&row((0, 5), (12, 22)), &before);
    assert_eq!(grown["regressed"], json!(false), "{grown}");
    // Repository b refuted one more pick without admitting any: fails.
    let flipped = compare(&row((0, 5), (11, 20)), &before);
    assert_eq!(flipped["regressed"], json!(true), "{flipped}");
    // Growth in repository a does not excuse repository b.
    let borrowed = compare(&row((2, 7), (11, 20)), &before);
    assert_eq!(borrowed["regressed"], json!(true), "{borrowed}");
    // A baseline whose evidence lacks the pick count gets no margin.
    let mut legacy = before.clone();
    legacy["samples"][1]["detail"] = json!("10 refuted");
    let strict = compare(&row((0, 5), (12, 22)), &legacy);
    assert_eq!(strict["regressed"], json!(true), "{strict}");
    Ok(())
}

#[test]
fn evidence_picks_reads_the_pick_count_only_from_the_ranking_wording() {
    assert_eq!(
        evidence_picks(
            "ingested from pilot-ranking: 7 confirmed, 19 refuted of 39 picks (by tier: seam 6/6) over 5 of 5 repositories"
        ),
        Some(39)
    );
    assert_eq!(
        evidence_picks("7 confirmed, 19 refuted of 39 results"),
        None
    );
    assert_eq!(evidence_picks("23 distinct functions in 32 picks"), None);
    assert_eq!(evidence_picks("refuted of picks"), None);
}

#[test]
fn pick_growth_allowance_is_limited_to_lower_is_better_ingested_metrics() -> Result<(), String> {
    let text = fs::read_to_string(committed_config()).map_err(|err| err.to_string())?;
    let marker = "id = \"ranking.pilot_confirmed_top5\"\n";
    assert!(text.contains(marker));
    let flagged = text.replace(marker, &format!("{marker}pick_growth_allowance = true\n"));
    assert!(
        parse_config(&flagged).is_err_and(|err| err.contains("pick_growth_allowance")),
        "a higher-is-better metric must not take a growth margin"
    );
    parse_config(&text)?;
    Ok(())
}

#[test]
fn the_step_summary_keeps_earlier_steps_and_gains_the_scoreboard() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("dx-step-summary-{}", std::process::id()));
    fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    let summary = root.join("summary.md");
    fs::write(&summary, "earlier step\n").map_err(|err| err.to_string())?;
    append_step_summary(&summary, "# DX scoreboard\n")?;
    let text = fs::read_to_string(&summary).map_err(|err| err.to_string())?;
    let _ = fs::remove_dir_all(&root);
    assert_eq!(text, "earlier step\n# DX scoreboard\n");
    Ok(())
}

#[test]
fn the_runner_class_cpu_model_is_the_first_model_name_as_a_slug() {
    let cpuinfo = "processor\t: 0\nvendor_id\t: AuthenticAMD\nmodel name\t: AMD EPYC 7763 64-Core Processor\n\nprocessor\t: 1\nmodel name\t: Intel(R) Xeon(R) Platinum 8370C CPU @ 2.80GHz\n";
    assert_eq!(
        super::measure::cpu_model_slug(cpuinfo).as_deref(),
        Some("amd-epyc-7763-64-core-processor")
    );
    assert_eq!(
        super::measure::cpu_model_slug(
            "model name\t: Intel(R) Xeon(R) Platinum 8370C CPU @ 2.80GHz\n"
        )
        .as_deref(),
        Some("intel-r-xeon-r-platinum-8370c-cpu-2-80ghz")
    );
    assert_eq!(super::measure::cpu_model_slug("processor\t: 0\n"), None);
    assert_eq!(super::measure::cpu_model_slug("model name\t:  \n"), None);
    assert_eq!(
        super::measure::cpu_model_slug(
            "processor\t: 0\nBogoMIPS\t: 50.00\nCPU implementer\t: 0x41\nCPU part\t: 0xd0c\n"
        )
        .as_deref(),
        Some("arm-0x41-0xd0c")
    );
    assert_eq!(
        super::measure::cpu_model_slug("CPU implementer\t: 0x41\n"),
        None
    );
}

#[test]
fn measured_checkout_uses_the_pin_not_cached_worktree_inputs() -> Result<(), String> {
    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let fixture = Fixture(crate::tests::temp_dir("dx-isolated-checkout"));
    let root = &fixture.0;
    let corpus = root.join("corpus");
    let source = corpus.join("fixture");
    fs::create_dir_all(&source).map_err(|err| err.to_string())?;
    let git = |args: &[&str]| super::measure::git(Some(&source), args);
    git(&["init", "--quiet"])?;
    git(&["config", "core.autocrlf", "false"])?;
    fs::write(source.join(".gitignore"), "ripr.toml\ntarget/\n").map_err(|err| err.to_string())?;
    fs::write(source.join("subject.rs"), "pinned\n").map_err(|err| err.to_string())?;
    git(&["add", "."])?;
    git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit",
        "--quiet",
        "-m",
        "base",
    ])?;
    let base = git(&["rev-parse", "HEAD"])?;
    fs::write(source.join("subject.rs"), "pin\n").map_err(|err| err.to_string())?;
    fs::write(
        source.join("ripr.toml"),
        "[languages]\nenabled = [\"rust\"]\n",
    )
    .map_err(|err| err.to_string())?;
    git(&["add", "."])?;
    git(&["add", "-f", "ripr.toml"])?;
    git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit",
        "--quiet",
        "-m",
        "pin",
    ])?;
    let pin = git(&["rev-parse", "HEAD"])?;
    git(&["rm", "--quiet", "ripr.toml"])?;
    git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit",
        "--quiet",
        "-m",
        "later",
    ])?;
    let before = git(&["rev-parse", "HEAD"])?;
    fs::write(source.join("ripr.toml"), "[languages\n").map_err(|err| err.to_string())?;
    fs::write(source.join("extra.rs"), "untracked\n").map_err(|err| err.to_string())?;
    fs::create_dir_all(source.join("target/ripr")).map_err(|err| err.to_string())?;
    fs::write(source.join("target/ripr/keep"), "keep").map_err(|err| err.to_string())?;
    let options = parse_options(&["--corpus-dir".to_string(), corpus.display().to_string()])?;
    let entry = CorpusEntry {
        id: "fixture".to_string(),
        url: String::new(),
        sha: pin.trim().to_string(),
        base_sha: None,
        note: String::new(),
        heavy: false,
        language: None,
        ceilings: BTreeMap::new(),
        expected_partial: None,
        size_tier: None,
        memory_ratchet: None,
    };
    let checkout =
        super::measure::prepare_measured_checkout(&entry, &options, &root.join("run-one"))
            .map_err(|(_, reason)| reason)?;
    assert_eq!(
        fs::read_to_string(checkout.join("subject.rs")).map_err(|err| err.to_string())?,
        "pin\n"
    );
    assert_eq!(
        fs::read_to_string(checkout.join("ripr.toml")).map_err(|err| err.to_string())?,
        "[languages]\nenabled = [\"rust\"]\n"
    );
    assert!(!checkout.join("extra.rs").exists());
    assert!(!checkout.join("target/ripr/keep").exists());
    assert_eq!(
        super::measure::git(Some(&checkout), &["rev-parse", "HEAD~1"])?,
        base
    );
    assert_eq!(git(&["rev-parse", "HEAD"])?, before);
    assert!(source.join("target/ripr/keep").exists());
    assert_eq!(
        fs::read_to_string(source.join("ripr.toml")).map_err(|err| err.to_string())?,
        "[languages\n"
    );
    assert_eq!(
        fs::read_to_string(source.join("extra.rs")).map_err(|err| err.to_string())?,
        "untracked\n"
    );
    let second = super::measure::prepare_measured_checkout(&entry, &options, &root.join("run-two"))
        .map_err(|(_, reason)| reason)?;
    assert_ne!(checkout, second);
    let mut explicit = entry.clone();
    explicit.base_sha = Some(base.trim().to_string());
    let explicit_checkout =
        super::measure::prepare_measured_checkout(&explicit, &options, &root.join("explicit"))
            .map_err(|(_, reason)| reason)?;
    assert_eq!(
        super::measure::git(Some(&explicit_checkout), &["rev-parse", "HEAD~1"])?,
        base
    );
    let mut missing_base = entry.clone();
    missing_base.base_sha = Some("0000000000000000000000000000000000000000".to_string());
    let scratch = root.join("failed-run");
    fs::create_dir_all(&scratch).map_err(|err| err.to_string())?;
    let mut samples = Vec::new();
    let result = super::measure::measure_corpus_entry(
        &missing_base,
        &options,
        &root.join("unused-binary"),
        &scratch,
        0,
        std::time::Duration::from_secs(5),
        &mut samples,
    );
    assert_eq!(result["status"], "failed");
    assert!(
        result["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("cannot resolve base"))
    );
    assert_eq!(samples.len(), 11);
    assert!(
        samples
            .iter()
            .all(|sample| matches!(sample.outcome, SampleOutcome::Failed))
    );
    let mut missing_pin = entry.clone();
    missing_pin.sha = "0000000000000000000000000000000000000000".to_string();
    let mut missing_samples = Vec::new();
    let missing_result = super::measure::measure_corpus_entry(
        &missing_pin,
        &options,
        &root.join("unused-binary"),
        &scratch,
        1,
        std::time::Duration::from_secs(5),
        &mut missing_samples,
    );
    assert_eq!(missing_result["status"], "failed");
    assert!(
        missing_result["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("lacks pin"))
    );
    assert_eq!(missing_samples.len(), 11);
    assert!(
        missing_samples
            .iter()
            .all(|sample| matches!(sample.outcome, SampleOutcome::Failed))
    );
    let mut absent = entry.clone();
    absent.id = "absent".to_string();
    let mut absent_samples = Vec::new();
    let absent_result = super::measure::measure_corpus_entry(
        &absent,
        &options,
        &root.join("unused-binary"),
        &scratch,
        2,
        std::time::Duration::from_secs(5),
        &mut absent_samples,
    );
    assert_eq!(absent_result["status"], "not_measured");
    assert_eq!(absent_samples.len(), 11);
    assert!(
        absent_samples
            .iter()
            .all(|sample| matches!(sample.outcome, SampleOutcome::NotMeasured))
    );
    fs::create_dir_all(corpus.join("absent/target")).map_err(|err| err.to_string())?;
    let mut interrupted_samples = Vec::new();
    let interrupted_result = super::measure::measure_corpus_entry(
        &absent,
        &options,
        &root.join("unused-binary"),
        &scratch,
        3,
        std::time::Duration::from_secs(5),
        &mut interrupted_samples,
    );
    assert_eq!(interrupted_result["status"], "failed");
    assert_eq!(interrupted_samples.len(), 11);
    assert!(
        interrupted_samples
            .iter()
            .all(|sample| matches!(sample.outcome, SampleOutcome::Failed))
    );
    fs::write(source.join("subject.rs"), "dirty\n").map_err(|err| err.to_string())?;
    let (_, reason) =
        super::measure::prepare_measured_checkout(&entry, &options, &root.join("dirty"))
            .err()
            .ok_or("dirty checkout should be rejected")?;
    assert!(reason.contains("local changes"), "{reason}");
    Ok(())
}

#[test]
#[cfg(unix)]
fn partial_corpus_requires_clone_authorization_to_hydrate_pin() -> Result<(), String> {
    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let fixture = Fixture(crate::tests::temp_dir("dx-partial-checkout"));
    let root = &fixture.0;
    let source = root.join("source");
    fs::create_dir_all(&source).map_err(|err| err.to_string())?;
    let git = |args: &[&str]| super::measure::git(Some(&source), args);
    git(&["init", "--quiet"])?;
    fs::write(source.join("subject.rs"), "parent\n").map_err(|err| err.to_string())?;
    git(&["add", "."])?;
    git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit",
        "--quiet",
        "-m",
        "parent",
    ])?;
    fs::write(source.join("subject.rs"), "pin\n").map_err(|err| err.to_string())?;
    git(&["add", "."])?;
    git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit",
        "--quiet",
        "-m",
        "pin",
    ])?;
    let pin = git(&["rev-parse", "HEAD"])?;
    fs::write(source.join("subject.rs"), "tip\n").map_err(|err| err.to_string())?;
    git(&["add", "."])?;
    git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit",
        "--quiet",
        "-m",
        "tip",
    ])?;
    let remote = root.join("remote.git");
    super::measure::git(
        None,
        &[
            "clone",
            "--quiet",
            "--bare",
            &source.display().to_string(),
            &remote.display().to_string(),
        ],
    )?;
    super::measure::git(Some(&remote), &["config", "uploadpack.allowFilter", "true"])?;
    let corpus = root.join("corpus");
    fs::create_dir_all(&corpus).map_err(|err| err.to_string())?;
    let url = format!("file://{}", remote.display());
    super::measure::git(
        None,
        &[
            "clone",
            "--quiet",
            "--filter=blob:none",
            &url,
            &corpus.join("fixture").display().to_string(),
        ],
    )?;
    let entry = CorpusEntry {
        id: "fixture".to_string(),
        url,
        sha: pin.trim().to_string(),
        base_sha: None,
        note: String::new(),
        heavy: false,
        language: None,
        ceilings: BTreeMap::new(),
        expected_partial: None,
        size_tier: None,
        memory_ratchet: None,
    };
    let args = ["--corpus-dir".to_string(), corpus.display().to_string()];
    let offline = parse_options(&args)?;
    let cache = corpus.join("fixture");
    let cache_head = super::measure::git(Some(&cache), &["rev-parse", "HEAD"])?;
    let scratch = root.join("scratch");
    fs::create_dir_all(&scratch).map_err(|err| err.to_string())?;
    let mut samples = Vec::new();
    let failed = super::measure::measure_corpus_entry(
        &entry,
        &offline,
        &root.join("unused-binary"),
        &scratch,
        0,
        std::time::Duration::from_secs(5),
        &mut samples,
    );
    assert_eq!(failed["status"], "failed");
    assert!(
        failed["reason"]
            .as_str()
            .is_some_and(|s| s.contains("missing objects"))
    );
    assert_eq!(samples.len(), 11);
    assert!(
        samples
            .iter()
            .all(|sample| matches!(sample.outcome, SampleOutcome::Failed))
    );
    let (_, still_missing) =
        super::measure::prepare_measured_checkout(&entry, &offline, &scratch.join("offline"))
            .err()
            .ok_or("offline preparation unexpectedly hydrated the pin")?;
    assert!(still_missing.contains("missing objects"), "{still_missing}");
    let online = parse_options(&[
        "--corpus-dir".to_string(),
        corpus.display().to_string(),
        "--clone".to_string(),
    ])?;
    let checkout =
        super::measure::prepare_measured_checkout(&entry, &online, &scratch.join("hydrated"))
            .map_err(|(_, reason)| reason)?;
    assert_eq!(
        fs::read_to_string(checkout.join("subject.rs")).map_err(|err| err.to_string())?,
        "pin\n"
    );
    assert_eq!(
        super::measure::git(Some(&cache), &["rev-parse", "HEAD"])?,
        cache_head
    );
    assert_eq!(
        fs::read_to_string(cache.join("subject.rs")).map_err(|err| err.to_string())?,
        "tip\n"
    );
    Ok(())
}

#[test]
fn a_corpus_dir_with_a_broken_git_dir_is_refused_instead_of_resolving_to_the_parent_repo()
-> Result<(), String> {
    // An empty `.git` makes git fall through to the enclosing repository,
    // here the `parent` repo the test creates, and the pin checkout would
    // then detach that repo's own working tree.
    let root = std::env::temp_dir().join(format!("ripr-dx-own-checkout-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let parent = root.join("parent");
    let corpus = parent.join("corpus");
    fs::create_dir_all(corpus.join("serde").join(".git")).map_err(|err| err.to_string())?;
    let git = |args: &[&str]| super::measure::git(Some(&parent), args);
    git(&["init", "--quiet"])?;
    git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit",
        "--quiet",
        "--allow-empty",
        "-m",
        "a",
    ])?;
    let parent_head = git(&["rev-parse", "HEAD"])?;
    git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit",
        "--quiet",
        "--allow-empty",
        "-m",
        "b",
    ])?;
    let parent_tip = git(&["symbolic-ref", "HEAD"])?;
    let options = parse_options(&["--corpus-dir".to_string(), corpus.display().to_string()])?;
    let entry = CorpusEntry {
        id: "serde".to_string(),
        url: String::new(),
        // A pin the parent repo can check out, so only the guard stops it.
        sha: parent_head.trim().to_string(),
        base_sha: None,
        note: String::new(),
        heavy: false,
        language: None,
        ceilings: BTreeMap::new(),
        expected_partial: None,
        size_tier: None,
        memory_ratchet: None,
    };

    let refused = super::measure::prepare_checkout(&entry, &options);
    let tip_after = git(&["symbolic-ref", "HEAD"]);
    let accepted = super::measure::verify_own_checkout(
        &fs::canonicalize(&parent).map_err(|err| err.to_string())?,
    );
    let _ = fs::remove_dir_all(&root);

    let err = refused.err().ok_or("a broken .git must be refused")?;
    assert!(err.contains("is not its own git checkout"), "{err}");
    assert_eq!(
        tip_after?, parent_tip,
        "the parent repo must stay on its branch"
    );
    accepted
}

#[test]
fn a_checkout_whose_directory_name_ends_in_a_space_is_its_own_checkout() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-dx-spaced-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let dir = root.join("demo ");
    fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    super::measure::git(Some(&dir), &["init", "--quiet"])?;
    let dir = fs::canonicalize(&dir).map_err(|err| err.to_string())?;
    let verdict = super::measure::verify_own_checkout(&dir);
    let _ = fs::remove_dir_all(&root);
    verdict
}

#[test]
fn verdict_corpus_sources_derive_each_rate_from_the_committed_rows() -> Result<(), String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let config = load_config(&committed_config())?;
    let mut seen = 0;
    for metric in &config.metric {
        let Some(reference) = metric.source.strip_prefix("verdict-corpus:") else {
            continue;
        };
        let (dir, rate) = reference.split_once('#').ok_or("no #rate")?;
        // Coverage is not a field on `expected_report()`; the dedicated pin
        // below owns that pointer (#7134).
        if rate.starts_with("spec_example_coverage") {
            continue;
        }
        seen += 1;
        let report = super::super::verdict_corpus::expected_report(&root.join(dir))?;
        let expected = serde_json::to_value(&report).map_err(|err| err.to_string())?;
        // Perl rates sit under `by_packet_provenance.producer`.
        let ratio = rate.split('.').fold(&expected, |value, part| &value[part]);
        let numerator = ratio["numerator"].as_f64().ok_or(rate.to_string())?;
        let denominator = ratio["denominator"].as_f64().ok_or(rate.to_string())?;
        let mut absolute = metric.clone();
        absolute.source = format!("verdict-corpus:{}#{rate}", root.join(dir).display());
        let sample = verdict_corpus_sample(
            &absolute,
            absolute.source.trim_start_matches("verdict-corpus:"),
            &mut BTreeMap::new(),
        );
        assert!(
            matches!(&sample.outcome, SampleOutcome::Corpus(population) if population.value().is_some_and(|v| (v - numerator / denominator).abs() < 1e-12)),
            "{}: {:?} {}",
            metric.id,
            sample.outcome,
            sample.detail
        );
    }
    assert_eq!(
        seen, 26,
        "the Rust, TypeScript, Python and Perl verdict/oracle trust rates read the corpus rows"
    );

    // A corpus that cannot be read is not measured, never a perfect rate.
    let mut missing = config
        .metric
        .iter()
        .find(|metric| metric.source.starts_with("verdict-corpus:"))
        .cloned()
        .ok_or("no verdict-corpus metric")?;
    missing.source = "verdict-corpus:no/such/corpus#false_verdict_rate".to_string();
    let sample = verdict_corpus_sample(
        &missing,
        "no/such/corpus#false_verdict_rate",
        &mut BTreeMap::new(),
    );
    assert!(
        matches!(sample.outcome, SampleOutcome::NotMeasured),
        "{:?}",
        sample.outcome
    );
    assert!(
        sample.detail.contains("restore the corpus"),
        "{}",
        sample.detail
    );

    // A corpus whose rows no longer parse is a failed instrument, not a gap.
    let dir = crate::tests::temp_dir("dx-verdict-corpus-bad-row");
    crate::tests::write(
        &dir.join("corpus.json"),
        r#"{"spec": "RIPR-SPEC-0219", "non_claims": []}"#,
    );
    crate::tests::write(&dir.join("cases/a-case.json"), r#"{"case_id": "a-case"}"#);
    crate::tests::write(
        &dir.join("expected/rows/a-case.json"),
        r#"{"case_id": "a-case"}"#,
    );
    let reference = format!("{}#false_verdict_rate", dir.display());
    let sample = verdict_corpus_sample(&missing, &reference, &mut BTreeMap::new());
    assert!(
        matches!(sample.outcome, SampleOutcome::Failed),
        "{:?} {}",
        sample.outcome,
        sample.detail
    );
    Ok(())
}

#[test]
fn spec_example_coverage_resolves_from_the_committed_fixtures() -> Result<(), String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let config = load_config(&committed_config())?;
    let metric = config
        .metric
        .iter()
        .find(|metric| metric.id == "trust.verdict_corpus_spec_example_coverage")
        .cloned()
        .ok_or("trust.verdict_corpus_spec_example_coverage missing")?;
    let reference = metric
        .source
        .strip_prefix("verdict-corpus:")
        .ok_or_else(|| {
            format!(
                "expected a live verdict-corpus source, got {}",
                metric.source
            )
        })?;
    let (dir, pointer) = reference.split_once('#').ok_or("no #pointer")?;
    assert_eq!(
        pointer, "spec_example_coverage.coverage",
        "{}",
        metric.source
    );

    let mut absolute = metric.clone();
    absolute.source = format!("verdict-corpus:{}#{pointer}", root.join(dir).display());
    let sample = verdict_corpus_sample(
        &absolute,
        absolute.source.trim_start_matches("verdict-corpus:"),
        &mut BTreeMap::new(),
    );
    let SampleOutcome::Value(rate) = sample.outcome else {
        return Err(format!(
            "expected a measured coverage rate, got {:?} {}",
            sample.outcome, sample.detail
        ));
    };

    // Independent of the coverage function: the lock lists the covered
    // examples `verdict-corpus check` protects, so a live board reading must
    // report that count as its numerator rather than `not_measured`.
    let lock = fs::read_to_string(root.join(dir).join("spec-examples.lock"))
        .map_err(|err| err.to_string())?;
    let floor = lock
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.trim().starts_with('#'))
        .count();
    assert!(floor > 0, "spec-examples.lock lists no example");
    assert!(
        sample.detail.contains(&format!("{pointer}: {floor}/")),
        "board must report the locked examples as the covered count: {}",
        sample.detail
    );
    assert!(
        rate > 0.0 && rate <= 1.0,
        "coverage rate {rate} from {}",
        sample.detail
    );

    // A corpus without a ledger is a failed instrument, not a silent 0 or 1.
    let isolated = crate::tests::temp_dir("dx-spec-example-coverage-no-ledger");
    crate::tests::write(
        &isolated.join("corpus.json"),
        r#"{"schema_version":"ripr_verdict_corpus.v1","kind":"ripr_verdict_corpus","spec":"RIPR-SPEC-0219","description":"x","label_method":"x","verdict_projection":"x","non_claims":[]}"#,
    );
    fs::create_dir(isolated.join("subjects")).map_err(|err| err.to_string())?;
    fs::create_dir(isolated.join("cases")).map_err(|err| err.to_string())?;
    let missing_ledger = format!("{}#spec_example_coverage.coverage", isolated.display());
    let failed = verdict_corpus_sample(&absolute, &missing_ledger, &mut BTreeMap::new());
    assert!(
        matches!(failed.outcome, SampleOutcome::Failed),
        "{:?} {}",
        failed.outcome,
        failed.detail
    );
    assert!(
        failed.detail.contains("spec-coverage.toml"),
        "{}",
        failed.detail
    );
    Ok(())
}

#[test]
fn file_sources_point_at_committed_receipts() -> Result<(), String> {
    // A `file:` source whose path is missing renders `not_measured` with a
    // restore hint that can never work (#6638 review: the coverage metric
    // pointed at `expected/report.json`, deleted by the rows layout in
    // #6658). Coverage now has a live `verdict-corpus:` producer (#7134).
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let config = load_config(&committed_config())?;
    let mut seen = 0;
    for metric in &config.metric {
        let Some(reference) = metric.source.strip_prefix("file:") else {
            continue;
        };
        seen += 1;
        let (path, _pointer) = reference.split_once('#').unwrap_or((reference, ""));
        if !root.join(path).is_file() {
            return Err(format!(
                "metric `{}` reads `{path}`, which is not a committed file",
                metric.id
            ));
        }
    }
    assert_eq!(seen, 1, "the committed file-backed receipts");
    Ok(())
}

fn admission_subject() -> CheckSubject {
    CheckSubject {
        root: "/tmp/corpus-a".to_string(),
        mode: "draft".to_string(),
        base: "HEAD~1".to_string(),
        head: Some("abc123".to_string()),
        expected_partial: None,
    }
}

fn complete_check_json(findings: usize) -> Value {
    let kind = if findings == 0 {
        "complete_no_findings"
    } else {
        "complete_with_findings"
    };
    let finding_rows: Vec<Value> = (0..findings)
        .map(|index| {
            json!({
                "id": format!("p{index}"),
                "classification": "weakly_exposed",
                "related_tests_total": 1,
                "evidence": []
            })
        })
        .collect();
    json!({
        "schema_version": CHECK_SCHEMA_VERSION,
        "tool": PRODUCER_TOOL,
        "mode": "draft",
        "root": "/tmp/corpus-a",
        "base": "HEAD~1",
        "head": { "source": "commit", "commit": "abc123" },
        "summary": { "findings": findings },
        "findings": finding_rows,
        "analysis_outcome": {
            "analysis_complete": true,
            "outcome": {
                "schema_version": "0.1",
                "kind": kind,
                "identity": {
                    "base_revision": "HEAD~1"
                },
                "counts": {
                    "changed_file_count": 1,
                    "changed_line_count": 1,
                    "candidate_line_count": 1,
                    "probe_count": 1,
                    "finding_count": findings
                },
                "limitations": [],
                "claim_boundary": OUTCOME_CLAIM_BOUNDARY
            }
        }
    })
}

fn repo_sample(metric: &str, outcome: SampleOutcome, detail: String) -> Sample {
    Sample {
        metric: metric.to_string(),
        repo: Some(SampleRepo::named("serde")),
        outcome,
        detail,
    }
}

type WarmRecord = (Vec<Sample>, Option<(usize, Vec<String>)>, Vec<&'static str>);

fn record_pair(
    warmup: Result<MeasuredOutput, String>,
    measured: Result<Vec<MeasuredOutput>, String>,
) -> WarmRecord {
    let mut samples = Vec::new();
    let mut contradictions = None;
    let mut missing = Vec::new();
    let subject = admission_subject();
    record_warm_check(
        &repo_sample,
        &subject,
        warmup,
        measured,
        &mut samples,
        &mut contradictions,
        &mut missing,
    );
    (samples, contradictions, missing)
}

#[cfg(unix)]
fn capture_stub_stdout(stdout: &str) -> Result<MeasuredOutput, String> {
    static STUB_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = crate::tests::temp_dir(&format!(
        "dx-check-admission-stub-{}",
        STUB_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let payload = dir.join("stdout.json");
    let script = dir.join("ripr-stub");
    crate::tests::write(&payload, stdout);
    crate::tests::write(&script, &format!("#!/bin/sh\ncat {}\n", payload.display()));
    use std::os::unix::fs::PermissionsExt as _;
    let mut permissions = std::fs::metadata(&script)
        .map_err(|err| format!("stat stub: {err}"))?
        .permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&script, permissions).map_err(|err| format!("chmod stub: {err}"))?;
    capture_output_measured(
        &script.display().to_string(),
        &[
            "check".to_string(),
            "--format".to_string(),
            "json".to_string(),
        ],
        None,
        &[],
        std::time::Duration::from_secs(5),
        "dx-scoreboard admission stub",
    )
}

fn speed_ms(samples: &[Sample]) -> Option<&Sample> {
    samples
        .iter()
        .find(|sample| sample.metric == "speed.warm_check_ms")
}

fn speed_rss(samples: &[Sample]) -> Option<&Sample> {
    samples
        .iter()
        .find(|sample| sample.metric == "speed.warm_check_peak_rss_mb")
}

fn warm_check_pair(samples: &[Sample]) -> Result<(&Sample, &Sample), String> {
    Ok((
        speed_ms(samples).ok_or("speed.warm_check_ms missing")?,
        speed_rss(samples).ok_or("speed.warm_check_peak_rss_mb missing")?,
    ))
}

/// MINIMAL plus the RSS sibling so a gated report can see both Failed samples.
fn warm_check_gate_config() -> Result<super::Config, String> {
    parse_config(&format!(
        "{MINIMAL}
[[metric]]
id = \"speed.warm_check_peak_rss_mb\"
board = \"speed\"
title = \"Warm check RSS\"
unit = \"MB\"
direction = \"lower_is_better\"
target = 512
regression_pct = 15
regression_floor = 64
runner_dependent = true
source = \"measured\"
per_repo = true
"
    ))
}

fn both_incomplete(ms: &Sample, rss: &Sample) -> bool {
    matches!(ms.outcome, SampleOutcome::Incomplete(_))
        && matches!(rss.outcome, SampleOutcome::Incomplete(_))
}

fn failed_instrument_ids(report: &Value) -> Vec<String> {
    report["gate"]["failed_instruments"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// #7275: `Ok(warmup), Err(capture)` is a broken instrument, not Incomplete
/// warmup timings. `--gate` must fail even with no baseline.
#[test]
fn a_measured_capture_error_fails_both_warm_check_metrics_and_the_gate() -> Result<(), String> {
    let warmup = measured(false, Some(64 * 1024 * 1024));
    let (samples, _, missing) = record_pair(Ok(warmup), Err("pipe drain failed".to_string()));
    let (ms, rss) = warm_check_pair(&samples)?;
    assert!(
        matches!(ms.outcome, SampleOutcome::Failed),
        "measured capture error must not keep warmup duration as Incomplete: {:?}",
        ms.outcome
    );
    assert!(
        matches!(rss.outcome, SampleOutcome::Failed),
        "measured capture error must not keep warmup RSS as Incomplete: {:?}",
        rss.outcome
    );
    assert!(
        ms.detail
            .contains("measured capture failed: pipe drain failed"),
        "{}",
        ms.detail
    );
    assert_eq!(rss.detail, "pipe drain failed");
    assert!(
        missing.contains(&"warm check JSON"),
        "capture error must keep trust incomplete: {missing:?}"
    );

    let config = warm_check_gate_config()?;
    let gated = build_report(
        &config,
        &all_boards(),
        &samples,
        &context("runner-a"),
        None,
        true,
    );
    assert_eq!(gated["gate"]["status"].as_str(), Some("fail"));
    let failed = failed_instrument_ids(&gated);
    assert!(
        failed.contains(&"speed.warm_check_ms".to_string()),
        "{failed:?}"
    );
    assert!(
        failed.contains(&"speed.warm_check_peak_rss_mb".to_string()),
        "{failed:?}"
    );
    Ok(())
}

/// Timeout (warmup timed out → measured run not taken) and an explicit
/// `Ok(None)` stay Incomplete. Incomplete does not fail `--gate` without a
/// baseline — that is why the capture-error arm must be Failed instead.
#[test]
fn timeout_and_unmeasured_second_run_stay_incomplete() -> Result<(), String> {
    let timed_out = measured(true, Some(64 * 1024 * 1024));
    let (timeout_samples, _, _) = record_pair(Ok(timed_out), Ok(vec![]));
    let (timeout_ms, timeout_rss) = warm_check_pair(&timeout_samples)?;
    assert!(
        both_incomplete(timeout_ms, timeout_rss),
        "timeout must stay Incomplete, got {:?} / {:?}",
        timeout_ms.outcome,
        timeout_rss.outcome
    );
    assert!(
        timeout_ms.detail.contains("measured run not taken"),
        "{}",
        timeout_ms.detail
    );

    let warmup = measured(false, Some(64 * 1024 * 1024));
    let (skipped_samples, _, _) = record_pair(Ok(warmup), Ok(vec![]));
    let (skipped_ms, skipped_rss) = warm_check_pair(&skipped_samples)?;
    assert!(
        both_incomplete(skipped_ms, skipped_rss),
        "measured run not taken must stay Incomplete, got {:?} / {:?}",
        skipped_ms.outcome,
        skipped_rss.outcome
    );
    assert!(
        skipped_ms.detail.contains("measured run not taken"),
        "{}",
        skipped_ms.detail
    );

    let config = warm_check_gate_config()?;
    let gated = build_report(
        &config,
        &all_boards(),
        &skipped_samples,
        &context("runner-a"),
        None,
        true,
    );
    assert_eq!(
        gated["gate"]["status"].as_str(),
        Some("no_baseline"),
        "Incomplete without a baseline must not fail --gate: {}",
        gated["gate"]
    );
    assert!(
        failed_instrument_ids(&gated).is_empty(),
        "{}",
        gated["gate"]
    );
    Ok(())
}

#[test]
fn restoring_the_permissive_predicate_admits_empty_json() {
    let subject = admission_subject();
    assert!(permissive_json_exit_zero(false, true, "{}"));
    assert!(permissive_json_exit_zero(false, true, "null"));
    assert!(!admit_check_document(&json!({}), &subject).is_complete());
    assert!(!admit_check_document(&json!(null), &subject).is_complete());
}

#[cfg(unix)]
#[test]
fn an_injected_empty_json_child_cannot_beat_a_valid_warm_baseline() -> Result<(), String> {
    let empty = capture_stub_stdout("{}")?;
    assert!(
        permissive_json_exit_zero(empty.output.timed_out, true, &empty.output.stdout),
        "the old predicate must still accept the injected child so the discriminator is live"
    );
    let (samples, contradictions, missing) =
        record_pair(Ok(empty), Ok(vec![capture_stub_stdout("{}")?]));
    let warm = speed_ms(&samples).ok_or("warm check sample missing")?;
    assert!(
        matches!(warm.outcome, SampleOutcome::Incomplete(_)),
        "empty JSON must keep raw timing as incomplete, got {:?}",
        warm.outcome
    );
    assert!(
        contradictions.is_none(),
        "invalid JSON must not contribute a contradiction count: {contradictions:?}"
    );
    assert!(
        missing.contains(&"warm check JSON"),
        "invalid JSON must keep trust incomplete: {missing:?}"
    );

    let config = parse_config(MINIMAL)?;
    let baseline = build_report(
        &config,
        &all_boards(),
        &[sample(
            "speed.warm_check_ms",
            Some("serde"),
            SampleOutcome::Value(8_000.0),
        )],
        &pinned_context("runner-a", &["serde"]),
        None,
        false,
    );
    let rejected = build_report(
        &config,
        &all_boards(),
        &samples,
        &pinned_context("runner-a", &["serde"]),
        Some(&baseline),
        true,
    );
    assert_eq!(rejected["gate"]["status"].as_str(), Some("fail"));
    assert!(
        render_markdown(&rejected).contains("incomplete")
            || gate_failure_message(&rejected).contains("did not complete"),
        "{}",
        render_markdown(&rejected)
    );

    let permissive = build_report(
        &config,
        &all_boards(),
        &[sample(
            "speed.warm_check_ms",
            Some("serde"),
            SampleOutcome::Value(5.0),
        )],
        &pinned_context("runner-a", &["serde"]),
        Some(&baseline),
        true,
    );
    assert!(
        matches!(
            permissive["gate"]["status"].as_str(),
            Some("pass" | "pass_with_gaps")
        ),
        "the old Value(5) admission would beat the baseline; the new predicate must not: {}",
        permissive["gate"]["status"]
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_valid_complete_child_is_admitted_as_warm_success() -> Result<(), String> {
    let stdout = complete_check_json(1).to_string();
    let (samples, contradictions, missing) = record_pair(
        Ok(capture_stub_stdout(&stdout)?),
        Ok(vec![capture_stub_stdout(&stdout)?]),
    );
    let warm = speed_ms(&samples).ok_or("warm check sample missing")?;
    assert!(
        matches!(warm.outcome, SampleOutcome::Value(_)),
        "{:?} {}",
        warm.outcome,
        warm.detail
    );
    assert!(missing.is_empty(), "{missing:?}");
    assert_eq!(contradictions.as_ref().map(|(count, _)| *count), Some(0));
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_failed_warmup_does_not_establish_a_warm_population() -> Result<(), String> {
    let empty = capture_stub_stdout("{}")?;
    let valid = capture_stub_stdout(&complete_check_json(1).to_string())?;
    let (samples, _, _) = record_pair(Ok(empty), Ok(vec![valid]));
    let warm = speed_ms(&samples).ok_or("warm check sample missing")?;
    assert!(
        matches!(warm.outcome, SampleOutcome::Incomplete(_)),
        "{:?}",
        warm.outcome
    );
    assert!(
        warm.detail
            .contains("warm-up did not establish a valid warm population"),
        "{}",
        warm.detail
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_complete_empty_workload_is_admitted() -> Result<(), String> {
    let stdout = complete_check_json(0).to_string();
    let (samples, _, missing) = record_pair(
        Ok(capture_stub_stdout(&stdout)?),
        Ok(vec![capture_stub_stdout(&stdout)?]),
    );
    let warm = speed_ms(&samples).ok_or("warm check sample missing")?;
    assert!(
        matches!(warm.outcome, SampleOutcome::Value(_)),
        "{:?} {}",
        warm.outcome,
        warm.detail
    );
    assert!(missing.is_empty(), "{missing:?}");
    Ok(())
}

#[cfg(unix)]
#[test]
fn an_incomplete_check_document_cannot_clean_trust() -> Result<(), String> {
    let warmup = complete_check_json(1).to_string();
    let mut incomplete = complete_check_json(1);
    incomplete["analysis_outcome"]["analysis_complete"] = json!(false);
    incomplete["analysis_outcome"]["outcome"]["kind"] = json!("partial_with_limitations");
    let (samples, contradictions, missing) = record_pair(
        Ok(capture_stub_stdout(&warmup)?),
        Ok(vec![capture_stub_stdout(&incomplete.to_string())?]),
    );
    let warm = speed_ms(&samples).ok_or("warm check sample missing")?;
    assert!(
        matches!(warm.outcome, SampleOutcome::Incomplete(_)),
        "{:?}",
        warm.outcome
    );
    assert!(
        contradictions.is_none(),
        "rejected analysis must not contribute a contradiction count: {contradictions:?}"
    );
    assert!(
        missing.contains(&"warm check JSON"),
        "rejected analysis must keep trust incomplete: {missing:?}"
    );
    Ok(())
}

#[test]
fn truncated_findings_keep_speed_and_hold_trust() {
    let mut document = complete_check_json(1);
    document["run_limitations"] = json!([{
        "category": "limited_findings_bound",
        "run_status": "limited_findings_bound"
    }]);
    let subject = admission_subject();
    let admission = admit_check_document(&document, &subject);
    assert!(
        matches!(
            admission,
            CheckAdmission::Complete {
                rendering_truncated: true,
                ..
            }
        ),
        "expected complete-with-truncation, got {admission:?}"
    );
    assert!(
        scan_check_contradictions(&document).is_err_and(|err| err.contains("rendering prefix"))
    );
}

fn argv_mode(args: &[String]) -> Option<&str> {
    args.windows(2)
        .find_map(|pair| (pair[0] == "--mode").then_some(pair[1].as_str()))
}

fn mode_mismatch(actual: &str, expected: &str) -> String {
    format!("producer mode `{actual}` does not match expected `{expected}`")
}

fn complete_for(subject: &CheckSubject) -> Value {
    let mut document = complete_check_json(0);
    document["mode"] = json!(&subject.mode);
    document["root"] = json!(&subject.root);
    document["base"] = json!(&subject.base);
    if let Some(head) = &subject.head {
        document["head"] = json!({ "source": "commit", "commit": head });
    }
    document["analysis_outcome"]["outcome"]["identity"]["base_revision"] = json!(&subject.base);
    document
}

fn warm_check_mode_checkout(
    label: &str,
    ripr_toml: Option<&str>,
) -> Result<(PathBuf, String), String> {
    let dir = crate::tests::temp_dir(label);
    crate::tests::write(
        &dir.join("Cargo.toml"),
        "[package]\nname = \"dx-warm-check-mode\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    crate::tests::write(&dir.join("src/lib.rs"), "pub fn n() -> u8 { 1 }\n");
    let git = |args: &[&str]| super::measure::git(Some(&dir), args);
    git(&["init", "--quiet"])?;
    git(&["config", "core.autocrlf", "false"])?;
    git(&["config", "user.name", "t"])?;
    git(&["config", "user.email", "t@t"])?;
    git(&["config", "commit.gpgsign", "false"])?;
    fs::write(dir.join(".git/info/exclude"), "/target/\n").map_err(|err| err.to_string())?;
    git(&["add", "Cargo.toml", "src/lib.rs"])?;
    git(&["commit", "--quiet", "-m", "a"])?;
    crate::tests::write(&dir.join("src/lib.rs"), "pub fn n() -> u8 { 2 }\n");
    git(&["add", "src/lib.rs"])?;
    git(&["commit", "--quiet", "-m", "b"])?;
    if let Some(text) = ripr_toml {
        crate::tests::write(&dir.join("ripr.toml"), text);
    }
    let head = git(&["rev-parse", "HEAD"])?.trim().to_string();
    if head.is_empty() {
        return Err("empty HEAD".to_string());
    }
    Ok((dir, head))
}

fn scoreboard_test_ripr_binary() -> Result<String, String> {
    if let Some(path) = crate::test_binary::packed_ripr_binary()? {
        return Ok(path);
    }
    static BINARY: std::sync::OnceLock<Result<String, String>> = std::sync::OnceLock::new();
    BINARY.get_or_init(prepared_product::binary).clone()
}

fn build_scoreboard_ripr() -> Result<String, String> {
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace = crate::repo_root()?;
    let mut envs = Vec::new();
    let mut args = Vec::from(
        [
            "build",
            "-p",
            "ripr",
            "--bin",
            "ripr",
            "--message-format=json-render-diagnostics",
        ]
        .map(String::from),
    );
    let target;
    let config;
    if std::env::var_os(crate::reports::FIXTURE_BINARY_ISOLATE_ENV)
        .is_some_and(|value| value == "1")
    {
        // Both tests need the default CLI. Reuse the fixture producer's final
        // and intermediate output directories even if the suite overrides them.
        let environment = consumer_checkout::consumer_cargo_environment(
            &workspace,
            std::env::var_os("CARGO_TARGET_DIR").map(|dir| package.join(dir)),
        )?;
        target = PathBuf::from(&environment[0].1);
        let dir = crate::path_to_utf8(&target, "scoreboard fixture target")?;
        envs.push(("CARGO_TARGET_DIR", dir));
        if dir.contains(['{', '}']) {
            // A --config file resolves relative paths from its grandparent
            // after template expansion. Keep the literal parent out of the
            // template, and retain Cargo's exact (dot-free) intermediate path.
            fs::create_dir_all(&target).map_err(|err| err.to_string())?;
            config = tempfile::NamedTempFile::new_in(&target)
                .map_err(|err| err.to_string())?
                .into_temp_path();
            let leaf = target
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or("missing private fixture target name")?;
            let value = toml::Value::String(leaf.to_owned());
            fs::write(&config, format!("[build]\nbuild-dir = {value}\n"))
                .map_err(|err| err.to_string())?;
            args.extend([
                "--config".into(),
                crate::path_to_utf8(&config, "scoreboard Cargo config")?.into(),
            ]);
        } else {
            envs.push(("CARGO_BUILD_BUILD_DIR", dir));
        }
    }
    let output =
        crate::run::capture_process_output_in("cargo", &args, Some(package), &[], &[], &envs)
            .map_err(|err| err.message)?;
    scoreboard_ripr_artifact(
        &String::from_utf8_lossy(&output),
        &workspace.join("crates/ripr/Cargo.toml"),
    )
}

fn scoreboard_ripr_artifact(output: &str, manifest: &Path) -> Result<String, String> {
    let manifest = manifest
        .canonicalize()
        .map_err(|err| format!("resolve ripr manifest: {err}"))?;
    let mut executables = Vec::new();
    for line in output.lines() {
        let message: Value = serde_json::from_str(line)
            .map_err(|err| format!("invalid scoreboard Cargo message: {err}"))?;
        if message["reason"] != "compiler-artifact"
            || message["target"]["name"] != "ripr"
            || message["target"]["kind"] != json!(["bin"])
            || message["profile"]["test"] != false
        {
            continue;
        }
        let path = message["manifest_path"]
            .as_str()
            .ok_or("Cargo omitted the ripr manifest path")?;
        if Path::new(path)
            .canonicalize()
            .map_err(|err| format!("resolve Cargo manifest {path}: {err}"))?
            != manifest
        {
            continue;
        }
        let executable = message["executable"]
            .as_str()
            .ok_or("Cargo omitted the ripr executable")?;
        executables.push(PathBuf::from(executable));
    }
    match executables.as_slice() {
        [path] if path.is_absolute() && path.is_file() => {
            let path = path
                .canonicalize()
                .map_err(|err| format!("resolve Cargo executable {}: {err}", path.display()))?;
            crate::path_to_utf8(&path, "scoreboard Cargo executable").map(str::to_owned)
        }
        _ => Err(format!(
            "expected one existing absolute executable for the workspace ripr bin, got {executables:?}"
        )),
    }
}

fn run_measured_check(args: &[String], cache: &Path) -> Result<MeasuredOutput, String> {
    run_measured_check_with_binary(&scoreboard_test_ripr_binary()?, args, cache)
}

fn run_measured_check_with_binary(
    binary: &str,
    args: &[String],
    cache: &Path,
) -> Result<MeasuredOutput, String> {
    let cache_text = cache.display().to_string();
    capture_output_measured(
        binary,
        args,
        None,
        &[("RIPR_CACHE_DIR", cache_text.as_str())],
        std::time::Duration::from_mins(2),
        "dx-scoreboard warm-check mode binding",
    )
}

fn produced_check_json(measured: &MeasuredOutput) -> Result<Value, String> {
    if measured.output.timed_out {
        return Err(format!(
            "check timed out; stderr:\n{}",
            measured.output.stderr
        ));
    }
    if measured.output.stderr.contains("unknown mode") {
        return Err(format!(
            "CLI rejected --mode; stderr:\n{}",
            measured.output.stderr
        ));
    }
    serde_json::from_str(measured.output.stdout.trim()).map_err(|err| {
        format!(
            "check stdout is not JSON ({err}); status={:?}; stderr:\n{}\nstdout:\n{}",
            measured.output.status, measured.output.stderr, measured.output.stdout
        )
    })
}

fn record_with_subject(
    subject: &CheckSubject,
    warmup: Result<MeasuredOutput, String>,
    measured: Result<Vec<MeasuredOutput>, String>,
) -> WarmRecord {
    let mut samples = Vec::new();
    let mut contradictions = None;
    let mut missing = Vec::new();
    record_warm_check(
        &repo_sample,
        subject,
        warmup,
        measured,
        &mut samples,
        &mut contradictions,
        &mut missing,
    );
    (samples, contradictions, missing)
}

/// #7273: the measured argv and the admission subject name the same draft
/// mode by construction. The pre-repair argv is retained so restoring it
/// fails this discriminator without a real checkout.
#[test]
fn warm_check_args_and_subject_share_an_explicit_draft_mode() {
    let args = warm_check_args("/tmp/corpus-a", "HEAD~1");
    let subject = warm_check_subject(
        "/tmp/corpus-a".to_string(),
        "HEAD~1".to_string(),
        Some("abc123".to_string()),
    );
    assert_eq!(argv_mode(&args), Some(WARM_CHECK_MODE));
    assert_eq!(subject.mode, WARM_CHECK_MODE);
    assert_eq!(argv_mode(&args), Some(subject.mode.as_str()));
    assert_ne!(
        args,
        check_args_without_explicit_mode("/tmp/corpus-a", "HEAD~1"),
        "restoring the pre-#7273 argv (no --mode) must fail this discriminator"
    );
    assert!(
        admit_check_document(&complete_for(&subject), &subject).is_complete(),
        "a complete draft document must still admit against the production subject"
    );
}

/// Production-path: a checkout `ripr.toml` with a non-draft mode cannot
/// retarget the measured command. A no-config checkout still admits as
/// draft. Changing only `check_args` or only the subject string fails.
#[test]
fn a_non_draft_checkout_config_still_produces_a_draft_warm_check_sample() -> Result<(), String> {
    let binary = scoreboard_test_ripr_binary()?;
    let help = capture_output_measured(
        &binary,
        &["check".to_string(), "--help".to_string()],
        None,
        &[],
        std::time::Duration::from_secs(15),
        "dx-scoreboard confirm check --mode is accepted",
    )?;
    let help_text = format!("{}\n{}", help.output.stdout, help.output.stderr);
    assert!(
        help_text.contains("--mode") && help_text.contains("draft"),
        "ripr check must accept --mode draft; help was:\n{help_text}"
    );

    let (fast_root, fast_head) = warm_check_mode_checkout(
        "dx-warm-check-mode-fast",
        Some("[analysis]\nmode = \"fast\"\n"),
    )?;
    let fast_root_text = fast_root.display().to_string();
    let fast_cache = fast_root.join("target/ripr/cache-fast");
    let fast_subject = warm_check_subject(
        fast_root_text.clone(),
        "HEAD~1".to_string(),
        Some(fast_head),
    );
    let production_args = warm_check_args(&fast_root_text, "HEAD~1");
    assert_eq!(argv_mode(&production_args), Some(WARM_CHECK_MODE));

    let fast_with_flag = run_measured_check(&production_args, &fast_cache)?;
    let fast_with_flag_json = produced_check_json(&fast_with_flag)?;
    assert_eq!(
        fast_with_flag_json["mode"].as_str(),
        Some(WARM_CHECK_MODE),
        "explicit --mode draft must override [analysis].mode = \"fast\"; got {}",
        fast_with_flag_json
    );
    let fast_admission = admit_check_document(&fast_with_flag_json, &fast_subject);
    assert!(
        !fast_admission
            .reason()
            .contains(&mode_mismatch("fast", WARM_CHECK_MODE)),
        "a complete sample must not be rejected as the wrong subject: {}",
        fast_admission.reason()
    );
    assert!(
        admit_check_document(&complete_for(&fast_subject), &fast_subject).is_complete(),
        "a complete draft document for this checkout must admit"
    );

    let (samples, _, _) = record_with_subject(
        &fast_subject,
        Ok(fast_with_flag),
        Ok(vec![run_measured_check(&production_args, &fast_cache)?]),
    );
    let warm = speed_ms(&samples).ok_or("warm check sample missing")?;
    match &warm.outcome {
        SampleOutcome::Value(_) => {}
        SampleOutcome::Incomplete(_) => {
            assert!(
                !warm
                    .detail
                    .contains(&mode_mismatch("fast", WARM_CHECK_MODE)),
                "incomplete must name a non-mode reason, got {}",
                warm.detail
            );
        }
        other => {
            return Err(format!(
                "expected Value or Incomplete for an explicit-draft run, got {other:?} {}",
                warm.detail
            ));
        }
    }

    let (plain_root, plain_head) = warm_check_mode_checkout("dx-warm-check-mode-plain", None)?;
    let plain_root_text = plain_root.display().to_string();
    let plain_cache = plain_root.join("target/ripr/cache-plain");
    let plain_subject = warm_check_subject(
        plain_root_text.clone(),
        "HEAD~1".to_string(),
        Some(plain_head),
    );
    let plain_json = produced_check_json(&run_measured_check(
        &warm_check_args(&plain_root_text, "HEAD~1"),
        &plain_cache,
    )?)?;
    assert_eq!(
        plain_json["mode"].as_str(),
        Some(WARM_CHECK_MODE),
        "a checkout without analysis-mode config must still emit draft; got {plain_json}"
    );
    assert!(
        !admit_check_document(&plain_json, &plain_subject)
            .reason()
            .contains(&mode_mismatch("fast", WARM_CHECK_MODE)),
        "{}",
        admit_check_document(&plain_json, &plain_subject).reason()
    );
    assert!(admit_check_document(&complete_for(&plain_subject), &plain_subject).is_complete());

    let legacy_args = check_args_without_explicit_mode(&fast_root_text, "HEAD~1");
    assert_eq!(argv_mode(&legacy_args), None);
    let legacy_json = produced_check_json(&run_measured_check(&legacy_args, &fast_cache)?)?;
    assert_eq!(
        legacy_json["mode"].as_str(),
        Some("fast"),
        "without --mode the producer must inherit [analysis].mode = \"fast\"; got {legacy_json}"
    );
    let legacy_admission = admit_check_document(&legacy_json, &fast_subject);
    assert!(
        !legacy_admission.is_complete(),
        "a fast document must not admit against the draft subject"
    );
    assert!(
        legacy_admission
            .reason()
            .contains(&mode_mismatch("fast", WARM_CHECK_MODE)),
        "expected wrong-subject rejection, got {}",
        legacy_admission.reason()
    );

    let mut wrong_subject = fast_subject.clone();
    wrong_subject.mode = "fast".to_string();
    let draft_document = complete_for(&fast_subject);
    assert!(
        !admit_check_document(&draft_document, &wrong_subject).is_complete(),
        "changing only the subject mode must fail admission"
    );
    assert!(
        admit_check_document(&draft_document, &wrong_subject)
            .reason()
            .contains(&mode_mismatch(WARM_CHECK_MODE, "fast")),
        "{}",
        admit_check_document(&draft_document, &wrong_subject).reason()
    );
    Ok(())
}

#[test]
fn ingested_first_run_rows_name_the_ripr_build_and_install_route() -> Result<(), String> {
    let row = |ripr: &str, step: &str| {
        format!(
            r#"{{"schema":"first_run_row.v1","ripr":"{ripr}","case":"_setup","step":"{step}","metric":"secs","value":40.0,"budget":null,"better":"lower"}}"#
        )
    };
    let published = parse_ingest_text(&row("ripr 0.10.0", "install_published"))?;
    assert_eq!(
        ingested_identity(&published),
        Some((
            "ripr 0.10.0".to_string(),
            "cargo install ripr --locked".to_string()
        ))
    );
    let archive = parse_ingest_text(&row("ripr 0.10.0", "install_archive"))?;
    assert_eq!(
        ingested_identity(&archive),
        Some((
            "ripr 0.10.0".to_string(),
            "prebuilt release archive".to_string()
        ))
    );
    // Without an install step the route is unknown, so no identity is invented.
    let walk_only = parse_ingest_text(&row("ripr 0.10.0", "check"))?;
    assert_eq!(ingested_identity(&walk_only), None);
    Ok(())
}

#[test]
fn ingested_receipt_and_failed_install_identities() -> Result<(), String> {
    let receipt = |ripr: &str, step: &str| {
        json!({
            "schema_version": FIRST_RUN_SCHEMA_VERSION,
            "ripr": ripr,
            "binary": "/tmp/run-specific/ripr",
            "setup": [{"step": step, "secs": 3.0}],
            "cases": [],
        })
    };
    assert_eq!(
        ingested_identity(&receipt("ripr 0.10.0", "install_archive")),
        Some((
            "ripr 0.10.0".to_string(),
            "prebuilt release archive".to_string()
        ))
    );
    // A failed install writes `unavailable`, which names no ripr.
    assert_eq!(
        ingested_identity(&receipt("unavailable", "install_published")),
        None
    );
    Ok(())
}

#[test]
fn ingested_identity_fills_an_empty_context_and_never_replaces_a_measured_one() -> Result<(), String>
{
    let dir = crate::tests::temp_dir("dx-ingested-identity");
    let unusable = dir.join("walk-only.jsonl");
    let usable = dir.join("rows.jsonl");
    let row = |step: &str| {
        format!(
            r#"{{"schema":"first_run_row.v1","ripr":"ripr 0.10.0","case":"_setup","step":"{step}","metric":"secs","value":40.0,"budget":null,"better":"lower"}}"#
        )
    };
    fs::write(&unusable, row("check")).map_err(|err| err.to_string())?;
    fs::write(&usable, row("install_published")).map_err(|err| err.to_string())?;
    let files = [dir.join("missing.jsonl"), unusable, usable];

    let mut empty = RunContext::default();
    record_ingested_identity(&mut empty, &files);
    assert_eq!(empty.analyzer_version, "ripr 0.10.0");
    assert_eq!(empty.binary, "cargo install ripr --locked");

    let mut measured = RunContext {
        analyzer_version: "ripr 0.11.0".to_string(),
        binary: "target/release/ripr".to_string(),
        ..RunContext::default()
    };
    record_ingested_identity(&mut measured, &files);
    assert_eq!(measured.analyzer_version, "ripr 0.11.0");
    assert_eq!(measured.binary, "target/release/ripr");

    let mut partial = RunContext {
        binary: "target/release/ripr".to_string(),
        ..RunContext::default()
    };
    record_ingested_identity(&mut partial, &files);
    assert!(partial.analyzer_version.is_empty());
    assert_eq!(partial.binary, "target/release/ripr");
    Ok(())
}

/// #10183: the committed agent-as-user receipt is judged against
/// `agent-baseline.json` by the required Rust gate, so a receipt commit that
/// lengthens the agent's path, leaves more non-exposed verdicts or adds
/// white-box tests fails before merge. The 2026-10-04 receipt is the negative
/// control: it is worse than the baseline on three metrics.
const COMMITTED_AGENT_RECEIPT: &str =
    include_str!("../../../../metrics/public-proof/agent-as-user.json");

fn agent_baseline() -> Result<Value, String> {
    check_baseline(
        serde_json::from_str(include_str!(
            "../../../../metrics/dx-scoreboard/agent-baseline.json"
        ))
        .map_err(|err| err.to_string())?,
    )
}

fn agent_gate_report(receipt: &Value) -> Result<Value, String> {
    let config = load_config(&committed_config())?;
    let samples = parse_ingest(receipt, &config)?;
    let boards = vec!["agent".to_string()];
    Ok(build_report(
        &config,
        &boards,
        &samples,
        &context("local"),
        Some(&agent_baseline()?),
        true,
    ))
}

/// A metric the receipt stops reporting is `not_measured`, which the generic
/// gate lists as uncompared and does not fail. Every baseline-measured metric
/// must therefore keep the same repositories in the current report; metrics
/// the baseline never measured (stale re-checks, stub calls) stay exempt.
fn agent_coverage_gaps(report: &Value, baseline: &Value) -> Vec<String> {
    let repos = |row: &Value| -> Vec<String> {
        let mut found: Vec<String> = row["samples"]
            .as_array()
            .map(|samples| {
                samples
                    .iter()
                    .map(|sample| sample["repo"].as_str().unwrap_or("-").to_string())
                    .collect()
            })
            .unwrap_or_default();
        found.sort();
        found
    };
    let mut gaps = Vec::new();
    for base in baseline["metrics"].as_array().into_iter().flatten() {
        let Some(id) = base["id"].as_str().filter(|id| id.starts_with("agent.")) else {
            continue;
        };
        if base["status"].as_str() == Some("not_measured") {
            continue;
        }
        match metric(report, id) {
            Ok(row) if repos(row) == repos(base) => {}
            Ok(row) => gaps.push(format!(
                "{id}: samples {:?}, baseline {:?}",
                repos(row),
                repos(base)
            )),
            Err(err) => gaps.push(err),
        }
    }
    gaps
}

fn committed_agent_receipt() -> Result<Value, String> {
    serde_json::from_str(COMMITTED_AGENT_RECEIPT).map_err(|err| err.to_string())
}

/// The check the committed receipt must pass: the gate passes and no
/// baseline-measured metric or repository is missing. A missing sample is an
/// `Err` here, never a pass, even though the generic gate only lists it as
/// uncompared.
fn agent_receipt_check(receipt: &Value) -> Result<(), String> {
    let report = agent_gate_report(receipt)?;
    // Both passing statuses are passes for this check; `pass_with_gaps`
    // names missing evidence in the headline without failing the gate.
    if !matches!(
        report["gate"]["status"].as_str(),
        Some("pass" | "pass_with_gaps")
    ) {
        return Err(gate_failure_message(&report));
    }
    let gaps = agent_coverage_gaps(&report, &agent_baseline()?);
    if gaps.is_empty() {
        Ok(())
    } else {
        Err(format!("receipt lost baseline coverage: {gaps:?}"))
    }
}

#[test]
fn committed_agent_receipt_does_not_regress_the_agent_baseline() -> Result<(), String> {
    agent_receipt_check(&committed_agent_receipt()?)
}

/// Deleting a measured metric, or one repository's sample of it, must fail
/// the receipt check (not merely be listed), for every size metric and the
/// agent-format gap count.
#[test]
fn agent_receipt_check_fails_when_a_measured_sample_disappears() -> Result<(), String> {
    for id in [
        "agent.check_bytes_human",
        "agent.check_bytes_agent_format",
        "agent.check_bytes_json",
        "agent.agent_format_gaps_before_fix",
    ] {
        let mut whole = committed_agent_receipt()?;
        let rows = whole["metrics"].as_array_mut().ok_or("no metrics")?;
        rows.retain(|row| row["id"].as_str() != Some(id));
        let err = agent_receipt_check(&whole)
            .err()
            .ok_or_else(|| format!("dropping {id} passed the receipt check"))?;
        assert!(err.contains(id), "{id} not named in: {err}");

        let mut one = committed_agent_receipt()?;
        let rows = one["metrics"].as_array_mut().ok_or("no metrics")?;
        rows.retain(|row| {
            !(row["id"].as_str() == Some(id) && row["repo"].as_str() == Some("humantime"))
        });
        let err = agent_receipt_check(&one)
            .err()
            .ok_or_else(|| format!("dropping {id} for humantime passed the receipt check"))?;
        assert!(err.contains(id), "{id} not named in: {err}");
    }
    Ok(())
}

#[test]
fn agent_gate_fails_the_receipt_from_before_the_rerun() -> Result<(), String> {
    let old: Value = serde_json::from_str(include_str!(
        "../../../../benchmarks/dx_scoreboard/testdata/10183-agent-receipt-2026-10-04.json"
    ))
    .map_err(|err| err.to_string())?;
    let report = agent_gate_report(&old)?;
    assert_eq!(report["gate"]["status"].as_str(), Some("fail"));
    let message = gate_failure_message(&report);
    for id in [
        "agent.ripr_commands_to_fix",
        "agent.tool_steps_to_fix",
        "agent.white_box_tests_to_satisfy_ripr",
    ] {
        assert!(message.contains(id), "{id} not named in: {message}");
    }
    Ok(())
}

/// Copy of the committed receipt with one repo's `id` value replaced.
fn agent_receipt_with_value(id: &str, repo: &str, value: f64) -> Result<Value, String> {
    let mut receipt = committed_agent_receipt()?;
    let row = receipt["metrics"]
        .as_array_mut()
        .and_then(|rows| {
            rows.iter_mut()
                .find(|row| row["id"].as_str() == Some(id) && row["repo"].as_str() == Some(repo))
        })
        .ok_or_else(|| format!("receipt has no {id} for {repo}"))?;
    row["value"] = json!(value);
    Ok(receipt)
}

fn agent_receipt_value(id: &str, repo: &str) -> Result<f64, String> {
    committed_agent_receipt()?["metrics"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["id"].as_str() == Some(id) && row["repo"].as_str() == Some(repo))
        .and_then(|row| row["value"].as_f64())
        .ok_or_else(|| format!("receipt has no {id} for {repo}"))
}

/// #11816: output size per command is gated per format against the prior
/// receipt. Growth up to the margin (the larger of `regression_pct` percent
/// and `regression_floor` bytes, read from the committed config) passes, one
/// byte more fails and names the metric and repository, and shrinking never
/// fails. `--format agent` carries the tightest margin.
#[test]
fn agent_gate_fails_when_command_output_grows_past_its_margin() -> Result<(), String> {
    let config = load_config(&committed_config())?;
    for (id, repo) in [
        ("agent.check_bytes_agent_format", "bytesize"),
        ("agent.check_bytes_agent_format", "humantime"),
        ("agent.check_bytes_agent_format", "semver"),
        ("agent.check_bytes_human", "bytesize"),
        ("agent.check_bytes_json", "semver"),
    ] {
        let def = config
            .metric
            .iter()
            .find(|def| def.id == id)
            .ok_or_else(|| format!("{id} not configured"))?;
        let base = agent_receipt_value(id, repo)?;
        let slack = (base * def.regression_pct / 100.0).max(def.regression_floor);

        let at_margin = agent_gate_report(&agent_receipt_with_value(id, repo, base + slack)?)?;
        assert_eq!(
            at_margin["gate"]["status"].as_str(),
            Some("pass"),
            "{id} {repo}: growth equal to the margin must pass: {}",
            gate_failure_message(&at_margin)
        );

        let over = agent_gate_report(&agent_receipt_with_value(id, repo, base + slack + 1.0)?)?;
        assert_eq!(
            over["gate"]["status"].as_str(),
            Some("fail"),
            "{id} {repo}: growth past the margin must fail"
        );
        let message = gate_failure_message(&over);
        assert!(message.contains(id), "{id} not named in: {message}");
        assert!(message.contains(repo), "{repo} not named in: {message}");

        let smaller = agent_gate_report(&agent_receipt_with_value(id, repo, 1.0)?)?;
        assert_eq!(smaller["gate"]["status"].as_str(), Some("pass"), "{id}");
    }
    Ok(())
}

/// The committed byte metrics are measurements, not placeholders: all three
/// formats on all three pinned targets, and the compact format is smaller than
/// the human one it is meant to replace for an agent.
#[test]
fn committed_agent_receipt_records_bytes_for_every_format_and_target() -> Result<(), String> {
    for repo in ["bytesize", "humantime", "semver"] {
        let human = agent_receipt_value("agent.check_bytes_human", repo)?;
        let agent = agent_receipt_value("agent.check_bytes_agent_format", repo)?;
        let json_bytes = agent_receipt_value("agent.check_bytes_json", repo)?;
        assert!(agent > 0.0, "{repo}: agent-format bytes not measured");
        assert!(
            agent < human,
            "{repo}: agent {agent} not under human {human}"
        );
        assert!(json_bytes > 0.0, "{repo}: json bytes not measured");
    }
    Ok(())
}

/// Dropping evidence passes the generic gate, so the coverage check is the
/// control: each ratcheted metric, and one repository's sample of a per-repo
/// metric, must be reported as lost.
#[test]
fn agent_coverage_check_names_dropped_metrics_and_samples() -> Result<(), String> {
    let baseline = agent_baseline()?;
    for id in [
        "agent.ripr_commands_to_fix",
        "agent.tool_steps_to_fix",
        "agent.false_weak_findings_after_fix",
        "agent.white_box_tests_to_satisfy_ripr",
        "agent.check_bytes_human",
        "agent.check_bytes_agent_format",
        "agent.check_bytes_json",
    ] {
        let mut receipt = committed_agent_receipt()?;
        let rows = receipt["metrics"].as_array_mut().ok_or("no metrics")?;
        rows.retain(|row| row["id"].as_str() != Some(id));
        let report = agent_gate_report(&receipt)?;
        let gaps = agent_coverage_gaps(&report, &baseline);
        assert!(
            gaps.iter().any(|gap| gap.starts_with(id)),
            "dropping {id} was not reported: {gaps:?}"
        );
    }

    let mut receipt = committed_agent_receipt()?;
    let rows = receipt["metrics"].as_array_mut().ok_or("no metrics")?;
    let at = rows
        .iter()
        .position(|row| row["id"].as_str() == Some("agent.tool_steps_to_fix"))
        .ok_or("no tool steps row")?;
    rows.remove(at);
    let gaps = agent_coverage_gaps(&agent_gate_report(&receipt)?, &baseline);
    assert!(
        gaps.iter()
            .any(|gap| gap.starts_with("agent.tool_steps_to_fix")),
        "dropping one repository's sample was not reported: {gaps:?}"
    );
    Ok(())
}

/// The nightly `first-run-main` job gates the committed
/// `first-run-main-baseline.json` against the rows `cargo xtask first-run`
/// writes. This runs the same comparison on rows built here, so a baseline
/// refresh or a converter change cannot silently stop failing the lane (#9276).
///
/// The baseline records the honest state (#11519): all three pinned crates end
/// `static_unknown`. The earlier "3 of 3 exposed" was `verdict_of` reading the
/// `exposed/weak` legend prose, and the semver and bytesize abstentions are
/// spec-defined (RIPR-SPEC-0158 example 12). The lane therefore fails a walk
/// whose `check` output outgrows the read budget.
#[test]
fn first_run_main_gate_fails_a_walk_that_outgrows_its_budget() -> Result<(), String> {
    let config = load_config(&committed_config())?;
    let baseline = check_baseline(
        serde_json::from_str(include_str!(
            "../../../../metrics/dx-scoreboard/first-run-main-baseline.json"
        ))
        .map_err(|err| err.to_string())?,
    )?;
    let boards = vec!["first_run".to_string()];
    let gate = |check_lines: u32| -> Result<Value, String> {
        let mut lines = Vec::new();
        for case in ["semver-1.0.23", "fastrand-2.3.0", "bytesize-1.3.0"] {
            lines.push(format!(r#"{{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"{case}","step":"check","metric":"secs","value":3.0,"budget":60,"better":"lower"}}"#));
            lines.push(format!(r#"{{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"{case}","step":"check","metric":"exit","value":0,"budget":0,"better":"equal"}}"#));
            lines.push(format!(r#"{{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"{case}","step":"check","metric":"stdout_lines","value":{check_lines},"budget":60,"better":"lower"}}"#));
            lines.push(format!(r#"{{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"{case}","step":"check","metric":"verdict","value":"static_unknown","budget":null,"better":"review_on_change"}}"#));
            lines.push(format!(r#"{{"schema":"first_run_row.v1","ripr":"ripr 0.11.0","case":"{case}","step":"check","metric":"verdict_reading","value":"unresolved","budget":null,"better":"review_on_change"}}"#));
        }
        let samples = parse_ingest(&parse_ingest_text(&lines.join("\n"))?, &config)?;
        // A runner class the baseline was not recorded on, as on a hosted
        // runner: only the verdict and count rows are compared.
        Ok(build_report(
            &config,
            &boards,
            &samples,
            &context("hosted-runner"),
            Some(&baseline),
            true,
        ))
    };
    let healthy = gate(60)?;
    assert_eq!(
        healthy["gate"]["status"].as_str(),
        Some("pass"),
        "{}",
        gate_failure_message(&healthy)
    );
    // Discriminating negative: the same verdicts with one `check` step one line
    // past the 60-line budget is the regression the nightly turned red on.
    let over_budget = gate(61)?;
    assert_eq!(over_budget["gate"]["status"].as_str(), Some("fail"));
    let message = gate_failure_message(&over_budget);
    assert!(
        message.contains("first_run.over_budget_steps"),
        "over_budget_steps not named in: {message}"
    );
    Ok(())
}

/// The no-Rust rows exist so the common docs-or-CI commit has its own warm
/// check trend (#10329). They stay meaningful only while the pinned diff
/// touches no Rust, so each is a distinct commit from its Rust-editing
/// sibling and, for the merge commit, names the first parent as its base.
#[test]
fn corpus_pins_no_rust_commits() -> Result<(), String> {
    let config = parse_config(include_str!(
        "../../../../benchmarks/dx_scoreboard/scoreboards.toml"
    ))?;
    validate_corpus(&config.corpus)?;
    let entry = |id: &str| {
        config
            .corpus
            .iter()
            .find(|entry| entry.id == id)
            .ok_or_else(|| format!("{id} missing from scoreboards.toml"))
    };
    let serde = entry("serde")?;
    let serde_no_rust = entry("serde-no-rust")?;
    let cargo = entry("cargo")?;
    let cargo_no_rust = entry("cargo-no-rust")?;
    for (rust_editing, no_rust) in [(serde, serde_no_rust), (cargo, cargo_no_rust)] {
        if rust_editing.url != no_rust.url {
            return Err(format!("{} must pin the same upstream", no_rust.id));
        }
        if rust_editing.sha == no_rust.sha {
            return Err(format!(
                "{} pins the Rust-editing commit, so it would not track a no-Rust diff",
                no_rust.id
            ));
        }
        if !no_rust.note.contains("no Rust") {
            return Err(format!("{} note must say the diff has no Rust", no_rust.id));
        }
    }
    // The config cannot prove offline that a commit touches no Rust, so the
    // two commits checked against upstream (serde: only the CI workflow;
    // cargo: only the book changelog, diffed against the first parent) are
    // pinned here too. Moving either pin is then a deliberate two-place edit
    // that re-asks that question, not a drift this test waves through.
    for (id, sha) in [
        ("serde-no-rust", "576e2ef9d8b985cb9399fa3a35913ef86503bad4"),
        ("cargo-no-rust", "523e530d77cce92813eebbf6ac009a04f2df2ac2"),
    ] {
        if entry(id)?.sha != sha {
            return Err(format!(
                "{id} moved off the commit verified to change no Rust; re-verify the diff before updating this test"
            ));
        }
    }
    if cargo_no_rust.base_sha.as_deref() != Some("04d22dbe795476cf89d1dc2599cec98e4b227bc3") {
        return Err("cargo-no-rust base_sha must stay the verified first parent".to_string());
    }
    // A merge commit diffed against HEAD~1 would compare with its second
    // parent, which carries Rust changes; the base must be pinned.
    let base = cargo_no_rust
        .base_sha
        .as_deref()
        .ok_or("cargo-no-rust must pin the first parent as base_sha")?;
    if base == cargo_no_rust.sha {
        return Err("cargo-no-rust base_sha must differ from sha".to_string());
    }
    // The cargo row is heavy like the Rust-editing cargo row; the serde row
    // stays in the light tier so the default run covers a no-Rust diff.
    if serde_no_rust.heavy || !cargo_no_rust.heavy {
        return Err("serde-no-rust is light and cargo-no-rust is heavy".to_string());
    }
    Ok(())
}

/// Non-Rust corpus rows (#10338): each names its language, pins full shas and
/// is a separate population from the Rust rows. An unknown language is
/// refused so a typo cannot silently fall back to `rust`.
#[test]
fn corpus_pins_python_commits_and_rejects_unknown_languages() -> Result<(), String> {
    let config = parse_config(include_str!(
        "../../../../benchmarks/dx_scoreboard/scoreboards.toml"
    ))?;
    validate_corpus(&config.corpus)?;
    let python: Vec<_> = config
        .corpus
        .iter()
        .filter(|entry| entry.language() == "python")
        .collect();
    let ids: Vec<_> = python.iter().map(|entry| entry.id.as_str()).collect();
    if ids
        != [
            "click-python",
            "poetry-python",
            "pandas-python",
            "django-python",
        ]
    {
        return Err(format!(
            "expected click, poetry, pandas and django Python rows, got {ids:?}"
        ));
    }
    let shas: Vec<_> = python.iter().map(|entry| entry.sha.as_str()).collect();
    if shas
        != [
            "f67c2bb6c2f055c1c7a57cd46c3697fc26a7742e",
            "a416efd1be6b6787019e751e7c4f6fa1a0911050",
            "ecdb4258a39cdfc8ba70ce1aa3edda1615b1defc",
            "5c13b5a19864807cae7266339554c14e151e5961",
        ]
    {
        return Err(format!(
            "Python pins moved off the commits verified to edit Python and its test: {shas:?}"
        ));
    }
    if python[0].heavy || python[1..].iter().any(|entry| !entry.heavy) {
        return Err("click must be the light Python row and the larger ones heavy".to_string());
    }
    // #10914: the large Python rows were cut under 2 s and 512 MiB and stay
    // guarded.
    for entry in &python[2..] {
        if entry.ceilings.get("speed.warm_check_ms") != Some(&2000.0) {
            return Err(format!("{} lost its 2 s warm-check ceiling", entry.id));
        }
        if entry.ceilings.get("speed.warm_check_peak_rss_mb") != Some(&512.0) {
            return Err(format!("{} lost its 512 MiB peak-memory ceiling", entry.id));
        }
    }
    // Rows without a language stay Rust, so existing pins keep their meaning.
    if config
        .corpus
        .iter()
        .any(|entry| entry.id == "serde" && entry.language() != "rust")
    {
        return Err("rows without `language` must read as rust".to_string());
    }
    let mut typo = config.corpus.clone();
    typo[0].language = Some("pyton".to_string());
    match validate_corpus(&typo) {
        Err(message) if message.contains("unknown language `pyton`") => Ok(()),
        other => Err(format!(
            "an unknown language must be refused, got {other:?}"
        )),
    }
}

/// A manifest `language` of the wrong JSON type must not be read as absent,
/// which would file the entry's measurements under `rust`.
#[test]
fn manifest_language_must_be_a_string_when_present() -> Result<(), String> {
    let manifest = |language: Value| {
        json!({
            "kind": "ripr_rust_corpus_manifest",
            "corpus_version": "v",
            "repos": [{
                "id": "a", "url": "u", "tier": "fast", "language": language,
                "sha": "9d3410e3f4e38f9ea1a798e7ae9fab71577ab31b",
            }],
        })
    };
    let (_, corpus) = corpus_from_manifest(&manifest(json!("python")))?;
    if corpus.first().map(CorpusEntry::language) != Some("python") {
        return Err("a string manifest language must be carried through".to_string());
    }
    match corpus_from_manifest(&manifest(json!(123))) {
        Err(message) if message.contains("`language` must be a string") => Ok(()),
        other => Err(format!("a numeric language must be refused, got {other:?}")),
    }
}

/// The per-repository rows carry the entry's language so a consumer can
/// group results without joining back to the corpus metadata.
#[test]
fn repo_view_rows_carry_the_corpus_language() -> Result<(), String> {
    let config = parse_config(include_str!(
        "../../../../benchmarks/dx_scoreboard/scoreboards.toml"
    ))?;
    let repos = repo_view(&config, &[]);
    let language = |id: &str| {
        repos
            .iter()
            .find(|row| row["id"] == id)
            .and_then(|row| row["language"].as_str())
            .map(str::to_string)
    };
    if language("click-python").as_deref() != Some("python") {
        return Err("click-python row must report python".to_string());
    }
    if language("serde").as_deref() != Some("rust") {
        return Err("a row without `language` must report rust".to_string());
    }
    Ok(())
}

/// TypeScript row (#10338). The exact pin is asserted so moving it is a
/// deliberate two-place edit that re-asks whether the commit still edits
/// TypeScript source and its test. Only repositories that complete are pinned
/// (defu, ky, h3, execa, destr, zod): a repository that stops short fails the
/// completion gate even when new, so a pinned diff must complete.
#[test]
fn corpus_pins_the_typescript_commit() -> Result<(), String> {
    let config = parse_config(include_str!(
        "../../../../benchmarks/dx_scoreboard/scoreboards.toml"
    ))?;
    validate_corpus(&config.corpus)?;
    let typescript: Vec<_> = config
        .corpus
        .iter()
        .filter(|entry| entry.language() == "typescript")
        .map(|entry| (entry.id.as_str(), entry.sha.as_str(), entry.heavy))
        .collect();
    let expected = [
        (
            "defu-typescript",
            "11ba02213d4b1c6b02dd686041f75edc479c98e9",
            false,
        ),
        (
            "ky-typescript",
            "33462fcbf8f9001fc3d7a08576992098e571c5ff",
            false,
        ),
        (
            "h3-typescript",
            "3444ff78970e95c65e481ed2ff9a7d43c880ab1c",
            false,
        ),
        (
            "execa-typescript",
            "ed80079bc4e21a259fdc521c5a4b27126b308c9a",
            false,
        ),
        (
            "destr-typescript",
            "f9c78d402556aba3e50f94d46176f36a0570acbd",
            false,
        ),
        (
            "zod-typescript",
            "680d19f7d1e042e55934209caeb79bc843b94f44",
            false,
        ),
        (
            "valibot-typescript",
            "e6b538386cfa4ccf8be6122f7f457ea7d4020325",
            false,
        ),
        (
            "remeda-typescript",
            "d02c3bdb5e18cfa53e76f33f4ae525adce515379",
            false,
        ),
        (
            "vscode-typescript",
            "c198526d8e64ba6f9944e9f7bcc079ed1f6d7fcc",
            true,
        ),
        (
            "typescript-compiler",
            "ad04bf7488384a5dcdf7d250ccb8e5263021a8ff",
            true,
        ),
        (
            "hono-typescript",
            "d54720da80134a180f5fe2dd98a7676cfc8f08b4",
            false,
        ),
    ];
    if typescript != expected {
        return Err(format!(
            "expected only the verified defu, ky, h3, execa, destr, zod, valibot, remeda, vscode, typescript-compiler and hono TypeScript rows, got {typescript:?}"
        ));
    }
    // The large-workspace rows are regression gates (#11676, #11794): the
    // pin above fixes what is measured, these fix how much slack it gets.
    for (id, ms, rss) in [
        ("vscode-typescript", 7_500.0, 512.0),
        ("typescript-compiler", 5_000.0, 256.0),
    ] {
        let entry = config
            .corpus
            .iter()
            .find(|entry| entry.id == id)
            .ok_or_else(|| format!("{id} row is missing"))?;
        if entry.ceilings.get("speed.warm_check_ms") != Some(&ms)
            || entry.ceilings.get("speed.warm_check_peak_rss_mb") != Some(&rss)
        {
            return Err(format!(
                "{id} must gate warm checks at {ms} ms and {rss} MiB, got {:?}",
                entry.ceilings
            ));
        }
    }
    // Only the two heavy TypeScript rows expect a partial outcome; a row that
    // expected one by accident would admit an incomplete analysis.
    for entry in &config.corpus {
        let expected = matches!(
            entry.id.as_str(),
            "typescript-compiler" | "vscode-typescript"
        )
        .then_some("language_scope_unsupported");
        if entry.expected_partial.as_deref() != expected {
            return Err(format!(
                "{} expected_partial must be {expected:?}, got {:?}",
                entry.id, entry.expected_partial
            ));
        }
    }
    Ok(())
}

#[test]
fn an_expected_partial_limit_must_be_a_snake_case_name() -> Result<(), String> {
    let mut config = ceilinged_config("\"speed.warm_check_ms\" = 2000.0")?;
    let entry = config.corpus.first_mut().ok_or("config has no rows")?;
    entry.expected_partial = Some("typescript_workspace_discovery_truncated".to_string());
    validate_corpus(&config.corpus)?;
    let entry = config.corpus.first_mut().ok_or("config has no rows")?;
    entry.expected_partial = Some("made_up_limit".to_string());
    if validate_corpus(&config.corpus).is_ok() {
        return Err("a limit with no known typed cause must not validate".to_string());
    }
    for bad in ["", "Truncated", "two words", "limit-kind"] {
        let entry = config.corpus.first_mut().ok_or("config has no rows")?;
        entry.expected_partial = Some(bad.to_string());
        if validate_corpus(&config.corpus).is_ok() {
            return Err(format!("`{bad}` must not be a valid expected_partial"));
        }
    }
    Ok(())
}

/// An expected partial outcome is a measured speed value that stays visibly
/// partial, and its document never feeds the contradiction scan (#12052).
#[cfg(unix)]
#[test]
fn an_expected_partial_warm_check_is_a_value_that_trust_does_not_scan() -> Result<(), String> {
    use std::os::unix::process::ExitStatusExt;
    let limit = "typescript_workspace_discovery_truncated";
    let mut doc = complete_check_json(1);
    doc["findings"][0]["classification"] = json!("static_unknown");
    doc["findings"][0]["static_limit_kind"] = json!(limit);
    doc["analysis_outcome"]["analysis_complete"] = json!(false);
    doc["analysis_outcome"]["outcome"]["kind"] = json!("partial_with_limitations");
    doc["analysis_outcome"]["outcome"]["limitations"] = json!([{ "kind": "diff_scope_oversized" }]);
    let stdout = doc.to_string();
    let run = || {
        let mut run = measured(false, Some(64 * 1024 * 1024));
        run.output.status = Some(std::process::ExitStatus::from_raw(0));
        run.output.stdout = stdout.clone();
        run
    };
    let mut subject = admission_subject();
    subject.expected_partial = Some(limit.to_string());

    let (samples, contradictions, missing) =
        record_with_subject(&subject, Ok(run()), Ok(vec![run()]));
    let warm = speed_ms(&samples).ok_or("warm check sample missing")?;
    if !matches!(warm.outcome, SampleOutcome::Value(_)) {
        return Err(format!("expected a measured value, got {:?}", warm.outcome));
    }
    if !warm.detail.contains("expected partial outcome") || !warm.detail.contains(limit) {
        return Err(format!("the row must read as partial, got {}", warm.detail));
    }
    if contradictions.is_some() || missing != [DECLARED_PARTIAL_WARM_JSON] {
        return Err(format!(
            "a partial document must not be scanned: {contradictions:?} {missing:?}"
        ));
    }
    // The same document on a row that did not declare it stays incomplete,
    // and its unscanned document is an ordinary missing source.
    let (samples, _, missing) =
        record_with_subject(&admission_subject(), Ok(run()), Ok(vec![run()]));
    let warm = speed_ms(&samples).ok_or("warm check sample missing")?;
    if !matches!(warm.outcome, SampleOutcome::Incomplete(_)) {
        return Err(format!("expected incomplete, got {:?}", warm.outcome));
    }
    if missing != ["warm check JSON"] {
        return Err(format!(
            "an undeclared partial is a missing source: {missing:?}"
        ));
    }
    // A declared row whose measured run was not admitted is not out of
    // scope: the document is missing, so the sample stays incomplete.
    let mut rejected = run();
    rejected.output.stdout = "{}".to_string();
    let (_, _, missing) = record_with_subject(&subject, Ok(run()), Ok(vec![rejected]));
    if missing != ["warm check JSON"] {
        return Err(format!("a rejected run is a missing source: {missing:?}"));
    }
    Ok(())
}

/// The contradiction sample of a declared expected partial row is out of
/// scope, not stopped short, so a new such row is not a lost completion
/// (#10809, nightly 44478861915: `vscode-typescript`, `typescript-compiler`).
/// A contradiction the pilot found, or any other missing document, keeps it
/// incomplete and so still fails a new row closed.
#[test]
fn a_declared_partial_contradiction_sample_is_out_of_scope_not_incomplete() -> Result<(), String> {
    let (outcome, detail) =
        contradiction_outcome(Some((0, Vec::new())), &[DECLARED_PARTIAL_WARM_JSON]);
    assert!(matches!(outcome, SampleOutcome::NotMeasured), "{outcome:?}");
    assert!(
        detail.contains("declared expected partial outcome"),
        "{detail}"
    );
    let (outcome, _) = contradiction_outcome(
        Some((1, vec!["seam x".to_string()])),
        &[DECLARED_PARTIAL_WARM_JSON],
    );
    assert!(matches!(outcome, SampleOutcome::Incomplete(n) if (n - 1.0).abs() < 1e-9));
    let (outcome, _) = contradiction_outcome(
        Some((0, Vec::new())),
        &[DECLARED_PARTIAL_WARM_JSON, "pilot repo-exposure.json"],
    );
    assert!(
        matches!(outcome, SampleOutcome::Incomplete(_)),
        "{outcome:?}"
    );
    // A declared partial row whose pilot document was not scanned has no
    // count at all; that is stopped short, so it stays incomplete.
    let (outcome, _) = contradiction_outcome(
        None,
        &["pilot repo-exposure.json", DECLARED_PARTIAL_WARM_JSON],
    );
    assert!(
        matches!(outcome, SampleOutcome::Incomplete(_)),
        "{outcome:?}"
    );
    // An attempted pilot whose repo-exposure document is missing was not
    // scanned: it is incomplete, not out of scope (#15489).
    let (outcome, _) = contradiction_outcome(None, &["pilot repo-exposure.json"]);
    assert!(
        matches!(outcome, SampleOutcome::Incomplete(_)),
        "{outcome:?}"
    );
    // With no source missing there is nothing to scan and nothing lost.
    let (outcome, _) = contradiction_outcome(None, &[]);
    assert!(matches!(outcome, SampleOutcome::NotMeasured), "{outcome:?}");

    // The gate: a new repository whose sample is out of scope passes, while
    // the same repository read as incomplete fails. The completion-loss rule
    // is the same for every per-repository metric; MINIMAL configures one.
    let config = parse_config(MINIMAL)?;
    let metric = "speed.warm_check_ms";
    let baseline = build_report(
        &config,
        &all_boards(),
        &[sample(metric, Some("a"), SampleOutcome::Value(0.0))],
        &pinned_context("r", &["a"]),
        None,
        false,
    );
    let run = |new: SampleOutcome| {
        build_report(
            &config,
            &all_boards(),
            &[
                sample(metric, Some("a"), SampleOutcome::Value(0.0)),
                sample(metric, Some("c"), new),
            ],
            &pinned_context("r", &["a", "c"]),
            Some(&baseline),
            true,
        )
    };
    let scoped = run(SampleOutcome::NotMeasured);
    assert_ne!(
        scoped["gate"]["status"].as_str(),
        Some("fail"),
        "{}",
        scoped["gate"]
    );
    assert_eq!(
        scoped["gate"]["regressions"],
        json!([]),
        "{}",
        scoped["gate"]
    );
    let incomplete = run(SampleOutcome::Incomplete(0.0));
    assert_eq!(incomplete["gate"]["status"].as_str(), Some("fail"));
    assert!(
        gate_failure_message(&incomplete).contains("c: new in this run and did not complete"),
        "{}",
        gate_failure_message(&incomplete)
    );
    Ok(())
}

#[test]
fn warm_check_renders_the_full_findings_set_for_the_contradiction_scan() {
    let envs = warm_check_envs("/cache");
    assert!(envs.contains(&("RIPR_CACHE_DIR", "/cache")));
    assert!(envs.contains(&("RIPR_CHECK_FINDINGS_BYTES", "0")));
}

#[test]
fn nearest_rank_percentiles_are_honest_for_small_series() {
    use super::measure::nearest_rank;
    assert_eq!(nearest_rank(&[], 50), None);
    assert_eq!(nearest_rank(&[7.0], 50), Some(7.0));
    assert_eq!(nearest_rank(&[7.0], 95), Some(7.0));
    let three = [100.0, 300.0, 900.0];
    assert_eq!(nearest_rank(&three, 50), Some(300.0));
    // Below 20 samples the 95th-percentile rank is the last one.
    assert_eq!(nearest_rank(&three, 95), Some(900.0));
    let nineteen: Vec<f64> = (1..=19).map(f64::from).collect();
    assert_eq!(nearest_rank(&nineteen, 95), Some(19.0));
    // At 20 samples p95 is the 19th value, no longer the maximum.
    let twenty: Vec<f64> = (1..=20).map(f64::from).collect();
    assert_eq!(nearest_rank(&twenty, 95), Some(19.0));
    assert_eq!(nearest_rank(&twenty, 50), Some(10.0));
}

#[test]
fn samples_option_defaults_to_three_and_rejects_nonsense() {
    assert_eq!(
        parse_options(&[]).map(|options| options.samples),
        Ok(DEFAULT_WARM_SAMPLES)
    );
    assert_eq!(
        parse_options(&["--samples".to_string(), "5".to_string()]).map(|options| options.samples),
        Ok(5)
    );
    for bad in ["0", "-1", "x", "51", ""] {
        assert!(
            parse_options(&["--samples".to_string(), bad.to_string()])
                .is_err_and(|err| err.contains("--samples")),
            "`{bad}` must be rejected"
        );
    }
}

#[cfg(unix)]
fn timed_complete_run(ms: u64, rss_mb: u64, stdout: &str) -> MeasuredOutput {
    use std::os::unix::process::ExitStatusExt;
    let mut run = measured(false, Some(rss_mb * 1024 * 1024));
    run.output.status = Some(std::process::ExitStatus::from_raw(0));
    run.output.stdout = stdout.to_string();
    run.output.duration = std::time::Duration::from_millis(ms);
    run
}

#[cfg(unix)]
fn sample_of<'a>(samples: &'a [Sample], metric: &str) -> Option<&'a Sample> {
    samples.iter().find(|sample| sample.metric == metric)
}

/// The series reports the median, the maximum as p95 below 20 samples, and
/// the worst run's memory, under the explicit ids and the legacy id.
#[cfg(unix)]
#[test]
fn a_warm_series_reports_p50_p95_and_the_peak_over_every_sample() -> Result<(), String> {
    let stdout = complete_check_json(1).to_string();
    let runs = vec![
        timed_complete_run(900, 40, &stdout),
        timed_complete_run(100, 90, &stdout),
        timed_complete_run(300, 60, &stdout),
    ];
    let (samples, _, _) = record_with_subject(
        &admission_subject(),
        Ok(timed_complete_run(5000, 10, &stdout)),
        Ok(runs),
    );
    let value = |metric: &str| match sample_of(&samples, metric).map(|s| &s.outcome) {
        Some(SampleOutcome::Value(v)) => Ok(*v),
        other => Err(format!("{metric}: expected a value, got {other:?}")),
    };
    if (value("speed.warm_check_p50_ms")? - 300.0).abs() > 1e-6
        || (value("speed.warm_check_ms")? - 300.0).abs() > 1e-6
        || (value("speed.warm_check_p95_ms")? - 900.0).abs() > 1e-6
    {
        return Err(format!("unexpected latency summary: {samples:?}"));
    }
    // The warm-up (5000 ms, 10 MB) is not a sample; the peak is the worst run.
    if (value("speed.warm_check_peak_rss_mb")? - 90.0).abs() > 1e-6 {
        return Err(format!(
            "peak must be the maximum over samples: {samples:?}"
        ));
    }
    let detail = &sample_of(&samples, "speed.warm_check_p95_ms")
        .ok_or("p95 sample missing")?
        .detail;
    if !detail.contains("3 warm sample(s)") || !detail.contains("p95 is the maximum") {
        return Err(format!("detail must state N and the p95 rule: {detail}"));
    }
    Ok(())
}

/// One bad run makes the whole series incomplete: a fast median cannot hide a
/// run that did not analyze the intended subject.
#[cfg(unix)]
#[test]
fn one_unadmitted_sample_makes_the_whole_series_incomplete() -> Result<(), String> {
    let stdout = complete_check_json(1).to_string();
    let runs = vec![
        timed_complete_run(100, 40, &stdout),
        timed_complete_run(120, 40, "{}"),
    ];
    let (samples, _, _) = record_with_subject(
        &admission_subject(),
        Ok(timed_complete_run(100, 40, &stdout)),
        Ok(runs),
    );
    for metric in [
        "speed.warm_check_ms",
        "speed.warm_check_p50_ms",
        "speed.warm_check_p95_ms",
        "speed.warm_check_peak_rss_mb",
    ] {
        match sample_of(&samples, metric).map(|s| &s.outcome) {
            Some(SampleOutcome::Incomplete(_)) => {}
            other => return Err(format!("{metric}: expected incomplete, got {other:?}")),
        }
    }
    Ok(())
}

#[test]
fn every_corpus_entry_names_a_size_tier_and_gets_its_memory_bar() -> Result<(), String> {
    let config = parse_config(include_str!(
        "../../../../benchmarks/dx_scoreboard/scoreboards.toml"
    ))?;
    let bar = |tier: &str| {
        config
            .size_tier
            .iter()
            .find(|t| t.id == tier)
            .map(|t| t.peak_rss_mb)
    };
    // The ladder bars from docs/METRICS.md R1.
    assert_eq!(bar("small"), Some(150.0));
    assert_eq!(bar("python_ts"), Some(512.0));
    assert_eq!(bar("medium"), Some(1024.0));
    assert_eq!(bar("large"), Some(1024.0));
    for entry in &config.corpus {
        let tier = entry
            .size_tier
            .as_deref()
            .ok_or_else(|| format!("{} names no size_tier", entry.id))?;
        let ceiling = entry
            .ceilings
            .get(TIER_RSS_METRIC)
            .ok_or_else(|| format!("{} has no resolved memory ceiling", entry.id))?;
        let tier_bar = bar(tier).ok_or_else(|| format!("{} names unknown tier", entry.id))?;
        // Looser than the bar only as a documented ratchet.
        if *ceiling > tier_bar && entry.memory_ratchet.is_none() {
            return Err(format!(
                "{} exceeds its bar without a ratchet note",
                entry.id
            ));
        }
    }
    let ceiling_of = |id: &str| {
        config
            .corpus
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.ceilings.get(TIER_RSS_METRIC).copied())
    };
    assert_eq!(ceiling_of("serde"), Some(150.0));
    assert_eq!(ceiling_of("click-python"), Some(512.0));
    assert_eq!(ceiling_of("ripr-swarm-2026-10"), Some(1200.0));
    Ok(())
}

#[test]
fn large_real_repo_rows_are_heavy_large_tier_with_pinned_shas() -> Result<(), String> {
    let config = parse_config(include_str!(
        "../../../../benchmarks/dx_scoreboard/scoreboards.toml"
    ))?;
    validate_corpus(&config.corpus)?;
    for id in ["bevy", "deno", "polars"] {
        let entry = config
            .corpus
            .iter()
            .find(|entry| entry.id == id)
            .ok_or_else(|| format!("{id} missing from scoreboards.toml"))?;
        assert!(entry.heavy, "{id} must be heavy");
        assert_eq!(entry.size_tier.as_deref(), Some("large"), "{id}");
        assert_eq!(entry.sha.len(), 40, "{id} pins a full commit sha");
        assert!(entry.base_sha.is_none(), "{id} diffs against HEAD~1");
        assert!(entry.memory_ratchet.is_none(), "{id} meets its tier bar");
        let rss = entry.ceilings.get(TIER_RSS_METRIC).copied();
        assert!(
            rss.is_some_and(|mb| mb > 525.0 && mb <= 1024.0),
            "{id}: {rss:?}"
        );
        assert!(entry.ceilings.contains_key("speed.cold_pilot_ms"), "{id}");
    }
    Ok(())
}

#[test]
fn pilot_reason_suffix_names_a_partial_summary_reason() {
    assert_eq!(
        super::measure::pilot_reason_suffix(Some("timeout")),
        " (reason `timeout`)"
    );
    assert_eq!(super::measure::pilot_reason_suffix(Some("")), "");
    assert_eq!(super::measure::pilot_reason_suffix(None), "");
}

#[test]
fn a_memory_ceiling_looser_than_the_tier_bar_needs_a_dated_ratchet_note() -> Result<(), String> {
    let base = format!(
        "{}\n[[size_tier]]\nid = \"small\"\ndescription = \"d\"\npeak_rss_mb = 150\nbar_source = \"ladder\"\n",
        MINIMAL.replace(
            "sha = \"dd18663450ec3ee38e35e3a4ee141932614e662c\"",
            "sha = \"dd18663450ec3ee38e35e3a4ee141932614e662c\"\nsize_tier = \"small\""
        )
    );
    // The row is a per-repo measured metric in MINIMAL only if declared; the
    // tier logic runs before ceiling validation, so assert on its message.
    let loose = base.replace(
        "size_tier = \"small\"",
        "size_tier = \"small\"\nceilings = { \"speed.warm_check_peak_rss_mb\" = 720 }",
    );
    let err = parse_config(&loose).err().ok_or("loose ceiling accepted")?;
    if !err.contains("memory_ratchet") {
        return Err(format!("unexpected error: {err}"));
    }
    let noted = loose.replace(
        "size_tier = \"small\"\nceilings",
        "size_tier = \"small\"\nmemory_ratchet = \"2026-11-04: ceiling 720 MB, ladder bar 150 MB\"\nceilings",
    );
    let err = parse_config(&noted).err().unwrap_or_default();
    if err.contains("memory_ratchet") || err.contains("size_tier") {
        return Err(format!(
            "a dated ratchet note must pass the tier check: {err}"
        ));
    }
    let stale = base.replace(
        "size_tier = \"small\"",
        "size_tier = \"small\"\nmemory_ratchet = \"2026-11-04: ceiling 100 MB\"\nceilings = { \"speed.warm_check_peak_rss_mb\" = 100 }",
    );
    let err = parse_config(&stale).err().ok_or("stale ratchet accepted")?;
    if !err.contains("stale") {
        return Err(format!("unexpected error: {err}"));
    }
    let unknown = base.replace("size_tier = \"small\"\n", "size_tier = \"huge\"\n");
    let err = parse_config(&unknown)
        .err()
        .ok_or("unknown tier accepted")?;
    if !err.contains("unknown size_tier") {
        return Err(format!("unexpected error: {err}"));
    }
    Ok(())
}

#[test]
fn git_path_text_strips_windows_verbatim_prefixes() {
    use std::path::Path;
    // Path text is assembled from fragments so this file carries no literal
    // absolute machine path (check-local-context).
    let drive = ["H:", "repo"].join(r"\");
    assert_eq!(git_path_text(Path::new(&format!(r"\\?\{drive}"))), drive);
    let unc = ["server", "share", "repo"].join(r"\");
    assert_eq!(
        git_path_text(Path::new(&format!(r"\\?\UNC\{unc}"))),
        format!(r"\\{unc}")
    );
    assert_eq!(git_path_text(Path::new(&drive)), drive);
    let posix = ["", "home", "u", "repo"].join("/");
    assert_eq!(git_path_text(Path::new(&posix)), posix);
    assert_eq!(git_path_text(Path::new("relative/repo")), "relative/repo");
    // Non-ASCII UTF-8 text passes through exactly (strict conversion).
    let accented = ["H:", "café", "repo"].join(r"\");
    assert_eq!(
        git_path_text(Path::new(&format!(r"\\?\{accented}"))),
        accented
    );
}
