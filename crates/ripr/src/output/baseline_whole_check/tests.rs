#![cfg(not(ripr_lib_test_skip = "output"))]
use super::prepare_current;
use crate::output::baseline_delta::{
    BaselineDeltaInput, build_baseline_delta_report, render_baseline_delta_json,
};
use crate::output::baseline_update::{
    BaselineUpdateInput, baseline_update_warnings, build_baseline_update_remove_resolved,
    render_baseline_update_json,
};
use serde_json::{Value, json};
use std::path::Path;

const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
/// A file that exists under the test root, so its entries are never read as
/// belonging to deleted code.
const FILE: &str = "Cargo.toml";

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn finding(class: &str, id: &str, file: &str, line: u64) -> Value {
    json!({
        "canonical_gap_id": id,
        "classification": class,
        "probe": {"file": format!("./{file}"), "line": line},
    })
}

fn check(build: Option<&str>, findings: Vec<Value>) -> String {
    json!({
        "schema_version": "0.2",
        "tool": "ripr",
        "root": ".",
        "subject": {"analyzer_version": build},
        "analysis_outcome": {
            "analysis_complete": true,
            "outcome": {
                "kind": "complete_with_findings",
                "identity": {"git_candidate_subject": {"base_tree": EMPTY_TREE}},
            },
        },
        "findings": findings,
    })
    .to_string()
}

fn baseline(build: Option<&str>, entries: Vec<Value>) -> String {
    json!({
        "schema_version": "0.1",
        "kind": "gate_baseline",
        "subject": {"analyzer_version": build},
        "entries": entries,
    })
    .to_string()
}

fn entry(source: &str, id: &str, file: &str, line: u64) -> Value {
    json!({
        "identity": {
            "canonical_gap_id": id,
            "fallback": format!("{file}:{line}:weakly_exposed"),
        },
        "path": file,
        "line": line,
        "static_class": "weakly_exposed",
        "source": source,
    })
}

fn gap(id: &str) -> Value {
    entry("whole_repo_check", id, FILE, 3)
}

/// What one update keeps, with its warnings and the build it records. The
/// delta over the same inputs must call exactly the removed entries resolved.
struct Shrunk {
    kept: Vec<String>,
    warnings: Vec<String>,
    build: Value,
}

fn shrink(baseline: &str, current: &str) -> Result<Shrunk, String> {
    let current = prepare_current(current.to_string(), baseline, root())?;
    let report = build_baseline_update_remove_resolved(BaselineUpdateInput {
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "check.json".to_string(),
        baseline_json: baseline.to_string(),
        current_gate_decision_json: current.clone(),
        remove_resolved: true,
        migrate_legacy_identities: false,
    })?;
    let updated: Value = serde_json::from_str(&render_baseline_update_json(&report)?)
        .map_err(|err| err.to_string())?;
    let entries = |value: &Value| -> Vec<String> {
        value["entries"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| Some(entry["identity"]["canonical_gap_id"].as_str()?.to_string()))
            .collect()
    };
    let kept = entries(&updated);
    let before: Value = serde_json::from_str(baseline).map_err(|err| err.to_string())?;

    let delta = build_baseline_delta_report(BaselineDeltaInput {
        root: root().display().to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "check.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current),
    });
    let delta: Value = serde_json::from_str(&render_baseline_delta_json(&delta)?)
        .map_err(|err| err.to_string())?;
    assert_eq!(
        delta["delta"]["resolved"].as_u64(),
        Some((entries(&before).len() - kept.len()) as u64),
        "the delta and the update disagree: {delta}"
    );
    Ok(Shrunk {
        kept,
        warnings: baseline_update_warnings(&report),
        build: updated["subject"]["analyzer_version"].clone(),
    })
}

#[test]
fn a_gap_the_check_now_reports_as_exposed_leaves_the_baseline() -> Result<(), String> {
    let current = check(
        Some("b1"),
        vec![
            finding("exposed", "gap:fixed", FILE, 3),
            finding("weakly_exposed", "gap:open", FILE, 9),
        ],
    );
    // The id is positive evidence, so the recorded build does not matter: a
    // baseline from before builds were recorded shrinks too.
    for build in [Some("b1"), Some("b0"), None] {
        let shrunk = shrink(
            &baseline(build, vec![gap("gap:fixed"), gap("gap:open")]),
            &current,
        )?;
        assert_eq!(shrunk.kept, ["gap:open"], "{build:?}");
        assert!(shrunk.warnings.is_empty(), "{:?}", shrunk.warnings);
        assert_eq!(shrunk.build, "b1", "every kept id is this build's own");
    }
    Ok(())
}

