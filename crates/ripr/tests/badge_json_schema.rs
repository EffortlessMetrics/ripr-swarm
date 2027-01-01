//! The published native badge schema, checked against bytes the real command
//! wrote.
//!
//! `schemas/ripr/badge.schema.json` describes the document of
//! `ripr check --format badge-json`, `badge-plus-json`, `repo-badge-json` and
//! `repo-badge-plus-json` (#17458). Each format is rendered over a small
//! fixture and validated, in these forms: a diff badge with findings and one
//! with no analysis subject, repo badges in the `actionable`, `limited` and
//! `zero_actionable` public states, the `ripr+` badges with and without a
//! test-efficiency report, the `--gap-ledger` projection and the refusal
//! badge. The incomplete-analysis and preview-skipped forms are committed
//! captures checked by `cargo xtask check-verification-contracts`.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;
#[path = "common/published_schema.rs"]
mod published_schema;

use common::fixture_git::fixture_git_ok;

const BADGE_SCHEMA: &str = "schemas/ripr/badge.schema.json";
const CHECK_SCHEMA: &str = "schemas/ripr/check.schema.json";
const GAP_LEDGER: &str =
    "fixtures/first_successful_pr/boundary-gap/inputs/reports/gap-decision-ledger.json";
/// The `$defs` the badge schema copies from the check schema for its
/// `analysis_outcome` field.
const SHARED_OUTCOME_DEFS: &[&str] = &[
    "analysis_outcome",
    "analysis_identity",
    "analysis_counts",
    "analysis_limitation",
    "recovery",
    "nullable_string",
];

static FIXTURE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique(label: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "ripr-badge-schema-{label}-{}-{stamp}-{}",
        std::process::id(),
        FIXTURE_COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

fn write(root: &Path, path: &str, text: &str) -> Result<(), String> {
    std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))
}

