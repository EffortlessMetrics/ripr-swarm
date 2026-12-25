//! The published repo seam inventory schema, checked against bytes the real
//! command wrote.
//!
//! `schemas/ripr/repo-seams.schema.json` describes the document of
//! `ripr check --format repo-seams-json` (#17458, #17932). The fixture has a
//! seam of every kind, a predicate whose branch only runs a side effect, a
//! span-less `match` keyword and one `#[mutants::skip]` owner, so one run
//! reaches each kind's discriminator and sink and the owner opt-out form. A
//! dirty tree with `--base`, a `--diff` file with an empty `--base` (echoed
//! unresolved), a tree outside Git and two refusals reach the other envelope
//! forms.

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

const SEAMS_SCHEMA: &str = "schemas/ripr/repo-seams.schema.json";

/// A patch for `--diff`. The repo-scoped format reads only that the file
/// exists, then echoes `--base` unresolved.
const CHANGE_PATCH: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-// before\n+// after\n";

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

static FIXTURE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique(label: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "ripr-repo-seams-schema-{label}-{}-{stamp}-{}",
        std::process::id(),
        FIXTURE_COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

fn write(root: &Path, path: &str, text: &str) -> Result<(), String> {
    std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))
}

/// A package holding [`LIB`] and one test; committed when `git` is true.
fn fixture_repo(label: &str, git: bool) -> Result<PathBuf, String> {
    let root = unique(label);
    for dir in ["src", "tests"] {
        std::fs::create_dir_all(root.join(dir))
            .map_err(|error| format!("create {dir}: {error}"))?;
    }
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"seams_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(&root, ".gitignore", "/target/\n")?;
    write(&root, "src/lib.rs", LIB)?;
    write(
        &root,
        "tests/over.rs",
        "#[test]\nfn big() {\n    assert!(seams_fixture::over(11));\n}\n",
    )?;
    if git {
        fixture_git_ok(&root, &["init", "-q", "--initial-branch=main"])?;
        fixture_git_ok(&root, &["config", "user.email", "seams-schema@t.st"])?;
        fixture_git_ok(&root, &["config", "user.name", "seams-schema"])?;
        fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
        fixture_git_ok(&root, &["add", "-A"])?;
        fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    }
    Ok(root)
}

/// Runs `ripr check --format repo-seams-json` in `root` with `extra` and
/// parses stdout, which the refusal form also writes.
fn seams(root: &Path, extra: &[&str]) -> Result<Value, String> {
    // Test temp directories can sit inside this repository's checkout; the
    // ceiling keeps Git discovery from reaching it, so a fixture without
    // `.git` is read as outside Git.
    let ceiling = root.parent().unwrap_or(root);
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .env("GIT_CEILING_DIRECTORIES", ceiling)
        .args(["check", "--format", "repo-seams-json"])
        .args(extra)
        .output()
        .map_err(|error| format!("spawn ripr check {extra:?}: {error}"))?;
    serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "ripr check {extra:?} exited {:?} and its stdout is not JSON ({error})\nstdout:\n{}\nstderr:\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

/// The documents every form of the command writes, labelled.
struct Rendered {
    inventory: Value,
    dirty_with_base: Value,
    diff_with_empty_base: Value,
    outside_git: Value,
    refused_base: Value,
    refused_root: Value,
}

fn rendered(label: &str) -> Result<Rendered, String> {
    let root = fixture_repo(label, true)?;
    let tracked = (|| {
        let inventory = seams(&root, &["--root", "."])?;
        let refused_base = seams(&root, &["--root", ".", "--base", "no-such-rev"])?;
        let refused_root = seams(&root, &["--root", ""])?;
        write(&root, "change.patch", CHANGE_PATCH)?;
        let diff_with_empty_base = seams(
            &root,
            &["--root", ".", "--diff", "change.patch", "--base", ""],
        )?;
        write(&root, "src/lib.rs", &format!("{LIB}// edited\n"))?;
        let dirty_with_base = seams(&root, &["--root", ".", "--base", "HEAD", "--mode", "fast"])?;
        Ok::<_, String>((
            inventory,
            refused_base,
            refused_root,
            diff_with_empty_base,
            dirty_with_base,
        ))
    })();
    let _ = std::fs::remove_dir_all(&root);
    let (inventory, refused_base, refused_root, diff_with_empty_base, dirty_with_base) = tracked?;
    let plain = fixture_repo(&format!("{label}-outside-git"), false)?;
    let outside_git = seams(&plain, &["--root", "."]);
    let _ = std::fs::remove_dir_all(&plain);
    Ok(Rendered {
        inventory,
        dirty_with_base,
        diff_with_empty_base,
        outside_git: outside_git?,
        refused_base,
        refused_root,
    })
}

fn conforms(document: &Value, schema: &Value) -> Result<(), String> {
    published_schema::check(document, schema, schema, "repo_seams")
}

#[test]
fn the_checker_covers_every_keyword_the_repo_seams_schema_uses() -> Result<(), String> {
    let schema = published_schema::read(SEAMS_SCHEMA)?;
    let ignored = published_schema::unsupported_keywords(&schema);
    if ignored.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the conformance checker ignores these keywords of {SEAMS_SCHEMA}, so it would under-check the schema: {ignored:?}"
        ))
    }
}

