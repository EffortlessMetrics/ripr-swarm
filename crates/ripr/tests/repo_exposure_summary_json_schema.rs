//! The published repo-exposure summary schema, checked against bytes the real
//! command wrote.
//!
//! `schemas/ripr/repo-exposure-summary.schema.json` describes the document of
//! `ripr check --format repo-exposure-summary-json` (#17458). The fixture has
//! more files than the 25-row `top_files` cap and one `#[mutants::skip]`
//! owner, so one run reaches the truncated and owner opt-out forms; a second
//! run with an unresolvable base reaches the refusal form.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;
#[path = "common/published_schema.rs"]
mod published_schema;

use common::fixture_git::fixture_git_ok;

const SUMMARY_SCHEMA: &str = "schemas/ripr/repo-exposure-summary.schema.json";
/// One more module than the `top_files` cap, so the list is truncated.
const MODULES: usize = 26;

static FIXTURE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique(label: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "ripr-repo-summary-schema-{label}-{}-{stamp}-{}",
        std::process::id(),
        FIXTURE_COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

fn write(root: &Path, path: &str, text: &str) -> Result<(), String> {
    std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))
}

/// A one-commit package with [`MODULES`] modules, each holding one compared
/// function; the first module also holds a `#[mutants::skip]` owner.
fn fixture_repo(label: &str) -> Result<PathBuf, String> {
    let root = unique(label);
    for dir in ["src", "tests"] {
        std::fs::create_dir_all(root.join(dir))
            .map_err(|error| format!("create {dir}: {error}"))?;
    }
    fixture_git_ok(&root, &["init", "-q", "--initial-branch=main"])?;
    fixture_git_ok(&root, &["config", "user.email", "summary-schema@t.st"])?;
    fixture_git_ok(&root, &["config", "user.name", "summary-schema"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"summary_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(&root, ".gitignore", "/target/\n")?;
    let mut lib = String::new();
    for index in 1..=MODULES {
        lib.push_str(&format!("pub mod m{index};\n"));
        let mut module = format!("pub fn over(amount: i32) -> bool {{\n    amount > {index}\n}}\n");
        if index == 1 {
            module.push_str(
                "\n#[mutants::skip]\npub fn skipped(amount: i32) -> i32 {\n    amount + 1\n}\n",
            );
        }
        write(&root, &format!("src/m{index}.rs"), &module)?;
    }
    write(&root, "src/lib.rs", &lib)?;
    write(
        &root,
        "tests/over.rs",
        "#[test]\nfn big() {\n    assert!(summary_fixture::m1::over(10));\n}\n",
    )?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    Ok(root)
}

/// Runs `ripr check --format repo-exposure-summary-json` with `extra` and
/// parses stdout, which the refusal form also writes.
fn summary(root: &Path, extra: &[&str]) -> Result<Value, String> {
    let root_arg = root.display().to_string();
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args([
            "check",
            "--root",
            &root_arg,
            "--format",
            "repo-exposure-summary-json",
        ])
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

/// The ordinary summary and the refusal over one fixture.
fn rendered(label: &str) -> Result<(Value, Value), String> {
    let root = fixture_repo(label)?;
    let documents = (|| {
        Ok((
            summary(&root, &[])?,
            summary(&root, &["--base", "no-such-rev"])?,
        ))
    })();
    let _ = std::fs::remove_dir_all(&root);
    documents
}

fn conforms(document: &Value, schema: &Value) -> Result<(), String> {
    published_schema::check(document, schema, schema, "repo_exposure_summary")
}

#[test]
fn the_checker_covers_every_keyword_the_repo_exposure_summary_schema_uses() -> Result<(), String> {
    let schema = published_schema::read(SUMMARY_SCHEMA)?;
    let ignored = published_schema::unsupported_keywords(&schema);
    if ignored.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the conformance checker ignores these keywords of {SUMMARY_SCHEMA}, so it would under-check the schema: {ignored:?}"
        ))
    }
}

