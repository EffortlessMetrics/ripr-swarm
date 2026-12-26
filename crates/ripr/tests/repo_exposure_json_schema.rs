//! The published repo exposure schema, checked against bytes the real
//! commands wrote.
//!
//! `schemas/ripr/repo-exposure.schema.json` describes the document of
//! `ripr check --format repo-exposure-json` and the `repo-exposure.json` that
//! `ripr pilot` writes (#17458, #17932). The fixture has a seam of every kind,
//! tests that grip some of them strongly and others not at all, and one
//! `#[mutants::skip]` owner. Further runs reach the seam limit, a declined
//! non-UTF-8 file, a tree outside Git, a refusal and the pilot's seam and
//! byte budgets.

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

const EXPOSURE_SCHEMA: &str = "schemas/ripr/repo-exposure.schema.json";
const PACKET_SCHEMA: &str = "schemas/ripr/agent-packet.schema.json";

const LIB: &str = r#"pub struct Acc {
    pub count: i32,
    pub total: i32,
}

#[derive(Debug)]
pub enum E {
    Neg,
}

pub fn over(a: i32) -> bool {
    a > 10
}

pub fn check(a: i32) -> Result<i32, E> {
    if a < 0 {
        return Err(E::Neg);
    }
    Ok(a * 2)
}

pub fn build(a: i32) -> Acc {
    Acc { count: a, total: a + 1 }
}

impl Acc {
    pub fn bump(&mut self) {
        self.count += 1;
    }
}

pub fn pick(a: i32) -> &'static str {
    match a {
        0 => "zero",
        _ => "other",
    }
}

pub fn save(v: &mut Vec<i32>, a: i32) {
    if a > 3 {
        v.push(a);
    }
}

pub fn shout(a: i32) {
    if a > 5 {
        println!("{a}");
    }
}

#[mutants::skip]
pub fn skipped(a: i32) -> i32 {
    a + 1
}
"#;

const TESTS: &str = "#[test]
fn big() {
    assert!(exposure_fixture::over(11));
    assert!(!exposure_fixture::over(10));
}