/// A renamed gap whose old name now belongs to tested code: the old id is
/// `exposed`, and the gap is open under a new one.
#[test]
fn an_exposed_id_stays_while_the_same_condition_is_an_unlisted_open_gap() -> Result<(), String> {
    let with_condition = |mut finding: Value, discriminator: &str| {
        finding["canonical_gap"] = json!({
            "language": "rust",
            "behavior_kind": "predicate_boundary",
            "probe_kind": "predicate",
            "normalized_discriminator": discriminator,
        });
        finding
    };
    let entries = || baseline(Some("b1"), vec![gap("gap:fee")]);
    for (condition, kept) in [("x==10", 1), ("y==3", 0)] {
        let current = check(
            Some("b1"),
            vec![
                with_condition(finding("exposed", "gap:fee", FILE, 3), "x==10"),
                with_condition(
                    finding("weakly_exposed", "gap:charge", "src/lib.rs", 9),
                    condition,
                ),
            ],
        );
        let shrunk = shrink(&entries(), &current)?;
        assert_eq!(shrunk.kept.len(), kept, "{condition}");
        // The same without a structured gap, as TypeScript reports it.
        let line = |mut finding: Value, expression: &str| {
            finding["probe"]["family"] = json!("predicate");
            finding["probe"]["expression"] = json!(expression);
            finding
        };
        let typescript = check(
            Some("b1"),
            vec![
                line(finding("exposed", "gap:fee", FILE, 3), "  if (x==10) {"),
                line(
                    finding("weakly_exposed", "gap:charge", "src/lib.rs", 9),
                    &format!("if ({condition}) {{"),
                ),
            ],
        );
        assert_eq!(shrink(&entries(), &typescript)?.kept.len(), kept);
        if kept == 1 {
            assert!(
                shrunk.warnings[0].contains("src/lib.rs:9"),
                "{:?}",
                shrunk.warnings
            );
        }
    }
    Ok(())
}

#[test]
fn a_gap_that_is_open_or_unclassified_stays() -> Result<(), String> {
    let current = check(
        Some("b1"),
        vec![
            finding("no_static_path", "gap:open", FILE, 3),
            // One finding of a shared id is fixed, another is not.
            finding("exposed", "gap:shared", FILE, 4),
            finding("weakly_exposed", "gap:shared", FILE, 5),
            finding("static_unknown", "gap:unknown", FILE, 6),
            finding("exposed", "gap:half_unknown", FILE, 7),
            finding("propagation_unknown", "gap:half_unknown", FILE, 8),
        ],
    );
    let ids = ["gap:open", "gap:shared", "gap:unknown", "gap:half_unknown"];
    let shrunk = shrink(&baseline(Some("b1"), ids.map(gap).to_vec()), &current)?;
    assert_eq!(shrunk.kept, ids);
    assert_eq!(shrunk.warnings.len(), 2, "{:?}", shrunk.warnings);
    assert!(
        shrunk
            .warnings
            .iter()
            .all(|warning| warning.contains("could not classify this gap")),
        "{:?}",
        shrunk.warnings
    );
    Ok(())
}

#[test]
fn an_id_the_check_no_longer_prints_resolves_only_within_one_build() -> Result<(), String> {
    let current = check(Some("b1"), vec![finding("exposed", "gap:other", FILE, 3)]);
    let same = shrink(&baseline(Some("b1"), vec![gap("gap:gone")]), &current)?;
    assert!(same.kept.is_empty(), "{:?}", same.warnings);

    for build in [Some("b0"), None] {
        let other = shrink(&baseline(build, vec![gap("gap:gone")]), &current)?;
        assert_eq!(other.kept, ["gap:gone"], "{build:?}");
        assert!(
            other.warnings[0].contains("not known to come from the same ripr build")
                && other.warnings[0].contains("ripr baseline create --from-check"),
            "{:?}",
            other.warnings
        );
        assert_eq!(
            other.build,
            json!(build),
            "an unexplained id keeps its build"
        );
    }
    // Neither side recording a build does not make them the same.
    let unrecorded = check(None, vec![finding("exposed", "gap:other", FILE, 3)]);
    let none = shrink(&baseline(None, vec![gap("gap:gone")]), &unrecorded)?;
    assert_eq!(none.kept, ["gap:gone"]);
    Ok(())
}