/// The ordinary summary and the refusal validate, and the run reached the
/// forms the schema distinguishes: truncated top files, an owner opt-out
/// disclosure and a refusal with its limitation.
#[test]
fn repo_exposure_summary_json_conforms_to_the_published_schema() -> Result<(), String> {
    let schema = published_schema::read(SUMMARY_SCHEMA)?;
    let (document, refusal) = rendered("conforms")?;
    conforms(&document, &schema).map_err(|error| format!("summary: {error}\n{document}"))?;
    conforms(&refusal, &schema).map_err(|error| format!("refusal: {error}\n{refusal}"))?;
    // An empty `--base` or `--root` is echoed verbatim into `metadata` by
    // the refusal; the schema must admit both.
    let root = fixture_repo("empty-echo")?;
    let echoed = (|| {
        let empty_base = summary(&root, &["--base", ""])?;
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&root)
            .args([
                "check",
                "--root",
                "",
                "--format",
                "repo-exposure-summary-json",
            ])
            .output()
            .map_err(|error| format!("spawn ripr check --root '': {error}"))?;
        let empty_root: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
            format!(
                "empty --root stdout is not JSON ({error}): {}",
                String::from_utf8_lossy(&output.stdout)
            )
        })?;
        Ok::<_, String>((empty_base, empty_root))
    })();
    let _ = std::fs::remove_dir_all(&root);
    let (empty_base, empty_root) = echoed?;
    for (label, echo) in [("empty --base", &empty_base), ("empty --root", &empty_root)] {
        conforms(echo, &schema).map_err(|error| format!("{label}: {error}\n{echo}"))?;
        if echo["run_status"] != json!("refused") {
            return Err(format!("{label} did not refuse: {echo}"));
        }
    }
    let observed = json!({
        "truncated": document["limits"]["top_files_truncated"],
        "top_files": document["top_files"].as_array().map(Vec::len),
        "top_files_total": document["limits"]["top_files_total"],
        "withheld": document["owner_opt_outs"]["withheld"],
        "refused": refusal["run_status"],
        "refusal_rows": refusal["top_files"].as_array().map(Vec::len),
    });
    let expected = json!({
        "truncated": true,
        "top_files": 25,
        "top_files_total": MODULES,
        "withheld": 1,
        "refused": "refused",
        "refusal_rows": 0,
    });
    if observed == expected {
        Ok(())
    } else {
        Err(format!(
            "the summary runs did not reach the expected forms: {observed} (expected {expected})"
        ))
    }
}

/// The negative experiment: the schema rejects a real summary once one
/// contract term is broken, and names that term.
#[test]
fn published_repo_exposure_summary_schema_rejects_documents_it_forbids() -> Result<(), String> {
    type Case = (&'static str, &'static str, fn(&mut Value));
    let schema = published_schema::read(SUMMARY_SCHEMA)?;
    let (document, refusal) = rendered("negative")?;
    conforms(&document, &schema)?;
    conforms(&refusal, &schema)?;
    let summary_cases: [Case; 11] = [
        ("unknown field", "`verdict`", |doc| {
            doc["verdict"] = json!(1)
        }),
        ("another version", "schema_version", |doc| {
            doc["schema_version"] = json!("0.2")
        }),
        ("another basis", "basis", |doc| {
            doc["basis"] = json!("finding_exposure")
        }),
        ("a missing grip class bucket", "`opaque`", |doc| {
            if let Some(object) = doc["metrics"]["grip_class"].as_object_mut() {
                object.remove("opaque");
            }
        }),
        ("a zero breakdown count", "gap_state", |doc| {
            doc["reason_breakdown"]["gap_state"]["made_up_state"] = json!(0)
        }),
        ("a 26th top file", "top_files", |doc| {
            if let Some(rows) = doc["top_files"].as_array_mut()
                && let Some(first) = rows.first().cloned()
            {
                rows.push(first);
            }
        }),
        ("a zero withheld count", "owner_opt_outs.withheld", |doc| {
            doc["owner_opt_outs"]["withheld"] = json!(0)
        }),
        (
            "a duplicated withheld seam id",
            "owner_opt_outs.seam_ids",
            |doc| {
                if let Some(ids) = doc["owner_opt_outs"]["seam_ids"].as_array_mut()
                    && let Some(first) = ids.first().cloned()
                {
                    ids.push(first);
                }
            },
        ),
        ("an unknown per-file grip class", "made_up_class", |doc| {
            doc["top_files"][0]["reason_breakdown"]["grip_class"]["made_up_class"] = json!(1)
        }),
        (
            "a zero per-file grip class count",
            "reason_breakdown.grip_class.opaque",
            |doc| doc["top_files"][0]["reason_breakdown"]["grip_class"]["opaque"] = json!(0),
        ),
        ("a missing field", "`limits`", |doc| {
            if let Some(object) = doc.as_object_mut() {
                object.remove("limits");
            }
        }),
    ];
    let refusal_cases: [Case; 3] = [
        ("a refusal with no limitation", "limitations", |doc| {
            if let Some(object) = doc.as_object_mut() {
                object.remove("limitations");
            }
        }),
        ("limitations with no run_status", "run_status", |doc| {
            if let Some(object) = doc.as_object_mut() {
                object.remove("run_status");
            }
        }),
        ("two limitations", "limitations", |doc| {
            if let Some(rows) = doc["limitations"].as_array_mut()
                && let Some(first) = rows.first().cloned()
            {
                rows.push(first);
            }
        }),
    ];
    let cases = summary_cases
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
                    "the published repo-exposure summary schema accepted a document the contract forbids: {label}"
                ));
            }
            // The error must name the term the mutation broke, so a later
            // schema edit cannot keep this passing for an unrelated reason.
            Err(error) if error.contains(location) => {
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