/// Every form validates, and the runs reached the forms the schema
/// distinguishes: each seam kind with its discriminator and sink, the
/// side-effect sink of a predicate, span-less and spanned seams, an owner
/// opt-out, a dirty tree with a base, a tree outside Git, and two refusals.
#[test]
fn repo_seams_json_conforms_to_the_published_schema() -> Result<(), String> {
    let schema = published_schema::read(SEAMS_SCHEMA)?;
    let rendered = rendered("conforms")?;
    for (label, document) in [
        ("inventory", &rendered.inventory),
        ("dirty tree with --base", &rendered.dirty_with_base),
        (
            "--diff with an empty --base",
            &rendered.diff_with_empty_base,
        ),
        ("tree outside Git", &rendered.outside_git),
        ("unresolvable --base", &rendered.refused_base),
        ("empty --root", &rendered.refused_root),
    ] {
        conforms(document, &schema).map_err(|error| format!("{label}: {error}\n{document}"))?;
    }
    let rows = rendered.inventory["seams"]
        .as_array()
        .ok_or("inventory has no seams array")?;
    let triples: BTreeSet<(String, String, String)> = rows
        .iter()
        .map(|seam| {
            (
                seam["kind"].as_str().unwrap_or("").to_string(),
                seam["required_discriminator"]["kind"]
                    .as_str()
                    .unwrap_or("")
                    .to_string(),
                seam["expected_sink"]["kind"]
                    .as_str()
                    .unwrap_or("")
                    .to_string(),
            )
        })
        .collect();
    let expected_triples: BTreeSet<(String, String, String)> = [
        ("call_presence", "call_site", "side_effect"),
        ("error_variant", "error_variant", "error_channel"),
        ("field_construction", "field_value", "output_field"),
        ("match_arm", "match_arm_taken", "return_value"),
        ("predicate_boundary", "boundary_value", "return_value"),
        ("predicate_boundary", "boundary_value", "side_effect"),
        ("return_value", "return_value", "return_value"),
        ("side_effect", "effect", "side_effect"),
    ]
    .iter()
    .map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string()))
    .collect();
    let observed = json!({
        "triples": triples.iter().map(|(a, b, c)| format!("{a}/{b}/{c}")).collect::<Vec<_>>(),
        "spanned": rows.iter().any(|seam| seam.get("column").is_some()),
        "span_less": rows.iter().any(|seam| seam.get("column").is_none()),
        "withheld": rendered.inventory["owner_opt_outs"]["withheld"],
        "dirty": rendered.dirty_with_base["artifact"]["analysis"]["worktree"],
        "base": rendered.dirty_with_base["artifact"]["analysis"]["base_revision"],
        "diff_empty_base": rendered.diff_with_empty_base["artifact"]["analysis"]["base_revision"],
        "outside_git_head": rendered.outside_git["artifact"]["repository"]["head"],
        "outside_git_worktree": rendered.outside_git["artifact"]["analysis"]["worktree"],
        "refused_base": rendered.refused_base["limitations"][0]["category"],
        "refused_root": rendered.refused_root["limitations"][0]["category"],
    });
    let expected = json!({
        "triples": expected_triples.iter().map(|(a, b, c)| format!("{a}/{b}/{c}")).collect::<Vec<_>>(),
        "spanned": true,
        "span_less": true,
        "withheld": 1,
        "dirty": "dirty",
        "base": "HEAD",
        "diff_empty_base": "",
        "outside_git_head": "unavailable",
        "outside_git_worktree": "unavailable",
        "refused_base": "base_unresolvable",
        "refused_root": "repository_root_unusable",
    });
    if observed == expected {
        Ok(())
    } else {
        Err(format!(
            "the repo seam runs did not reach the expected forms: {observed} (expected {expected})"
        ))
    }
}

/// The index of the first seam of `kind`, so a mutation targets a seam
/// whose kind fixes the value it breaks.
fn first_of(document: &Value, kind: &str) -> usize {
    document["seams"]
        .as_array()
        .and_then(|rows| rows.iter().position(|seam| seam["kind"] == kind))
        .unwrap_or(0)
}