/// Renaming, moving or reformatting code gives an open gap another id.
#[test]
fn a_missing_id_stays_while_an_unlisted_finding_may_be_the_same_gap() -> Result<(), String> {
    let deleted = entry("whole_repo_check", "gap:old", "src/no_such_file.rs", 1);
    let twin = || finding("weakly_exposed", "gap:listed", FILE, 8);
    let mut without_id = finding("no_static_path", "", "src/lib.rs", 4);
    without_id["canonical_gap_id"] = Value::Null;
    let cases = [
        // On the same line, in another file, and after the file was renamed.
        (
            gap("gap:old"),
            finding("weakly_exposed", "gap:new", FILE, 3),
        ),
        (
            gap("gap:old"),
            finding("no_static_path", "gap:new", "src/lib.rs", 3),
        ),
        (
            deleted,
            finding("weakly_exposed", "gap:new", "src/lib.rs", 1),
        ),
        // `rustfmt` can turn a gap into a class ripr could not decide.
        (
            gap("gap:old"),
            finding("propagation_unknown", "gap:new", FILE, 4),
        ),
        // The new id may be one the baseline already lists once.
        (gap("gap:old"), twin()),
        // Moved into a macro in another file, where ripr prints no id.
        (gap("gap:old"), without_id.clone()),
    ];
    for (old, successor) in cases {
        let current = check(
            Some("b1"),
            vec![
                twin(),
                successor.clone(),
                finding("exposed", "gap:x", FILE, 1),
            ],
        );
        let shrunk = shrink(
            &baseline(Some("b1"), vec![old, gap("gap:listed")]),
            &current,
        )?;
        assert_eq!(shrunk.kept, ["gap:old", "gap:listed"], "{successor}");
        assert!(
            shrunk.warnings[0].contains("may be the same gap after a rename"),
            "{:?}",
            shrunk.warnings
        );
    }
    // Two entries share an id: one gap is fixed, the other has a new id.
    let current = check(
        Some("b1"),
        vec![finding("exposed", "gap:old", FILE, 3), twin()],
    );
    let shrunk = shrink(
        &baseline(Some("b1"), vec![gap("gap:old"), gap("gap:old")]),
        &current,
    )?;
    assert_eq!(shrunk.kept, ["gap:old", "gap:old"]);

    // A gap without an id that was there at creation is not a new one.
    let current = check(
        Some("b1"),
        vec![finding("exposed", "gap:x", FILE, 1), without_id],
    );
    let mut counted: Value = serde_json::from_str(&baseline(Some("b1"), vec![gap("gap:old")]))
        .map_err(|err| err.to_string())?;
    for (at_creation, kept) in [(1, 0), (0, 1)] {
        counted["summary"] = json!({"skipped": {"fallback_only": at_creation}});
        assert_eq!(shrink(&counted.to_string(), &current)?.kept.len(), kept);
    }

    // In the entry's own file it holds the entry back even so: a rewrite there
    // is the likeliest way for a gap to lose its id.
    let mut same_file = finding("no_static_path", "", FILE, 4);
    same_file["canonical_gap_id"] = Value::Null;
    counted["summary"] = json!({"skipped": {"fallback_only": 1}});
    let current = check(Some("b1"), vec![same_file]);
    assert_eq!(shrink(&counted.to_string(), &current)?.kept, ["gap:old"]);

    // With every other gap listed, and the unclassified one elsewhere, it is gone.
    let current = check(
        Some("b1"),
        vec![twin(), finding("static_unknown", "gap:y", "src/lib.rs", 1)],
    );
    let shrunk = shrink(
        &baseline(Some("b1"), vec![gap("gap:old"), gap("gap:listed")]),
        &current,
    )?;
    assert_eq!(shrunk.kept, ["gap:listed"]);
    Ok(())
}