/// A one-commit Rust package with two functions and one test, so a seam
/// limit of one caps the repo inventory. The tree is clean; `change` adds
/// a behavior change for the diff badges.
fn fixture_repo(label: &str) -> Result<PathBuf, String> {
    let root = unique(label);
    for dir in ["src", "tests"] {
        std::fs::create_dir_all(root.join(dir))
            .map_err(|error| format!("create {dir}: {error}"))?;
    }
    fixture_git_ok(&root, &["init", "-q", "--initial-branch=main"])?;
    fixture_git_ok(&root, &["config", "user.email", "badge-schema@t.st"])?;
    fixture_git_ok(&root, &["config", "user.name", "badge-schema"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"badge_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(&root, ".gitignore", "/target/\n")?;
    write(
        &root,
        "src/lib.rs",
        "pub fn over(amount: i32, threshold: i32) -> bool {\n    amount > threshold\n}\n\npub fn under(amount: i32, threshold: i32) -> bool {\n    amount < threshold\n}\n",
    )?;
    write(
        &root,
        "tests/over.rs",
        "use badge_fixture::over;\n#[test]\nfn big() {\n    assert!(over(10, 1));\n}\n",
    )?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    Ok(root)
}

/// Changes `over`'s comparison in the working tree so the diff badges have
/// a changed behavior to count.
fn change(root: &Path) -> Result<(), String> {
    write(
        root,
        "src/lib.rs",
        "pub fn over(amount: i32, threshold: i32) -> bool {\n    amount >= threshold\n}\n\npub fn under(amount: i32, threshold: i32) -> bool {\n    amount < threshold\n}\n",
    )
}

/// Writes the documented minimum `test-efficiency.json` shape
/// (docs/BADGE_ADOPTION.md) so the `ripr+` formats take their measured path.
fn write_test_efficiency_report(root: &Path) -> Result<(), String> {
    let reports = root.join("target/ripr/reports");
    std::fs::create_dir_all(&reports).map_err(|error| format!("create reports: {error}"))?;
    let report = json!({
        "schema_version": "0.1",
        "tests": [
            {
                "name": "big",
                "class": "smoke_only",
                "path": "tests/over.rs",
                "reached_owners": ["badge_fixture::over"]
            }
        ],
        "metrics": {
            "tests_scanned": 1,
            "reason_counts": { "smoke_oracle_only": 1 }
        }
    });
    std::fs::write(reports.join("test-efficiency.json"), report.to_string())
        .map_err(|error| format!("write test-efficiency.json: {error}"))
}

/// Runs `ripr check` with `args` against `root` and parses stdout, which
/// every badge format writes, refusals included.
fn badge(root: &Path, args: &[&str]) -> Result<Value, String> {
    badge_with_env(root, &[], args)
}

/// [`badge`] with extra environment variables for the child.
fn badge_with_env(root: &Path, envs: &[(&str, &str)], args: &[&str]) -> Result<Value, String> {
    let root_arg = root.display().to_string();
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--root", &root_arg])
        .args(args)
        .envs(envs.iter().copied())
        .output()
        .map_err(|error| format!("spawn ripr check {args:?}: {error}"))?;
    serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "ripr check {args:?} exited {:?} and its stdout is not JSON ({error})\nstdout:\n{}\nstderr:\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

fn conforms(document: &Value, schema: &Value) -> Result<(), String> {
    published_schema::check(document, schema, schema, "badge")
}

fn repo_path(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative)
}

/// The documents the badge formats write over one fixture, labelled with
/// the run that produced them.
fn rendered_badges() -> Result<Vec<(String, Value)>, String> {
    let root = fixture_repo("forms")?;
    let ledger = repo_path(GAP_LEDGER).display().to_string();
    let collected = (|| {
        let mut documents = Vec::new();
        documents.push((
            "repo-badge-json under a seam limit".to_string(),
            badge_with_env(
                &root,
                &[("RIPR_REPO_EXPOSURE_SEAM_LIMIT", "1")],
                &["--format", "repo-badge-json"],
            )?,
        ));
        documents.push((
            "badge-json on a clean tree".to_string(),
            badge(&root, &["--base", "HEAD", "--format", "badge-json"])?,
        ));
        change(&root)?;
        let mut run = |label: &str, args: &[&str]| -> Result<(), String> {
            documents.push((label.to_string(), badge(&root, args)?));
            Ok(())
        };
        run("badge-json", &["--base", "HEAD", "--format", "badge-json"])?;
        run(
            "badge-plus-json without a report",
            &["--base", "HEAD", "--format", "badge-plus-json"],
        )?;
        run("repo-badge-json", &["--format", "repo-badge-json"])?;
        run(
            "repo-badge-plus-json without a report",
            &["--format", "repo-badge-plus-json"],
        )?;
        run(
            "repo-badge-json --gap-ledger",
            &["--format", "repo-badge-json", "--gap-ledger", &ledger],
        )?;
        run(
            "repo-badge-plus-json --gap-ledger",
            &["--format", "repo-badge-plus-json", "--gap-ledger", &ledger],
        )?;
        run(
            "badge-json refusal",
            &["--base", "no-such-rev", "--format", "badge-json"],
        )?;
        run(
            "repo-badge-plus-json refusal",
            &["--base", "no-such-rev", "--format", "repo-badge-plus-json"],
        )?;
        write_test_efficiency_report(&root)?;
        run(
            "badge-plus-json with a report",
            &["--base", "HEAD", "--format", "badge-plus-json"],
        )?;
        run(
            "repo-badge-plus-json with a report",
            &["--format", "repo-badge-plus-json"],
        )?;
        Ok(documents)
    })();
    let _ = std::fs::remove_dir_all(&root);
    collected
}

#[test]
fn the_checker_covers_every_keyword_the_badge_schema_uses() -> Result<(), String> {
    let schema = published_schema::read(BADGE_SCHEMA)?;
    let ignored = published_schema::unsupported_keywords(&schema);
    if ignored.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the conformance checker ignores these keywords of {BADGE_SCHEMA}, so it would under-check the schema: {ignored:?}"
        ))
    }
}

/// The badge schema's copy of the analysis outcome definitions stays equal
/// to the check schema's, so the two documents cannot describe one typed
/// outcome two ways.
#[test]
fn the_badge_analysis_outcome_matches_the_check_schema() -> Result<(), String> {
    let badge_schema = published_schema::read(BADGE_SCHEMA)?;
    let check_schema = published_schema::read(CHECK_SCHEMA)?;
    let drifted: Vec<&str> = SHARED_OUTCOME_DEFS
        .iter()
        .copied()
        .filter(|name| {
            let pointer = format!("/$defs/{name}");
            badge_schema.pointer(&pointer).is_none()
                || badge_schema.pointer(&pointer) != check_schema.pointer(&pointer)
        })
        .collect();
    if drifted.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{BADGE_SCHEMA} $defs differ from {CHECK_SCHEMA}: {drifted:?}"
        ))
    }
}