/// The negative experiment: the schema rejects a real document once one
/// contract term is broken, and names that term.
#[test]
fn published_repo_seams_schema_rejects_documents_it_forbids() -> Result<(), String> {
    type Case = (&'static str, String, Box<dyn Fn(&mut Value)>);
    let schema = published_schema::read(SEAMS_SCHEMA)?;
    let rendered = rendered("negative")?;
    let document = rendered.inventory;
    let refusal = rendered.refused_base;
    conforms(&document, &schema)?;
    conforms(&refusal, &schema)?;
    let error_seam = first_of(&document, "error_variant");
    let predicate = first_of(&document, "predicate_boundary");
    let field = first_of(&document, "field_construction");
    let spanned = document["seams"]
        .as_array()
        .and_then(|rows| rows.iter().position(|seam| seam.get("column").is_some()))
        .unwrap_or(0);
    let inventory_cases: Vec<Case> = vec![
        (
            "unknown field",
            "`verdict`".into(),
            Box::new(|doc| doc["verdict"] = json!(1)),
        ),
        (
            "another version",
            "repo_seams.schema_version:".into(),
            Box::new(|doc| doc["schema_version"] = json!("0.4")),
        ),
        (
            "another scope",
            "repo_seams.scope:".into(),
            Box::new(|doc| doc["scope"] = json!("diff")),
        ),
        (
            "no artifact envelope",
            "`artifact`".into(),
            Box::new(|doc| {
                if let Some(object) = doc.as_object_mut() {
                    object.remove("artifact");
                }
            }),
        ),
        (
            "an exposure artifact kind",
            "repo_seams.artifact.kind:".into(),
            Box::new(|doc| doc["artifact"]["kind"] = json!("repo_exposure")),
        ),
        (
            "the exposure analysis format",
            "repo_seams.artifact.analysis.format:".into(),
            Box::new(|doc| doc["artifact"]["analysis"]["format"] = json!("repo-exposure-json")),
        ),
        (
            "an unknown analysis mode",
            "repo_seams.artifact.analysis.mode:".into(),
            Box::new(|doc| doc["artifact"]["analysis"]["mode"] = json!("thorough")),
        ),
        (
            "a numeric base revision",
            "repo_seams.artifact.analysis.base_revision:".into(),
            Box::new(|doc| doc["artifact"]["analysis"]["base_revision"] = json!(7)),
        ),
        (
            "a short content digest",
            "repo_seams.artifact.content_sha256:".into(),
            Box::new(|doc| doc["artifact"]["content_sha256"] = json!("sha256:00")),
        ),
        (
            "an uppercase seam id",
            "repo_seams.seams[0].seam_id:".into(),
            Box::new(|doc| doc["seams"][0]["seam_id"] = json!("D183C08082649B5F")),
        ),
        (
            "an unknown seam kind",
            "repo_seams.seams[0].kind:".into(),
            Box::new(|doc| doc["seams"][0]["kind"] = json!("validation_branch")),
        ),
        (
            "an error seam with a boundary discriminator",
            format!("repo_seams.seams[{error_seam}].required_discriminator.kind:"),
            Box::new(move |doc| {
                doc["seams"][error_seam]["required_discriminator"]["kind"] = json!("boundary_value")
            }),
        ),
        (
            "a predicate with an error-channel sink",
            format!("repo_seams.seams[{predicate}].expected_sink.kind:"),
            Box::new(move |doc| {
                doc["seams"][predicate]["expected_sink"]["kind"] = json!("error_channel")
            }),
        ),
        (
            "a field seam with a return sink",
            format!("repo_seams.seams[{field}].expected_sink.kind:"),
            Box::new(move |doc| {
                doc["seams"][field]["expected_sink"]["kind"] = json!("return_value")
            }),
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
            "line zero",
            "repo_seams.seams[0].line:".into(),
            Box::new(|doc| doc["seams"][0]["line"] = json!(0)),
        ),
        (
            "a zero withheld count",
            "repo_seams.owner_opt_outs.withheld:".into(),
            Box::new(|doc| doc["owner_opt_outs"]["withheld"] = json!(0)),
        ),
        (
            "a limitation on a completed inventory",
            "repo_seams.limitations:".into(),
            Box::new(|doc| {
                doc["limitations"] = json!([{"category": "x", "repair_route": "y", "message": "z"}])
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
            "a refusal with seams",
            "repo_seams.seams:".into(),
            Box::new(|doc| {
                doc["seams"] = json!([{
                    "seam_id": "d183c08082649b5f",
                    "kind": "return_value",
                    "file": "src/lib.rs",
                    "line": 1,
                    "owner": "src/lib.rs::f",
                    "expression": "1",
                    "required_discriminator": {"kind": "return_value", "description": "1"},
                    "expected_sink": {"kind": "return_value"}
                }])
            }),
        ),
        (
            "a refusal with an artifact envelope",
            "repo_seams.artifact:".into(),
            Box::new(|doc| doc["artifact"] = json!({})),
        ),
        (
            "two limitations",
            "repo_seams.limitations:".into(),
            Box::new(|doc| {
                if let Some(rows) = doc["limitations"].as_array_mut()
                    && let Some(first) = rows.first().cloned()
                {
                    rows.push(first);
                }
            }),
        ),
    ];
    let cases = inventory_cases
        .iter()
        .map(|case| (&document, case))
        .chain(refusal_cases.iter().map(|case| (&refusal, case)));
    for (original, (label, location, mutate)) in cases {
        let mut mutated = original.clone();
        mutate(&mut mutated);
        if &mutated == original {
            return Err(format!("{label}: the mutation changed nothing"));
        }
        match conforms(&mutated, &schema) {
            Ok(()) => {
                return Err(format!(
                    "the published repo seams schema accepted a document the contract forbids: {label}"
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