#[test]
fn a_file_without_findings_resolves_only_when_it_is_deleted() -> Result<(), String> {
    let current = check(
        Some("b1"),
        vec![finding("exposed", "gap:other", "src/lib.rs", 3)],
    );
    // From another directory the same path proves nothing.
    let elsewhere = check(
        Some("b1"),
        vec![finding("exposed", "gap:other", "not/this/root.rs", 3)],
    );
    let deleted = entry("whole_repo_check", "gap:deleted", "src/no_such_file.rs", 1);
    let kept = shrink(&baseline(Some("b1"), vec![deleted]), &elsewhere)?.kept;
    assert_eq!(kept, ["gap:deleted"]);

    let entries = vec![
        gap("gap:unread"),
        entry("whole_repo_check", "gap:deleted", "src/no_such_file.rs", 1),
    ];
    let shrunk = shrink(&baseline(Some("b1"), entries), &current)?;
    assert_eq!(shrunk.kept, ["gap:unread"]);
    assert!(
        shrunk.warnings[0].contains("reports nothing in `Cargo.toml`"),
        "{:?}",
        shrunk.warnings
    );
    Ok(())
}

#[test]
fn a_gate_decision_and_a_check_each_judge_only_their_own_entries() -> Result<(), String> {
    let decision = json!({
        "schema_version": "0.1",
        "subject": {"analyzer_version": "b1"},
        "analysis_scope": {
            "scope": "diff_scoped_changed_files",
            "changed_production_files": [FILE],
            "cap_omitted_seams": 0,
            "omitted_by_policy": 0,
        },
        "decisions": [],
    })
    .to_string();
    let entries = vec![gap("gap:check"), entry("pr_guidance", "gap:gate", FILE, 3)];
    let baseline = baseline(Some("b1"), entries);

    let by_gate = shrink(&baseline, &decision)?;
    assert_eq!(by_gate.kept, ["gap:check"]);
    assert!(
        by_gate.warnings[0].contains("--current check.json"),
        "{:?}",
        by_gate.warnings
    );

    let by_check = shrink(
        &baseline,
        &check(Some("b1"), vec![finding("exposed", "gap:check", FILE, 3)]),
    )?;
    assert_eq!(by_check.kept, ["gap:gate"]);
    assert!(
        by_check.warnings[0].contains("was not recorded by `ripr baseline create --from-check`"),
        "{:?}",
        by_check.warnings
    );
    Ok(())
}

#[test]
fn a_scoped_incomplete_or_shortened_check_is_refused() -> Result<(), String> {
    let whole: Value =
        serde_json::from_str(&check(Some("b1"), Vec::new())).map_err(|err| err.to_string())?;
    let mut scoped = whole.clone();
    scoped["analysis_outcome"]["outcome"]["identity"]["git_candidate_subject"] = Value::Null;
    let mut partial = whole.clone();
    partial["analysis_outcome"]["analysis_complete"] = json!(false);
    let mut shortened = whole.clone();
    shortened["analysis_outcome"]["document_complete"] = json!(false);
    let refuse = |document: &Value| prepare_current(document.to_string(), "{}", root());
    refuse(&whole)?;
    // `--path` and `--exclude` runs report themselves complete.
    let mut requested = whole.clone();
    requested["analysis_outcome"]["outcome"]["limitations"] = json!([{
        "kind": "requested_scope_excluded",
        "producer_stage": "diff_load",
        "bounded_detail": "1 changed file(s) were outside the requested scope (--path src/a.rs)",
    }]);
    let refusal = refuse(&requested).err().unwrap_or_default();
    assert!(refusal.contains("--path src/a.rs"), "{refusal}");
    // Files `.gitattributes` or `ripr.toml` leaves out are the repository's own rule.
    requested["analysis_outcome"]["outcome"]["limitations"][0]["producer_stage"] =
        json!("language_adapter");
    refuse(&requested)?;
    for document in [scoped, partial, shortened] {
        assert!(refuse(&document).is_err(), "{document}");
    }
    // Everything that is not a check artifact goes to the consumer untouched.
    for text in ["not json", r#"{"schema_version":"0.1","decisions":[]}"#] {
        assert_eq!(prepare_current(text.to_string(), "{}", root())?, text);
    }
    Ok(())
}