/// Every rendered badge validates, and the runs cover the shapes the schema
/// distinguishes: both kinds, both scopes, all three CLI bases, a typed diff
/// outcome with and without an analysis subject, the actionable, limited
/// and zero public states, a refusal and a measured `ripr+`.
#[test]
fn badge_json_formats_conform_to_the_published_schema() -> Result<(), String> {
    let schema = published_schema::read(BADGE_SCHEMA)?;
    let documents = rendered_badges()?;
    for (label, document) in &documents {
        conforms(document, &schema).map_err(|error| format!("{label}: {error}\n{document}"))?;
    }
    let seen = |field: &str, value: &str| {
        documents
            .iter()
            .any(|(_, document)| document[field] == json!(value))
    };
    let coverage = json!({
        "ripr": seen("kind", "ripr"),
        "ripr_plus": seen("kind", "ripr_plus"),
        "diff": seen("scope", "diff"),
        "repo": seen("scope", "repo"),
        "finding_exposure": seen("basis", "finding_exposure"),
        "canonical_actionable_gap": seen("basis", "canonical_actionable_gap"),
        "gap_decision_ledger": seen("basis", "gap_decision_ledger"),
        "typed outcome": documents.iter().any(|(_, d)| d["analysis_outcome"].is_object()),
        "actionable state": documents.iter().any(|(_, d)| d["public_projection"]["state"] == json!("actionable")),
        "limited state": documents.iter().any(|(_, d)| d["public_projection"]["state"] == json!("limited") && d["public_projection"]["limited_reason"].is_string()),
        "zero state": documents.iter().any(|(_, d)| d["public_projection"]["state"] == json!("zero_actionable")),
        "no analysis subject": documents.iter().any(|(_, d)| d["message"].as_str().is_some_and(|m| m.starts_with("no analysis subject: "))),
        "refusal": documents.iter().any(|(_, d)| d["message"].as_str().is_some_and(|m| m.starts_with("refused: "))),
        "measured ripr+": documents.iter().any(|(_, d)| d["kind"] == json!("ripr_plus") && d["counts"]["analyzed_tests"].as_u64().unwrap_or(0) > 0),
    });
    let missing: Vec<&String> = coverage
        .as_object()
        .map(|map| {
            map.iter()
                .filter(|(_, hit)| **hit != json!(true))
                .map(|(name, _)| name)
                .collect()
        })
        .unwrap_or_default();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the badge runs did not reach {missing:?}; labels: {:?}",
            documents.iter().map(|(label, _)| label).collect::<Vec<_>>()
        ))
    }
}

/// The negative experiment: the schema rejects a real badge once one
/// contract term is broken.
#[test]
fn published_badge_schema_rejects_documents_it_forbids() -> Result<(), String> {
    type Case = (&'static str, &'static str, fn(&mut Value));
    let schema = published_schema::read(BADGE_SCHEMA)?;
    let root = fixture_repo("negative")?;
    let documents = (|| {
        change(&root)?;
        Ok::<_, String>((
            badge(&root, &["--base", "HEAD", "--format", "badge-json"])?,
            badge(&root, &["--format", "repo-badge-json"])?,
        ))
    })();
    let _ = std::fs::remove_dir_all(&root);
    let (diff_badge, repo_badge) = documents?;
    conforms(&diff_badge, &schema)?;
    conforms(&repo_badge, &schema)?;
    let diff_cases: [Case; 8] = [
        ("unknown field", "`verdict`", |doc| {
            doc["verdict"] = json!("ok")
        }),
        ("another version", "badge.schema_version", |doc| {
            doc["schema_version"] = json!("0.7")
        }),
        ("the test-only seam_native basis", "badge.basis", |doc| {
            doc["basis"] = json!("seam_native")
        }),
        ("a ripr+ label on a ripr badge", "badge.label", |doc| {
            doc["label"] = json!("ripr+")
        }),
        ("a pass badge that is not green", "badge.color", |doc| {
            doc["status"] = json!("pass")
        }),
        ("a negative count", "badge.counts.unknowns", |doc| {
            doc["counts"]["unknowns"] = json!(-1)
        }),
        ("an unknown reason key", "`made_up_reason`", |doc| {
            doc["reason_counts"]["made_up_reason"] = json!(0)
        }),
        ("a missing field", "`preview_skipped`", |doc| {
            if let Some(object) = doc.as_object_mut() {
                object.remove("preview_skipped");
            }
        }),
    ];
    let repo_cases: [Case; 3] = [
        (
            "a diff badge with a public projection",
            "\"public_projection\"",
            |doc| {
                doc["scope"] = json!("diff");
                doc["basis"] = json!("finding_exposure");
            },
        ),
        (
            "a count beside a degraded public state",
            "badge.public_projection.actionable_count",
            |doc| doc["public_projection"]["state"] = json!("limited"),
        ),
        (
            "a repo badge with a diff outcome flag",
            "badge.analysis_complete",
            |doc| doc["analysis_complete"] = json!(true),
        ),
    ];
    let cases = diff_cases
        .iter()
        .map(|case| (&diff_badge, case))
        .chain(repo_cases.iter().map(|case| (&repo_badge, case)));
    for (original, (label, location, mutate)) in cases {
        let mut document = original.clone();
        mutate(&mut document);
        if &document == original {
            return Err(format!("{label}: the mutation changed nothing"));
        }
        match conforms(&document, &schema) {
            Ok(()) => {
                return Err(format!(
                    "the published badge schema accepted a document the contract forbids: {label}"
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