#[test]
fn picks() {
    assert_eq!(exposure_fixture::pick(0), \"zero\");
    assert_eq!(exposure_fixture::pick(1), \"other\");
}
";

static FIXTURE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique(label: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "ripr-repo-exposure-schema-{label}-{}-{stamp}-{}",
        std::process::id(),
        FIXTURE_COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

fn write(root: &Path, path: &str, bytes: &[u8]) -> Result<(), String> {
    std::fs::write(root.join(path), bytes).map_err(|error| format!("write {path}: {error}"))
}

/// A package holding [`LIB`] and [`TESTS`]; committed when `git` is true.
fn fixture_repo(label: &str, git: bool) -> Result<PathBuf, String> {
    let root = unique(label);
    for dir in ["src", "tests"] {
        std::fs::create_dir_all(root.join(dir))
            .map_err(|error| format!("create {dir}: {error}"))?;
    }
    write(
        &root,
        "Cargo.toml",
        b"[package]\nname = \"exposure_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(&root, ".gitignore", b"/target/\n")?;
    write(&root, "src/lib.rs", LIB.as_bytes())?;
    write(&root, "tests/grip.rs", TESTS.as_bytes())?;
    if git {
        fixture_git_ok(&root, &["init", "-q", "--initial-branch=main"])?;
        fixture_git_ok(&root, &["config", "user.email", "exposure-schema@t.st"])?;
        fixture_git_ok(&root, &["config", "user.name", "exposure-schema"])?;
        fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
        fixture_git_ok(&root, &["add", "-A"])?;
        fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    }
    Ok(root)
}

/// Runs the built `ripr` in `root` with `args` and `env`. The Git ceiling
/// keeps discovery from reaching this repository's checkout, where test
/// temp directories can sit, so a fixture without `.git` is outside Git.
fn run(root: &Path, args: &[&str], env: &[(&str, &str)]) -> Result<std::process::Output, String> {
    let ceiling = root.parent().unwrap_or(root);
    let mut command = Command::new(env!("CARGO_BIN_EXE_ripr"));
    command
        .current_dir(root)
        .env("GIT_CEILING_DIRECTORIES", ceiling)
        .args(args);
    for (key, value) in env {
        command.env(key, value);
    }
    command
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))
}

fn parse(label: &str, bytes: &[u8], output: &std::process::Output) -> Result<Value, String> {
    serde_json::from_slice(bytes).map_err(|error| {
        format!(
            "{label}: ripr exited {:?} and its document is not JSON ({error})\nstdout:\n{}\nstderr:\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

/// `ripr check --format repo-exposure-json`; stdout carries the refusal form too.
fn exposure(root: &Path, extra: &[&str], env: &[(&str, &str)]) -> Result<Value, String> {
    let mut args = vec!["check", "--root", ".", "--format", "repo-exposure-json"];
    args.extend_from_slice(extra);
    let output = run(root, &args, env)?;
    parse(&format!("ripr check {extra:?}"), &output.stdout, &output)
}

/// `ripr pilot` into `out`, then its `repo-exposure.json`.
fn pilot(root: &Path, out: &str, env: &[(&str, &str)]) -> Result<Value, String> {
    let output = run(
        root,
        &["pilot", "--root", ".", "--out", out, "--quiet"],
        env,
    )?;
    let path = root.join(out).join("repo-exposure.json");
    let bytes = std::fs::read(&path).map_err(|error| {
        format!(
            "ripr pilot exited {:?} and wrote no {} ({error})\nstderr:\n{}",
            output.status.code(),
            path.display(),
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    parse("ripr pilot", &bytes, &output)
}

/// The documents every reachable form writes, labelled.
struct Rendered {
    inventory: Value,
    seam_limit: Value,
    declined: Value,
    outside_git: Value,
    refused: Value,
    pilot: Value,
    pilot_seam_budget: Value,
    pilot_byte_bound: Value,
}

fn rendered(label: &str) -> Result<Rendered, String> {
    let root = fixture_repo(label, true)?;
    let tracked = (|| {
        let inventory = exposure(&root, &[], &[])?;
        let seam_limit = exposure(&root, &[], &[("RIPR_REPO_EXPOSURE_SEAM_LIMIT", "1")])?;
        let refused = exposure(&root, &["--base", "no-such-rev"], &[])?;
        let pilot_full = pilot(&root, "target/pilot-full", &[])?;
        let pilot_seam_budget = pilot(
            &root,
            "target/pilot-seams",
            &[("RIPR_PILOT_SEAM_BUDGET", "2")],
        )?;
        let pilot_byte_bound = pilot(
            &root,
            "target/pilot-bytes",
            &[("RIPR_PILOT_REPO_EXPOSURE_BYTES", "2000")],
        )?;
        // A file that is not UTF-8 is declined by the Rust parse limit.
        write(
            &root,
            "src/latin1.rs",
            b"pub fn odd(v: i32) -> i32 {\n    if v > 1 { 2 } else { 3 }\n}\n// caf\xe9\n",
        )?;
        let declined = exposure(&root, &[], &[])?;
        Ok::<_, String>((
            inventory,
            seam_limit,
            refused,
            pilot_full,
            pilot_seam_budget,
            pilot_byte_bound,
            declined,
        ))
    })();
    let _ = std::fs::remove_dir_all(&root);
    let (inventory, seam_limit, refused, pilot, pilot_seam_budget, pilot_byte_bound, declined) =
        tracked?;
    let plain = fixture_repo(&format!("{label}-outside-git"), false)?;
    let outside_git = exposure(&plain, &[], &[]);
    let _ = std::fs::remove_dir_all(&plain);
    Ok(Rendered {
        inventory,
        seam_limit,
        declined,
        outside_git: outside_git?,
        refused,
        pilot,
        pilot_seam_budget,
        pilot_byte_bound,
    })
}

fn conforms(document: &Value, schema: &Value) -> Result<(), String> {
    published_schema::check(document, schema, schema, "repo_exposure")
}

#[test]
fn the_checker_covers_every_keyword_the_repo_exposure_schema_uses() -> Result<(), String> {
    let schema = published_schema::read(EXPOSURE_SCHEMA)?;
    let ignored = published_schema::unsupported_keywords(&schema);
    if ignored.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the conformance checker ignores these keywords of {EXPOSURE_SCHEMA}, so it would under-check the schema: {ignored:?}"
        ))
    }
}

/// The names of `name` and every `$defs` entry it reaches through local refs.
fn reached_defs(schema: &Value, name: &str, seen: &mut BTreeSet<String>) {
    fn refs(node: &Value, out: &mut Vec<String>) {
        match node {
            Value::Object(map) => {
                if let Some(target) = map.get("$ref").and_then(Value::as_str)
                    && let Some(def) = target.strip_prefix("#/$defs/")
                {
                    out.push(def.to_string());
                }
                map.values().for_each(|value| refs(value, out));
            }
            Value::Array(items) => items.iter().for_each(|value| refs(value, out)),
            _ => {}
        }
    }
    if !seen.insert(name.to_string()) {
        return;
    }
    let mut found = Vec::new();
    refs(&schema["$defs"][name], &mut found);
    for def in found {
        reached_defs(schema, &def, seen);
    }
}

/// The seam `evidence_record` is the agent packet's Lane 1 projection, so
/// the copied definitions must stay equal to the packet schema's (the test
/// checker resolves only local refs, which is why they are copied).
#[test]
fn evidence_record_defs_match_the_agent_packet_schema() -> Result<(), String> {
    let exposure = published_schema::read(EXPOSURE_SCHEMA)?;
    let packet = published_schema::read(PACKET_SCHEMA)?;
    let mut names = BTreeSet::new();
    reached_defs(&packet, "evidence_record", &mut names);
    if names.len() < 2 {
        return Err(format!("evidence_record reached too few defs: {names:?}"));
    }
    for name in &names {
        let copied = &exposure["$defs"][name];
        let source = &packet["$defs"][name];
        if copied != source {
            return Err(format!(
                "$defs.{name} in {EXPOSURE_SCHEMA} differs from {PACKET_SCHEMA}; copy it again"
            ));
        }
    }
    Ok(())
}

fn categories(document: &Value) -> Vec<String> {
    document["limitations"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row["category"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// A root with its own `[workspace]` and `Cargo.lock` takes no Cargo input
/// from a parent directory, so the run emits `portable_workspace_identity`
/// (#10166) even when the test temp directory sits inside this checkout. The
/// other fixtures have neither, so they may not reach the property.
#[test]
fn repo_exposure_json_with_a_portable_identity_conforms() -> Result<(), String> {
    let schema = published_schema::read(EXPOSURE_SCHEMA)?;
    let root = fixture_repo("portable-identity", false)?;
    let document = (|| {
        write(
            &root,
            "Cargo.toml",
            b"[package]\nname = \"exposure_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )?;
        write(
            &root,
            "Cargo.lock",
            b"version = 4\n\n[[package]]\nname = \"exposure_fixture\"\nversion = \"0.1.0\"\n",
        )?;
        exposure(&root, &[], &[])
    })();
    let _ = std::fs::remove_dir_all(&root);
    let document = document?;
    if document["portable_workspace_identity"].as_str().is_none() {
        return Err(format!(
            "no portable_workspace_identity; run_status {}",
            document["run_status"]
        ));
    }
    conforms(&document, &schema)
}

/// Every form validates, and the runs reached the forms the schema
/// distinguishes.
#[test]
fn repo_exposure_json_conforms_to_the_published_schema() -> Result<(), String> {
    let schema = published_schema::read(EXPOSURE_SCHEMA)?;
    let rendered = rendered("conforms")?;
    let forms = [
        ("inventory", &rendered.inventory),
        ("seam limit", &rendered.seam_limit),
        ("declined file", &rendered.declined),
        ("tree outside Git", &rendered.outside_git),
        ("unresolvable --base", &rendered.refused),
        ("pilot", &rendered.pilot),
        ("pilot seam budget", &rendered.pilot_seam_budget),
        ("pilot byte bound", &rendered.pilot_byte_bound),
    ];
    for (label, document) in forms {
        conforms(document, &schema).map_err(|error| format!("{label}: {error}\n{document}"))?;
    }
    let rows = rendered.inventory["seams"]
        .as_array()
        .ok_or("inventory has no seams array")?;
    let kinds: BTreeSet<&str> = rows
        .iter()
        .filter_map(|seam| seam["kind"].as_str())
        .collect();
    let headline: BTreeSet<(String, bool)> = rows
        .iter()
        .filter_map(|seam| {
            Some((
                seam["grip_class"].as_str()?.to_string(),
                seam["headline_eligible"].as_bool()?,
            ))
        })
        .collect();
    let observed = json!({
        "kinds": kinds,
        "headline": headline.iter().map(|(class, eligible)| format!("{class}={eligible}")).collect::<Vec<_>>(),
        "withheld": rendered.inventory["owner_opt_outs"]["withheld"],
        "spanned": rows.iter().any(|seam| seam.get("column").is_some()),
        "span_less": rows.iter().any(|seam| seam.get("column").is_none()),
        "status": forms.iter().map(|(label, document)| format!("{label}: {}", document["run_status"].as_str().unwrap_or(""))).collect::<Vec<_>>(),
        "categories": forms.iter().map(|(label, document)| format!("{label}: {:?}", categories(document))).collect::<Vec<_>>(),
        "pilot_artifact": [rendered.pilot.get("artifact").is_some(), rendered.pilot_byte_bound.get("artifact").is_some()],
        "outside_git_head": rendered.outside_git["artifact"]["repository"]["head"],
    });
    let expected = json!({
        "kinds": ["call_presence", "error_variant", "field_construction", "match_arm", "predicate_boundary", "return_value", "side_effect"],
        "headline": ["strongly_gripped=false", "ungripped=true", "weakly_gripped=true"],
        "withheld": 1,
        "spanned": true,
        "span_less": true,
        "status": [
            "inventory: complete",
            "seam limit: seam_limit_applied",
            "declined file: limited_declined_files",
            "tree outside Git: complete",
            "unresolvable --base: refused",
            "pilot: complete",
            "pilot seam budget: seam_limit_applied",
            "pilot byte bound: limited_repo_exposure_bytes",
        ],
        "categories": [
            "inventory: []",
            "seam limit: [\"repo_seam_limit_applied\"]",
            "declined file: [\"rust_files_declined\"]",
            "tree outside Git: []",
            "unresolvable --base: [\"base_unresolvable\"]",
            "pilot: []",
            "pilot seam budget: [\"pilot_seam_budget_applied\"]",
            "pilot byte bound: [\"pilot_repo_exposure_byte_bound_applied\"]",
        ],
        "pilot_artifact": [true, false],
        "outside_git_head": "unavailable",
    });
    if observed == expected {
        Ok(())
    } else {
        Err(format!(
            "the repo exposure runs did not reach the expected forms:\n{observed:#}\nexpected:\n{expected:#}"
        ))
    }
}

/// The index of the first seam whose `grip_class` is `class`.
fn first_class(document: &Value, class: &str) -> Result<usize, String> {
    document["seams"]
        .as_array()
        .and_then(|rows| rows.iter().position(|seam| seam["grip_class"] == class))
        .ok_or_else(|| format!("no {class} seam in the inventory"))
}

/// The negative experiment: the schema rejects a real document once one
/// contract term is broken, and names that term.
#[test]
fn published_repo_exposure_schema_rejects_documents_it_forbids() -> Result<(), String> {
    type Case = (&'static str, String, Box<dyn Fn(&mut Value)>);
    let schema = published_schema::read(EXPOSURE_SCHEMA)?;
    let rendered = rendered("negative")?;
    let document = rendered.inventory;
    let refusal = rendered.refused;
    let limited = rendered.seam_limit;
    let byte_bound = rendered.pilot_byte_bound;
    for form in [&document, &refusal, &limited, &byte_bound] {
        conforms(form, &schema)?;
    }
    let strong = first_class(&document, "strongly_gripped")?;
    let ungripped = first_class(&document, "ungripped")?;
    let spanned = document["seams"]
        .as_array()
        .and_then(|rows| rows.iter().position(|seam| seam.get("column").is_some()))
        .ok_or("no spanned seam in the inventory")?;
    let inventory_cases: Vec<Case> = vec![
        (
            "unknown field",
            "`verdict`".into(),
            Box::new(|doc| doc["verdict"] = json!(1)),
        ),
        (
            "another version",
            "repo_exposure.schema_version:".into(),
            Box::new(|doc| doc["schema_version"] = json!("0.4")),
        ),
        (
            "another scope",
            "repo_exposure.scope:".into(),
            Box::new(|doc| doc["scope"] = json!("diff")),
        ),
        (
            "an unknown run status",
            "repo_exposure.run_status:".into(),
            Box::new(|doc| doc["run_status"] = json!("partial")),
        ),
        (
            "a seam inventory artifact kind",
            "repo_exposure.artifact.kind:".into(),
            Box::new(|doc| doc["artifact"]["kind"] = json!("repo_seams")),
        ),
        (
            "a short content digest",
            "repo_exposure.artifact.content_sha256:".into(),
            Box::new(|doc| doc["artifact"]["content_sha256"] = json!("sha256:00")),
        ),
        (
            "a negative metric",
            "repo_exposure.metrics.ungripped:".into(),
            Box::new(|doc| doc["metrics"]["ungripped"] = json!(-1)),
        ),
        (
            "a metrics block missing a grip class",
            "missing required field `opaque`".into(),
            Box::new(|doc| {
                if let Some(object) = doc["metrics"].as_object_mut() {
                    object.remove("opaque");
                }
            }),
        ),
        (
            "an unknown grip class",
            format!("repo_exposure.seams[{strong}].grip_class:"),
            Box::new(move |doc| doc["seams"][strong]["grip_class"] = json!("fully_gripped")),
        ),
        (
            "a strongly gripped seam counted in the headline",
            format!("repo_exposure.seams[{strong}].headline_eligible:"),
            Box::new(move |doc| doc["seams"][strong]["headline_eligible"] = json!(true)),
        ),
        (
            "an ungripped seam left out of the headline",
            format!("repo_exposure.seams[{ungripped}].headline_eligible:"),
            Box::new(move |doc| doc["seams"][ungripped]["headline_eligible"] = json!(false)),
        ),
        (
            "an uppercase seam id",
            "repo_exposure.seams[0].seam_id:".into(),
            Box::new(|doc| doc["seams"][0]["seam_id"] = json!("D183C08082649B5F")),
        ),
        (
            "an unknown seam kind",
            "repo_exposure.seams[0].kind:".into(),
            Box::new(|doc| doc["seams"][0]["kind"] = json!("validation_branch")),
        ),
        (
            "an unknown evidence stage value",
            "repo_exposure.seams[0].evidence.".into(),
            Box::new(|doc| {
                if let Some(object) = doc["seams"][0]["evidence"].as_object_mut()
                    && let Some(key) = object.keys().next().cloned()
                {
                    object.insert(key, json!("maybe"));
                }
            }),
        ),
        (
            "an evidence record with an unknown field",
            "repo_exposure.seams[0].evidence_record".into(),
            Box::new(|doc| doc["seams"][0]["evidence_record"]["verdict"] = json!(1)),
        ),
        (
            "nine related tests",
            "repo_exposure.seams[0].related_tests:".into(),
            Box::new(|doc| {
                let row = doc["seams"][0]["related_tests"]
                    .as_array()
                    .and_then(|rows| rows.first().cloned())
                    .unwrap_or_else(|| json!({}));
                doc["seams"][0]["related_tests"] = json!(vec![row; 9]);
            }),
        ),
        (
            "line zero",
            "repo_exposure.seams[0].line:".into(),
            Box::new(|doc| doc["seams"][0]["line"] = json!(0)),
        ),
        (
            "a column with no end",
            "`column` requires `end_line`".into(),
            Box::new(move |doc| {
                if let Some(object) = doc["seams"][spanned].as_object_mut() {
                    object.remove("end_line");
                    object.remove("end_column");
                }
            }),
        ),
        (
            "a zero withheld count",
            "repo_exposure.owner_opt_outs.withheld:".into(),
            Box::new(|doc| doc["owner_opt_outs"]["withheld"] = json!(0)),
        ),
        (
            "a seam-limit entry on a completed run",
            "repo_exposure.limitations[0]:".into(),
            Box::new(|doc| {
                doc["limitations"] = json!([{
                    "category": "repo_seam_limit_applied",
                    "seams_analyzed": 1,
                    "seams_total": 8,
                    "limit_source": "configured",
                    "control": "RIPR_REPO_EXPOSURE_SEAM_LIMIT",
                    "repair_route": "Raise the limit."
                }])
            }),
        ),
        (
            "a refusal limitation on a completed run",
            "repo_exposure.limitations[0]:".into(),
            Box::new(|doc| {
                doc["limitations"] =
                    json!([{"category": "base_unresolvable", "repair_route": "y", "message": "z"}])
            }),
        ),
    ];
    let refusal_cases: Vec<Case> = vec![
        (
            "a refusal with no limitation",
            "`limitations`".into(),
            Box::new(|doc| {
                if let Some(object) = doc.as_object_mut() {
                    object.remove("limitations");
                }
            }),
        ),
        (
            "a refusal that counts a seam",
            "repo_exposure.metrics.seams_total:".into(),
            Box::new(|doc| doc["metrics"]["seams_total"] = json!(1)),
        ),
        (
            "a refusal with an artifact envelope",
            "repo_exposure.artifact:".into(),
            Box::new(|doc| doc["artifact"] = json!({})),
        ),
    ];
    let limited_cases: Vec<Case> = vec![
        (
            "a seam limit with no limitation",
            "`limitations`".into(),
            Box::new(|doc| {
                if let Some(object) = doc.as_object_mut() {
                    object.remove("limitations");
                }
            }),
        ),
        (
            "a seam limit naming another control",
            "repo_exposure.limitations[0]:".into(),
            Box::new(|doc| doc["limitations"][0]["control"] = json!("RIPR_SEAMS")),
        ),
    ];
    let byte_bound_cases: Vec<Case> = vec![
        (
            "a population with no population total",
            "`population` requires `population_seams_total`".into(),
            Box::new(|doc| {
                if let Some(object) = doc["metrics"].as_object_mut() {
                    object.remove("population_seams_total");
                }
            }),
        ),
        (
            "a byte bound naming another control",
            "repo_exposure.limitations[0]:".into(),
            Box::new(|doc| doc["limitations"][0]["control"] = json!("RIPR_BYTES")),
        ),
    ];
    let cases = inventory_cases
        .iter()
        .map(|case| (&document, case))
        .chain(refusal_cases.iter().map(|case| (&refusal, case)))
        .chain(limited_cases.iter().map(|case| (&limited, case)))
        .chain(byte_bound_cases.iter().map(|case| (&byte_bound, case)));
    for (original, (label, location, mutate)) in cases {
        let mut mutated = original.clone();
        mutate(&mut mutated);
        if &mutated == original {
            return Err(format!("{label}: the mutation changed nothing"));
        }
        match conforms(&mutated, &schema) {
            Ok(()) => {
                return Err(format!(
                    "the published repo exposure schema accepted a document the contract forbids: {label}"
                ));
            }
            // The error must name the term the mutation broke, so a later
            // schema edit cannot keep this passing for an unrelated reason.
            Err(error) if error.contains(location.as_str()) => {
                println!("rejected as expected ({label}): {error}")
            }
            Err(error) => {
                return Err(format!(
                    "{label}: rejected, but not at `{location}`: {error}"
                ));
            }
        }
    }
    Ok(())
}
