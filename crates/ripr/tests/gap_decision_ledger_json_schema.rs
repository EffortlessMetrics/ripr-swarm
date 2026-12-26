//! The published gap decision ledger schema, checked against bytes the real
//! commands wrote.
//!
//! `schemas/ripr/gap-decision-ledger.schema.json` describes the ledger that
//! `ripr reports gap-ledger` writes from each source kind, and the one
//! `ripr first-pr` writes from check output (#17458). The runs below copy
//! committed fixtures into temporary repositories so the ledger is built from
//! real `ripr check` output: a JavaScript repair route with typed receipt
//! routes, a nested Python project's `verify_cwd`, a complete Rust
//! repo-exposure run with its coverage disclosure, that ledger fed back
//! through `--records`, the gap-decision corpus, and the two `blocked` forms.

#![cfg(all(feature = "lang-python", feature = "lang-typescript"))]

use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;
#[path = "common/published_schema.rs"]
mod published_schema;

use common::fixture_git::fixture_git_ok;

const LEDGER_SCHEMA: &str = "schemas/ripr/gap-decision-ledger.schema.json";
const EXPOSURE_SCHEMA: &str = "schemas/ripr/repo-exposure.schema.json";
const LEDGER_OUT: &str = "target/ripr/reports/gap-decision-ledger.json";

/// A JavaScript boundary flip: a repair route, receipt and regeneration
/// commands, static limits and a TypeScript package root.
const JS_FIXTURE: &str = "javascript_boundary_flip_returns_other_value";
/// A nested Python project whose verify command runs from `svc/a`.
const PY_FIXTURE: &str = "python_parent_collected_test_shadow";
/// A Rust workspace whose repo-exposure ledger carries typed command routes.
const RUST_FIXTURE: &str = "boundary_gap_nested_tests";

static FIXTURE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn repo_path(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative)
}

fn unique(label: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "ripr-gap-ledger-schema-{label}-{}-{stamp}-{}",
        std::process::id(),
        FIXTURE_COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|error| format!("create {}: {error}", to.display()))?;
    let entries =
        std::fs::read_dir(from).map_err(|error| format!("read {}: {error}", from.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("read {}: {error}", from.display()))?;
        let target = to.join(entry.file_name());
        let kind = entry
            .file_type()
            .map_err(|error| format!("stat {}: {error}", entry.path().display()))?;
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)
                .map_err(|error| format!("copy {}: {error}", entry.path().display()))?;
        }
    }
    Ok(())
}

/// Removes a temp repository on drop once `rendered` finished; a failed
/// render keeps it and prints its path for debugging.
struct TempRoot {
    path: PathBuf,
    keep: bool,
}

