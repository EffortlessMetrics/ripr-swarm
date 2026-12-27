#![cfg(not(ripr_lib_test_skip = "output"))]
#![cfg(feature = "lang-go")]

//! What a reader sees of Go evidence. The packets are written by hand, so
//! these need no Go toolchain.

use crate::analysis::language::project_go_packet;
use crate::analysis_outcome::{
    AnalysisIdentity, AnalysisOutcome, AnalysisOutcomeCounts, AnalysisOutcomeKind,
};
use crate::app::{CheckOutput, Mode, OutputFormat};
use crate::config::RiprConfig;
use serde_json::{Value, json};
use std::path::PathBuf;

fn change(line: usize, verdict: &str, reason: &str, check: &str) -> Value {
    json!({
        "file": "m.go", "line": line, "column": 9, "package": "example.com/m",
        "owner": format!("Free{line}"), "owner_kind": "function", "exported": true,
        "kind": "condition", "new": "total >= 100", "old": "total > 100",
        "verdict": verdict, "reason": reason,
        "tests": [{
            "test": "TestFree", "file": "m_test.go", "line": 5, "package_dir": ".",
            "reaches": true, "differs": true, "observes": !check.is_empty(),
            "direct": true, "check": check,
        }],
    })
}

/// The output of a check whose only evidence is this packet of the module in
/// `dir`.
fn output(dir: &str, limits: &Value, changes: &[Value]) -> Result<CheckOutput, String> {
    let text = json!({
        "schema": "ripr-go-facts-v1", "limits": limits, "changes": changes,
    });
    let result = project_go_packet(dir, "m.go", text.to_string().as_bytes())?;
    let count = u64::try_from(result.findings.len()).map_err(|error| error.to_string())?;
    let kind = if result.limitations.is_empty() {
        AnalysisOutcomeKind::CompleteWithFindings
    } else {
        AnalysisOutcomeKind::PartialWithLimitations
    };
    let outcome = AnalysisOutcome::new(
        kind,
        AnalysisIdentity::default(),
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 1,
            candidate_line_count: 1,
            probe_count: count,
            finding_count: count,
        },
        result.limitations.clone(),
    )?;
    Ok(CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: Some("origin/main".to_string()),
        summary: crate::analysis::summary::summarize_findings(1, &result.findings),
        findings: result.findings.clone(),
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided: false,
        unanalyzed_working_tree: false,
        untracked_working_tree_source_paths: Vec::new(),
        ignored_working_tree_source_paths: Vec::new(),
        unlinked_python_tests: None,
        outside_root_changes: None,
        owner_opt_outs: Vec::new(),
        suppression: None,
        analysis_outcome: Some(outcome),
        partial_scope: None,
        file_fact_cache: None,
        analyzed_revisions: None,
    })
}

fn render(output: &CheckOutput, format: OutputFormat) -> Result<String, String> {
    crate::output::render::render_check_with_config(output, &format, &RiprConfig::default())
}

/// One noticed change must not speak for a line nobody decided.
#[test]
fn an_undecided_place_beside_a_noticed_change_is_never_an_all_clear() -> Result<(), String> {
    let noticed = || change(4, "observed", "", "exact_value");
    let line = json!([{"file": "m.go", "line": 9, "kind": "go_change_not_evaluated"}]);
    let undecided = change(9, "unknown", "input_value_unknown", "");
    let not_evaluated = output("", &line, &[noticed()])?;
    let not_followed = output("", &json!([]), &[noticed(), undecided])?;
    let closed = output("", &json!([]), &[noticed()])?;
    for (case, output, open) in [
        ("not evaluated", &not_evaluated, true),
        ("not followed", &not_followed, true),
        ("nothing open", &closed, false),
    ] {
        let agent = render(output, OutputFormat::Agent)?;
        assert_eq!(!agent.contains("verify=complete|"), open, "{case}: {agent}");
        let human = render(output, OutputFormat::Human)?;
        assert_eq!(human.contains(", 1 unclear."), open, "{case}: {human}");
        assert!(!human.contains("no test gap found"), "{case}: {human}");
    }
    let human = render(&not_evaluated, OutputFormat::HumanFull)?;
    assert!(human.contains("m.go:9"), "{human}");
    Ok(())
}

/// The places ripr left open get one next step, not two that disagree.
#[test]
fn undecided_places_get_one_next_step() -> Result<(), String> {
    let line = json!([{"file": "m.go", "line": 9, "kind": "go_change_not_evaluated"}]);
    let human = render(&output("", &line, &[])?, OutputFormat::HumanFull)?;
    assert!(
        human.contains("ripr did not decide these places; check that a test covers them"),
        "{human}"
    );
    assert!(!human.contains("Nothing to fix here"), "{human}");
    let generic = crate::domain::StopReason::StaticProbeUnknown.next_step();
    assert!(!human.contains(generic), "{human}");
    Ok(())
}

#[test]
fn only_a_nested_module_enters_its_directory_and_only_once() -> Result<(), String> {
    let gap = || change(4, "not_observed", "", "");
    let command = "go test -count=1 -run '^TestFree$' .";
    let rooted = format!("(cd -- svc && {command})");
    let nested = output("svc", &json!([]), &[gap()])?;
    for format in [OutputFormat::Human, OutputFormat::HumanFull] {
        let human = render(&nested, format)?;
        assert_eq!(human.matches("cd -- svc").count(), 1, "{human}");
        assert!(human.contains(&rooted), "{human}");
    }

    // JSON names the directory beside the command, never inside it.
    let text = render(&nested, OutputFormat::Json)?;
    let report: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let placement = &report["findings"][0]["repair_placement"];
    assert_eq!(placement["verify_command"], command);
    assert_eq!(placement["verify_cwd"], "svc");

    let root = output("", &json!([]), &[gap()])?;
    let human = render(&root, OutputFormat::Human)?;
    assert!(
        human.contains(command) && !human.contains("cd --"),
        "{human}"
    );
    Ok(())
}