impl TempRoot {
    fn new(path: PathBuf) -> Self {
        Self { path, keep: true }
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        if self.keep {
            eprintln!("kept gap ledger schema temp repo {}", self.path.display());
        } else {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

/// A committed repository holding `fixtures/<name>/input` and, when the
/// fixture has one, its `diff.patch`.
fn fixture_repo(name: &str, roots: &mut Vec<TempRoot>) -> Result<PathBuf, String> {
    let root = unique(name);
    // The guard owns the root before anything is written, so a failed copy or
    // Git step is covered by the same cleanup rule as a finished render.
    roots.push(TempRoot::new(root.clone()));
    let fixture = repo_path(&format!("fixtures/{name}"));
    copy_tree(&fixture.join("input"), &root)?;
    let patch = fixture.join("diff.patch");
    if patch.is_file() {
        std::fs::copy(&patch, root.join("diff.patch"))
            .map_err(|error| format!("copy {}: {error}", patch.display()))?;
    }
    fixture_git_ok(&root, &["init", "-q", "--initial-branch=main"])?;
    fixture_git_ok(&root, &["config", "user.email", "gap-ledger-schema@t.st"])?;
    fixture_git_ok(&root, &["config", "user.name", "gap-ledger-schema"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    Ok(root)
}

/// Runs the built `ripr` in `root`. The Git ceiling keeps discovery from
/// reaching this repository's checkout, where test temp directories can sit.
fn run(root: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    let ceiling = root.parent().unwrap_or(root);
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .env("GIT_CEILING_DIRECTORIES", ceiling)
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))
}

/// Runs `args` for their written file `out`, which must exist afterwards.
fn written(root: &Path, args: &[&str], out: &str) -> Result<Value, String> {
    let output = run(root, args)?;
    let text = std::fs::read_to_string(root.join(out)).map_err(|error| {
        format!(
            "ripr {args:?} exited {:?} without writing {out} ({error})\nstdout:\n{}\nstderr:\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    serde_json::from_str(&text)
        .map_err(|error| format!("ripr {args:?}: {out} is not JSON ({error})"))
}

/// `ripr check --json` on the fixture's diff, written to `check.json`.
fn check_output(root: &Path) -> Result<(), String> {
    let output = run(
        root,
        &["check", "--mode", "fast", "--json", "--diff", "diff.patch"],
    )?;
    std::fs::write(root.join("check.json"), &output.stdout)
        .map_err(|error| format!("write check.json: {error}"))
}

fn ledger(root: &Path, source: &str, path: &str) -> Result<Value, String> {
    written(
        root,
        &[
            "reports",
            "gap-ledger",
            source,
            path,
            "--out",
            LEDGER_OUT,
            "--out-md",
            "ledger.md",
        ],
        LEDGER_OUT,
    )
}

/// The documents every form writes, labelled.
struct Rendered {
    forms: Vec<(&'static str, Value)>,
}

impl Rendered {
    fn get(&self, label: &str) -> Result<&Value, String> {
        self.forms
            .iter()
            .find(|(name, _)| *name == label)
            .map(|(_, document)| document)
            .ok_or_else(|| format!("no rendered form {label}"))
    }
}

fn rendered() -> Result<Rendered, String> {
    let mut forms = Vec::new();
    let mut roots = Vec::new();
    let result = (|| {
        let js = fixture_repo(JS_FIXTURE, &mut roots)?;
        check_output(&js)?;
        forms.push(("check output", ledger(&js, "--check-output", "check.json")?));
        forms.push((
            "first-pr",
            written(
                &js,
                &["first-pr", "--check-output", "check.json", "--base", "HEAD"],
                LEDGER_OUT,
            )?,
        ));
        std::fs::write(js.join("bad.json"), "not json").map_err(|error| error.to_string())?;
        forms.push((
            "blocked unreadable source",
            ledger(&js, "--records", "bad.json")?,
        ));
        std::fs::write(
            js.join("refusal.json"),
            r#"{"downstream_consumable":false,"analysis_scope":{"downstream_consumable":false}}"#,
        )
        .map_err(|error| error.to_string())?;
        forms.push((
            "blocked refusing source",
            ledger(&js, "--check-output", "refusal.json")?,
        ));
        let corpus = repo_path("fixtures/gap-decision-ledger/corpus.json");
        forms.push((
            "records corpus",
            ledger(&js, "--records", &corpus.to_string_lossy())?,
        ));

        let py = fixture_repo(PY_FIXTURE, &mut roots)?;
        check_output(&py)?;
        forms.push((
            "nested python project",
            ledger(&py, "--check-output", "check.json")?,
        ));

        let rust = fixture_repo(RUST_FIXTURE, &mut roots)?;
        let exposure = run(
            &rust,
            &["check", "--root", ".", "--format", "repo-exposure-json"],
        )?;
        std::fs::write(rust.join("rx.json"), &exposure.stdout)
            .map_err(|error| error.to_string())?;
        forms.push((
            "repo exposure",
            ledger(&rust, "--repo-exposure", "rx.json")?,
        ));
        std::fs::copy(rust.join(LEDGER_OUT), rust.join("first-ledger.json"))
            .map_err(|error| error.to_string())?;
        forms.push((
            "records round trip",
            ledger(&rust, "--records", "first-ledger.json")?,
        ));
        Ok::<_, String>(())
    })();
    if result.is_ok() {
        for root in &mut roots {
            root.keep = false;
        }
    }
    drop(roots);
    result.map(|()| Rendered { forms })
}

fn conforms(document: &Value, schema: &Value) -> Result<(), String> {
    published_schema::check(document, schema, schema, "gap_ledger")
}

#[test]
fn the_checker_covers_every_keyword_the_gap_ledger_schema_uses() -> Result<(), String> {
    let schema = published_schema::read(LEDGER_SCHEMA)?;
    let ignored = published_schema::unsupported_keywords(&schema);
    if ignored.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the conformance checker ignores these keywords of {LEDGER_SCHEMA}, so it would under-check the schema: {ignored:?}"
        ))
    }
}

/// The typed command route is copied from the repo exposure schema, because
/// the test checker resolves only local references; the copies must agree.
#[test]
fn command_spec_def_matches_the_repo_exposure_schema() -> Result<(), String> {
    let ledger = published_schema::read(LEDGER_SCHEMA)?;
    let exposure = published_schema::read(EXPOSURE_SCHEMA)?;
    let ours = ledger.pointer("/$defs/command_spec");
    let theirs = exposure.pointer("/$defs/command_spec");
    if ours.is_some() && ours == theirs {
        Ok(())
    } else {
        Err(format!(
            "$defs/command_spec differs between {LEDGER_SCHEMA} and {EXPOSURE_SCHEMA}"
        ))
    }
}

fn any_record(document: &Value, test: impl Fn(&Value) -> bool) -> bool {
    document["records"]
        .as_array()
        .is_some_and(|records| records.iter().any(test))
}

/// Every form validates, and the runs reached the forms the schema
/// distinguishes.
#[test]
fn gap_decision_ledger_json_conforms_to_the_published_schema() -> Result<(), String> {
    let schema = published_schema::read(LEDGER_SCHEMA)?;
    let rendered = rendered()?;
    for (label, document) in &rendered.forms {
        conforms(document, &schema).map_err(|error| format!("{label}: {error}\n{document}"))?;
    }
    let statuses: BTreeSet<String> = rendered
        .forms
        .iter()
        .map(|(label, document)| format!("{label}={}", document["status"].as_str().unwrap_or("")))
        .collect();
    let check = rendered.get("check output")?;
    let exposure = rendered.get("repo exposure")?;
    let corpus = rendered.get("records corpus")?;
    let observed = json!({
        "statuses": statuses,
        "sources": rendered.forms.iter().map(|(_, d)| d["inputs"]["source_kind"].clone()).collect::<Vec<_>>(),
        "first_pr_generated_at": rendered.get("first-pr")?["generated_at"],
        "check_repair_route": any_record(check, |r| r.get("repair_route").is_some()),
        "check_receipt_command": any_record(check, |r| r.get("receipt_command").is_some()),
        "check_package_root": any_record(check, |r| r.get("typescript_package_root").is_some()),
        "check_provenance": check.get("check_output_provenance").is_some(),
        "verify_cwd": any_record(rendered.get("nested python project")?, |r| r.get("verify_cwd").is_some()),
        "coverage": exposure["analysis_coverage"]["basis"],
        "exposure_command_specs": any_record(exposure, |r| r.get("command_specs").is_some()),
        "round_trip_records": rendered.get("records round trip")?["records"].as_array().map(Vec::len)
            == exposure["records"].as_array().map(Vec::len),
        "corpus_gate_predicate": any_record(corpus, |r| r.get("safe_gate_predicate").is_some()),
        "corpus_receipt": any_record(corpus, |r| r.get("receipt").is_some()),
        "refusal_marker": rendered.get("blocked refusing source")?["run_limitations"][0]["downstream_consumable"],
    });
    let expected = json!({
        "statuses": [
            "blocked refusing source=blocked",
            "blocked unreadable source=blocked",
            "check output=advisory",
            "first-pr=advisory",
            "nested python project=advisory",
            "records corpus=advisory",
            "records round trip=advisory",
            "repo exposure=advisory",
        ],
        "sources": [
            "check_output", "check_output", "records", "check_output",
            "records", "check_output", "repo_exposure", "records",
        ],
        "first_pr_generated_at": "first-pr-check-output",
        "check_repair_route": true,
        "check_receipt_command": true,
        "check_package_root": true,
        "check_provenance": true,
        // Windows keeps a nested Python project's verify route at the root
        // (no `verify_cwd`; #14230, #16425), so the field is Unix-only.
        "verify_cwd": !cfg!(windows),
        "coverage": "repo_exposure_complete_run",
        "exposure_command_specs": true,
        "round_trip_records": true,
        "corpus_gate_predicate": true,
        "corpus_receipt": true,
        "refusal_marker": false,
    });
    if observed == expected {
        Ok(())
    } else {
        Err(format!(
            "the gap ledger runs did not reach the expected forms: {observed} (expected {expected})"
        ))
    }
}

type Mutation = (&'static str, String, Box<dyn Fn(&mut Value)>);

/// The first record index for which `test` holds.
fn first(document: &Value, test: impl Fn(&Value) -> bool) -> Result<usize, String> {
    document["records"]
        .as_array()
        .and_then(|records| records.iter().position(test))
        .ok_or_else(|| "no record matched".to_string())
}

/// Each mutation breaks one rule of the schema on a real document, and the
/// checker rejects it at the location of that rule.
#[test]
fn published_gap_ledger_schema_rejects_documents_it_forbids() -> Result<(), String> {
    let schema = published_schema::read(LEDGER_SCHEMA)?;
    let rendered = rendered()?;
    let check = rendered.get("check output")?.clone();
    let exposure = rendered.get("repo exposure")?.clone();
    let corpus = rendered.get("records corpus")?.clone();
    let routed = first(&check, |r| r.get("repair_route").is_some())?;
    let typed = first(&exposure, |r| r.get("command_specs").is_some())?;
    let gated = first(&corpus, |r| r.get("safe_gate_predicate").is_some())?;
    let blocked = rendered.get("blocked refusing source")?.clone();
    let record = check["records"][0].clone();
    let mutations: Vec<(&str, &Value, Mutation)> = vec![
        (
            "check output",
            &check,
            (
                "another schema version",
                "gap_ledger.schema_version:".into(),
                Box::new(|doc| doc["schema_version"] = json!("0.2")),
            ),
        ),
        (
            "check output",
            &check,
            (
                "an unknown status",
                "gap_ledger.status:".into(),
                Box::new(|doc| doc["status"] = json!("ok")),
            ),
        ),
        (
            "check output",
            &check,
            (
                "an unknown source kind",
                "gap_ledger.inputs.source_kind:".into(),
                Box::new(|doc| doc["inputs"]["source_kind"] = json!("check")),
            ),
        ),
        (
            "check output",
            &check,
            (
                "an undeclared top-level member",
                "gap_ledger:".into(),
                Box::new(|doc| doc["verdict"] = json!("pass")),
            ),
        ),
        (
            "check output",
            &check,
            (
                "a summary without its unknown bucket",
                "gap_ledger.summary:".into(),
                Box::new(|doc| {
                    if let Some(summary) = doc["summary"].as_object_mut() {
                        summary.remove("unknown_total");
                    }
                }),
            ),
        ),
        (
            "check output",
            &check,
            (
                "a negative count",
                "gap_ledger.summary.records_total:".into(),
                Box::new(|doc| doc["summary"]["records_total"] = json!(-1)),
            ),
        ),
        (
            "check output",
            &check,
            (
                "advisory with no records",
                "gap_ledger.records:".into(),
                Box::new(|doc| doc["records"] = json!([])),
            ),
        ),
        (
            "check output",
            &check,
            (
                "advisory with warnings",
                "gap_ledger.warnings:".into(),
                Box::new(|doc| doc["warnings"] = json!(["late"])),
            ),
        ),
        (
            "check output",
            &check,
            (
                "no limits",
                "gap_ledger.limits:".into(),
                Box::new(|doc| doc["limits"] = json!([])),
            ),
        ),
        (
            "check output",
            &check,
            (
                "a record without its gap state",
                format!("gap_ledger.records[{routed}]:"),
                Box::new(move |doc| {
                    if let Some(record) = doc["records"][routed].as_object_mut() {
                        record.remove("gap_state");
                    }
                }),
            ),
        ),
        (
            "check output",
            &check,
            (
                "a numeric record kind",
                format!("gap_ledger.records[{routed}].kind:"),
                Box::new(move |doc| doc["records"][routed]["kind"] = json!(3)),
            ),
        ),
        (
            "check output",
            &check,
            (
                "an undeclared record member",
                format!("gap_ledger.records[{routed}]:"),
                Box::new(move |doc| doc["records"][routed]["verdict"] = json!("pass")),
            ),
        ),
        (
            "check output",
            &check,
            (
                "a repair route without its kind",
                format!("gap_ledger.records[{routed}].repair_route:"),
                Box::new(move |doc| {
                    if let Some(route) = doc["records"][routed]["repair_route"].as_object_mut() {
                        route.remove("route_kind");
                    }
                }),
            ),
        ),
        (
            "check output",
            &check,
            (
                "a projection without its reason",
                format!("gap_ledger.records[{routed}].projection_eligibility.pr_comment:"),
                Box::new(move |doc| {
                    if let Some(entry) =
                        doc["records"][routed]["projection_eligibility"]["pr_comment"]
                            .as_object_mut()
                    {
                        entry.remove("reason");
                    }
                }),
            ),
        ),
        (
            "check output",
            &check,
            (
                "a string eligibility",
                format!("gap_ledger.records[{routed}].projection_eligibility.ci_summary.eligible:"),
                Box::new(move |doc| {
                    doc["records"][routed]["projection_eligibility"]["ci_summary"]["eligible"] =
                        json!("yes")
                }),
            ),
        ),
        (
            "check output",
            &check,
            (
                "a short subject digest",
                "gap_ledger.source_subject.files[0].digest:".into(),
                Box::new(|doc| doc["source_subject"]["files"][0]["digest"] = json!("sha256:abc")),
            ),
        ),
        (
            "repo exposure",
            &exposure,
            (
                "a partial coverage run",
                "gap_ledger.analysis_coverage.run_status:".into(),
                Box::new(|doc| doc["analysis_coverage"]["run_status"] = json!("partial")),
            ),
        ),
        (
            "repo exposure",
            &exposure,
            (
                "a coverage digest in another form",
                "gap_ledger.analysis_coverage.records_digest:".into(),
                Box::new(|doc| doc["analysis_coverage"]["records_digest"] = json!("abc")),
            ),
        ),
        (
            "repo exposure",
            &exposure,
            (
                "a verify route in the receipt collection",
                format!("gap_ledger.records[{typed}].command_specs.receipt[0].role:"),
                Box::new(move |doc| {
                    let verify = doc["records"][typed]["command_specs"]["verify"][0].clone();
                    doc["records"][typed]["command_specs"]["receipt"] = json!([verify]);
                }),
            ),
        ),
        (
            "repo exposure",
            &exposure,
            (
                "a command route without its program",
                format!("gap_ledger.records[{typed}].command_specs.verify[0]:"),
                Box::new(move |doc| {
                    if let Some(spec) =
                        doc["records"][typed]["command_specs"]["verify"][0].as_object_mut()
                    {
                        spec.remove("program");
                    }
                }),
            ),
        ),
        (
            "records corpus",
            &corpus,
            (
                "a string gate predicate flag",
                format!("gap_ledger.records[{gated}].safe_gate_predicate.waived:"),
                Box::new(move |doc| {
                    doc["records"][gated]["safe_gate_predicate"]["waived"] = json!("no")
                }),
            ),
        ),
        (
            "blocked refusing source",
            &blocked,
            (
                "a blocked ledger with a record",
                "gap_ledger.records:".into(),
                Box::new(move |doc| doc["records"] = json!([record.clone()])),
            ),
        ),
        (
            "blocked refusing source",
            &blocked,
            (
                "a blocked ledger with no warnings",
                "gap_ledger.warnings:".into(),
                Box::new(|doc| doc["warnings"] = json!([])),
            ),
        ),
    ];
    let mut failures = Vec::new();
    for (form, document, (label, location, mutate)) in &mutations {
        conforms(document, &schema)
            .map_err(|error| format!("{form} must conform first: {error}"))?;
        let mut broken = (*document).clone();
        mutate(&mut broken);
        match conforms(&broken, &schema) {
            Ok(()) => failures.push(format!("{form}: {label} was accepted")),
            Err(error) if !error.contains(location.as_str()) => failures.push(format!(
                "{form}: {label} was rejected for another reason: {error} (expected {location})"
            )),
            Err(_) => {}
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}
