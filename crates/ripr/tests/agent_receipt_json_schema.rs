//! The published agent receipt schema, checked against receipts the real
//! commands wrote.
//!
//! `schemas/ripr/agent-receipt.schema.json` describes the document of
//! `ripr agent receipt --json` and the receipt the after phase of
//! `ripr agent repair` writes to `target/ripr/reports/agent-receipt.json`
//! (#17458). The receipts are issued over small fixtures: a seam receipt for
//! every seam the fixture's verify document lists (`improved`, `regressed`,
//! `unchanged` with and without a guidance note, `new`, `resolved`), one for
//! each producer outcome state (`complete`,
//! `incomplete`, `missing`, `invalid`), a seam repair attempt and, with the
//! TypeScript adapter, a gap-bound repair attempt.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::process::{Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;
#[path = "common/published_schema.rs"]
mod published_schema;

use common::fixture_git::fixture_git_ok;

const RECEIPT_SCHEMA: &str = "schemas/ripr/agent-receipt.schema.json";
const CHECK_SCHEMA: &str = "schemas/ripr/check.schema.json";
const WORKFLOW: &str = "target/ripr/workflow";
const VERIFY: &str = "target/ripr/workflow/agent-verify.json";
const OUTCOME: &str = "target/ripr/workflow/analysis-outcome.json";
const REPAIR_RECEIPT: &str = "target/ripr/reports/agent-receipt.json";
/// The `$defs` the receipt schema copies from the check schema for its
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
        "ripr-agent-receipt-schema-{label}-{}-{stamp}-{}",
        std::process::id(),
        FIXTURE_COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

fn write(root: &Path, path: &str, text: &str) -> Result<(), String> {
    std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))
}

fn ripr(root: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))
}

fn succeeded(output: &Output, label: &str) -> Result<(), String> {
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "{label} exited {:?}\nstdout:\n{}\nstderr:\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    ))
}

/// Run `ripr check` in `root` with stdout written to `relative`.
fn check_into(root: &Path, args: &[&str], relative: &str) -> Result<(), String> {
    let file = std::fs::File::create(root.join(relative))
        .map_err(|error| format!("create {relative}: {error}"))?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--root", "."])
        .args(args)
        .current_dir(root)
        .stdout(Stdio::from(file))
        .output()
        .map_err(|error| format!("spawn ripr check {args:?}: {error}"))?;
    succeeded(&output, &format!("ripr check {args:?} > {relative}"))
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("read {}: {error}", path.display()))?;
    serde_json::from_str(&text).map_err(|error| format!("parse {}: {error}", path.display()))
}

fn init_repo(root: &Path) -> Result<(), String> {
    std::fs::create_dir_all(root).map_err(|error| format!("create root: {error}"))?;
    fixture_git_ok(root, &["init", "-q", "--initial-branch=main"])?;
    fixture_git_ok(root, &["config", "user.email", "receipt-schema@t.st"])?;
    fixture_git_ok(root, &["config", "user.name", "receipt-schema"])?;
    fixture_git_ok(root, &["config", "core.autocrlf", "false"])?;
    fixture_git_ok(root, &["config", "commit.gpgsign", "false"])
}

fn commit(root: &Path, message: &str) -> Result<(), String> {
    fixture_git_ok(root, &["add", "-A"])?;
    fixture_git_ok(root, &["commit", "-q", "-m", message])
}

const BASE_LIB: &str = "pub fn discounted_total(amount: u64, threshold: u64) -> u64 {\n    if amount >= threshold {\n        amount - 10\n    } else {\n        amount\n    }\n}\n\npub fn small_order(amount: u64) -> bool {\n    amount < 20\n}\n\npub fn fee_applies(amount: u64) -> bool {\n    amount > 50\n}\n\npub fn legacy_cap(amount: u64) -> bool {\n    amount < 1000\n}\n";
const BASE_TESTS: &str = "use pricing::*;\n\n#[test]\nfn big_amount_gets_discount() {\n    assert!(discounted_total(500, 100) < 500);\n}\n\n#[test]\nfn fee() {\n    assert!(fee_applies(60));\n}\n\n#[test]\nfn cap() {\n    assert!(legacy_cap(5));\n}\n\n#[test]\nfn small() {\n    assert_eq!(small_order(5), true);\n    assert_eq!(small_order(19), true);\n    assert_eq!(small_order(20), false);\n}\n";
/// The after side: the threshold gains its equality-boundary test
/// (`improved`), `fee_applies` gains assertions that leave its class where it
/// was (`unchanged` with a guidance note), `small_order` loses its
/// assertions (`regressed`), `legacy_cap` is gone (`resolved`) and
/// `surcharge_applies` is new (`new`).
const AFTER_LIB: &str = "pub fn discounted_total(amount: u64, threshold: u64) -> u64 {\n    if amount >= threshold {\n        amount - 10\n    } else {\n        amount\n    }\n}\n\npub fn small_order(amount: u64) -> bool {\n    amount < 20\n}\n\npub fn fee_applies(amount: u64) -> bool {\n    amount > 50\n}\n\npub fn surcharge_applies(amount: u64) -> bool {\n    amount > 9000\n}\n";
const AFTER_TESTS: &str = "use pricing::*;\n\n#[test]\nfn big_amount_gets_discount() {\n    assert!(discounted_total(500, 100) < 500);\n}\n\n#[test]\nfn at_threshold() {\n    assert_eq!(discounted_total(100, 100), 90);\n}\n\n#[test]\nfn fee() {\n    assert!(fee_applies(60));\n    assert!(fee_applies(70));\n    assert!(!fee_applies(10));\n}\n\n#[test]\nfn surcharge() {\n    assert!(surcharge_applies(9500));\n}\n\n#[test]\nfn small() {\n    let _ = small_order(19);\n}\n";

/// A committed Rust package with the base functions and tests.
fn rust_fixture(label: &str) -> Result<PathBuf, String> {
    let root = unique(label);
    init_repo(&root)?;
    for dir in ["src", "tests"] {
        std::fs::create_dir_all(root.join(dir))
            .map_err(|error| format!("create {dir}: {error}"))?;
    }
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"pricing\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(&root, ".gitignore", "/target/\n")?;
    write(&root, "src/lib.rs", BASE_LIB)?;
    write(&root, "tests/pricing.rs", BASE_TESTS)?;
    commit(&root, "base")?;
    Ok(root)
}

/// Before and after repo-exposure snapshots across one commit, and the
/// canonical verify document over them.
fn verify_across_commit(root: &Path) -> Result<Value, String> {
    std::fs::create_dir_all(root.join(WORKFLOW))
        .map_err(|error| format!("create workflow dir: {error}"))?;
    let before = format!("{WORKFLOW}/before.repo-exposure.json");
    let after = format!("{WORKFLOW}/after.repo-exposure.json");
    check_into(
        root,
        &["--mode", "draft", "--format", "repo-exposure-json"],
        &before,
    )?;
    write(root, "src/lib.rs", AFTER_LIB)?;
    write(root, "tests/pricing.rs", AFTER_TESTS)?;
    commit(root, "after")?;
    check_into(
        root,
        &["--mode", "draft", "--format", "repo-exposure-json"],
        &after,
    )?;
    let file = std::fs::File::create(root.join(VERIFY))
        .map_err(|error| format!("create {VERIFY}: {error}"))?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args([
            "agent", "verify", "--root", ".", "--before", &before, "--after", &after, "--json",
        ])
        .current_dir(root)
        .stdout(Stdio::from(file))
        .output()
        .map_err(|error| format!("spawn agent verify: {error}"))?;
    succeeded(&output, "ripr agent verify")?;
    read_json(&root.join(VERIFY))
}

/// Every seam id the verify document lists, with its bucket.
fn verify_seams(verify: &Value) -> Vec<(String, String)> {
    let mut seams = Vec::new();
    for bucket in [
        "changed_seams",
        "unchanged_seams",
        "new_gaps",
        "resolved_gaps",
    ] {
        for seam in verify
            .get(bucket)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(id) = seam.get("seam_id").and_then(Value::as_str) {
                seams.push((bucket.to_string(), id.to_string()));
            }
        }
    }
    seams
}

/// The seam on the threshold line, which the fixture's new test improves.
fn threshold_seam(verify: &Value) -> Result<String, String> {
    verify["changed_seams"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|seam| {
            seam["file"] == "src/lib.rs" && seam["line"] == 2 && seam["change"] == "improved"
        })
        .and_then(|seam| seam["seam_id"].as_str())
        .map(str::to_string)
        .ok_or_else(|| {
            "the fixture verify document has no improved threshold seam at src/lib.rs:2".to_string()
        })
}

fn receipt(root: &Path, seam_id: &str, extra: &[&str]) -> Result<Value, String> {
    let mut args = vec![
        "agent",
        "receipt",
        "--root",
        ".",
        "--verify-json",
        VERIFY,
        "--seam-id",
        seam_id,
        "--json",
    ];
    args.extend_from_slice(extra);
    let output = ripr(root, &args)?;
    succeeded(&output, &format!("ripr {args:?}"))?;
    serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("agent receipt stdout is not JSON: {error}"))
}

/// An incomplete producer outcome: `ripr check --format json` over a staged
/// diff of files no adapter supports, saved before the diff is dropped so
/// the verify document stays canonical.
fn write_incomplete_outcome(root: &Path) -> Result<(), String> {
    for name in ["main.go", "app.rb"] {
        write(root, name, "x\n")?;
    }
    fixture_git_ok(root, &["add", "main.go", "app.rb"])?;
    check_into(root, &["--base", "HEAD", "--format", "json"], OUTCOME)?;
    fixture_git_ok(root, &["rm", "-q", "--cached", "main.go", "app.rb"])?;
    for name in ["main.go", "app.rb"] {
        std::fs::remove_file(root.join(name)).map_err(|error| format!("remove {name}: {error}"))?;
    }
    Ok(())
}

/// Seam receipts for each verify bucket and each producer outcome state.
fn seam_receipts() -> Result<Vec<(String, Value)>, String> {
    let root = rust_fixture("seam")?;
    let collected = (|| {
        let verify = verify_across_commit(&root)?;
        let improved = threshold_seam(&verify)?;
        let mut documents = Vec::new();
        for (bucket, seam) in verify_seams(&verify) {
            documents.push((
                format!("{bucket} seam {seam}, no producer outcome"),
                receipt(&root, &seam, &[])?,
            ));
        }
        check_into(&root, &["--format", "json"], OUTCOME)?;
        documents.push((
            "improved seam, complete outcome, --test and --command".to_string(),
            receipt(
                &root,
                &improved,
                &[
                    "--test",
                    "at_threshold",
                    "--command",
                    "cargo test at_threshold",
                ],
            )?,
        ));
        write_incomplete_outcome(&root)?;
        documents.push((
            "improved seam, incomplete outcome".to_string(),
            receipt(&root, &improved, &[])?,
        ));
        write(&root, OUTCOME, "{\"schema_version\":\"0.2\"}\n")?;
        documents.push((
            "improved seam, invalid outcome".to_string(),
            receipt(&root, &improved, &[])?,
        ));
        Ok(documents)
    })();
    let _ = std::fs::remove_dir_all(&root);
    collected
}

/// The only attempt id under the default repair-attempt store.
fn only_attempt(root: &Path) -> Result<String, String> {
    let store = root.join("target/ripr/repair-attempts");
    let mut ids = Vec::new();
    for entry in std::fs::read_dir(&store).map_err(|error| format!("read store: {error}"))? {
        let path = entry
            .map_err(|error| format!("store entry: {error}"))?
            .path();
        if path.join("attempt.json").is_file()
            && let Some(name) = path.file_name().and_then(|name| name.to_str())
        {
            ids.push(name.to_string());
        }
    }
    match ids.as_slice() {
        [id] => Ok(id.clone()),
        other => Err(format!("expected one repair attempt, found {other:?}")),
    }
}

/// The receipt a compliant seam repair attempt writes.
fn seam_repair_receipt() -> Result<Value, String> {
    let root = rust_fixture("repair")?;
    let collected = (|| {
        let snapshot = format!("{WORKFLOW}/seams.repo-exposure.json");
        std::fs::create_dir_all(root.join(WORKFLOW))
            .map_err(|error| format!("create workflow dir: {error}"))?;
        check_into(
            &root,
            &["--mode", "draft", "--format", "repo-exposure-json"],
            &snapshot,
        )?;
        let seams = read_json(&root.join(&snapshot))?;
        std::fs::remove_file(root.join(&snapshot))
            .map_err(|error| format!("remove snapshot: {error}"))?;
        let seam = seams["seams"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|seam| seam["file"] == "src/lib.rs" && seam["line"] == 2)
            .and_then(|seam| seam["seam_id"].as_str())
            .ok_or("the fixture snapshot has no threshold seam at src/lib.rs:2")?
            .to_string();
        let before = ripr(
            &root,
            &[
                "agent",
                "repair",
                "--root",
                ".",
                "--seam-id",
                &seam,
                "--phase",
                "before",
            ],
        )?;
        succeeded(&before, "agent repair --phase before")?;
        let attempt = only_attempt(&root)?;
        let mut tests = BASE_TESTS.to_string();
        tests.push_str(
            "\n#[test]\nfn at_threshold() {\n    assert_eq!(discounted_total(100, 100), 90);\n}\n",
        );
        write(&root, "tests/pricing.rs", &tests)?;
        let after = ripr(&root, &["continue", "--root", ".", "--attempt", &attempt])?;
        succeeded(&after, "ripr continue")?;
        read_json(&root.join(REPAIR_RECEIPT))
    })();
    let _ = std::fs::remove_dir_all(&root);
    collected
}

/// The receipt a compliant gap-bound TypeScript repair attempt writes
/// (RIPR-SPEC-0311): it carries `bound_gap` and `repair_attempt.gap_binding`.
#[cfg(feature = "lang-typescript")]
fn gap_repair_receipt() -> Result<Value, String> {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/blind_journey_installed_typescript/repository");
    let root = unique("gap");
    let collected = (|| {
        init_repo(&root)?;
        copy_tree(&fixture.join("base"), &root)?;
        commit(&root, "base")?;
        copy_tree(&fixture.join("head"), &root)?;
        commit(&root, "head")?;
        write(
            &root,
            "ripr.toml",
            "[languages]\nenabled = [\"typescript\"]\n",
        )?;
        let check = ripr(&root, &["check", "--root", ".", "--base", "HEAD~1"])?;
        succeeded(&check, "ripr check over the TypeScript fixture")?;
        let stdout = String::from_utf8_lossy(&check.stdout);
        let gap = stdout
            .lines()
            .map(str::trim)
            .find(|line| line.starts_with("ripr agent repair --gap-id "))
            .and_then(|line| line.split_whitespace().nth(4))
            .ok_or_else(|| format!("check printed no gap-bound start:\n{stdout}"))?
            .to_string();
        let before = ripr(
            &root,
            &[
                "agent", "repair", "--gap-id", &gap, "--base", "HEAD~1", "--root", ".", "--phase",
                "before",
            ],
        )?;
        succeeded(&before, "gap-bound before phase")?;
        let attempt = only_attempt(&root)?;
        let test = root.join("test/pricing.test.ts");
        let source = std::fs::read_to_string(&test).map_err(|error| error.to_string())?;
        let anchor = "  it(\"discounts an above-threshold subtotal\"";
        if !source.contains(anchor) {
            return Err("the TypeScript fixture test has no anchor for the edit".to_string());
        }
        let pinned = source.replacen(
            anchor,
            &format!("  it(\"discounts exactly at the threshold\", () => {{\n    expect(discountedTotal(10000)).toBe(9500);\n  }});\n\n{anchor}"),
            1,
        );
        std::fs::write(&test, pinned).map_err(|error| error.to_string())?;
        fixture_git_ok(&root, &["add", "test/pricing.test.ts"])?;
        fixture_git_ok(&root, &["commit", "-q", "-m", "pin the threshold"])?;
        let after = ripr(
            &root,
            &[
                "agent",
                "repair",
                "--root",
                ".",
                "--phase",
                "after",
                "--attempt",
                &attempt,
            ],
        )?;
        succeeded(&after, "gap-bound after phase")?;
        read_json(&root.join(REPAIR_RECEIPT))
    })();
    let _ = std::fs::remove_dir_all(&root);
    collected
}

#[cfg(feature = "lang-typescript")]
fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    for entry in
        std::fs::read_dir(from).map_err(|error| format!("read {}: {error}", from.display()))?
    {
        let entry = entry.map_err(|error| error.to_string())?;
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            std::fs::create_dir_all(&target).map_err(|error| error.to_string())?;
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

fn conforms(document: &Value, schema: &Value) -> Result<(), String> {
    published_schema::check(document, schema, schema, "receipt")
}

/// Mutate a copy of `original` and require the schema to refuse it at
/// `location`: the error must name the term the mutation broke, so a later
/// schema edit cannot keep this passing for an unrelated reason.
fn rejects(
    original: &Value,
    schema: &Value,
    label: &str,
    location: &str,
    mutate: fn(&mut Value),
) -> Result<(), String> {
    let mut document = original.clone();
    mutate(&mut document);
    if &document == original {
        return Err(format!("{label}: the mutation changed nothing"));
    }
    match conforms(&document, schema) {
        Ok(()) => Err(format!(
            "the published receipt schema accepted a document the contract forbids: {label}"
        )),
        // A dotted location must be followed by `:` so that, say,
        // `receipt.analysis_outcome` does not also match
        // `receipt.analysis_outcome_error`.
        Err(error)
            if error.contains(&format!("{location}:"))
                || (location.starts_with('`') && error.contains(location)) =>
        {
            println!("rejected as expected ({label}): {error}");
            Ok(())
        }
        Err(error) => Err(format!(
            "{label}: rejected, but not at `{location}`: {error}"
        )),
    }
}

#[test]
fn the_checker_covers_every_keyword_the_receipt_schema_uses() -> Result<(), String> {
    let schema = published_schema::read(RECEIPT_SCHEMA)?;
    let ignored = published_schema::unsupported_keywords(&schema);
    if ignored.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the conformance checker ignores these keywords of {RECEIPT_SCHEMA}, so it would under-check the schema: {ignored:?}"
        ))
    }
}

/// The receipt schema's copy of the analysis outcome definitions stays equal
/// to the check schema's, so the two documents cannot describe one typed
/// outcome two ways.
#[test]
fn the_receipt_analysis_outcome_matches_the_check_schema() -> Result<(), String> {
    let receipt_schema = published_schema::read(RECEIPT_SCHEMA)?;
    let check_schema = published_schema::read(CHECK_SCHEMA)?;
    let drifted: Vec<&str> = SHARED_OUTCOME_DEFS
        .iter()
        .copied()
        .filter(|name| {
            let pointer = format!("/$defs/{name}");
            receipt_schema.pointer(&pointer).is_none()
                || receipt_schema.pointer(&pointer) != check_schema.pointer(&pointer)
        })
        .collect();
    if drifted.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{RECEIPT_SCHEMA} $defs differ from {CHECK_SCHEMA}: {drifted:?}"
        ))
    }
}

/// Every issued receipt validates, and the runs cover each producer outcome
/// state, the matched and one-sided seam shapes, caller-supplied test and
/// commands, and a repair-attempt binding.
#[test]
fn issued_agent_receipts_conform_to_the_published_schema() -> Result<(), String> {
    let schema = published_schema::read(RECEIPT_SCHEMA)?;
    let mut documents = seam_receipts()?;
    documents.push(("seam repair attempt".to_string(), seam_repair_receipt()?));
    #[cfg(feature = "lang-typescript")]
    documents.push((
        "gap-bound repair attempt".to_string(),
        gap_repair_receipt()?,
    ));
    for (label, document) in &documents {
        conforms(document, &schema).map_err(|error| format!("{label}: {error}"))?;
    }
    let seen = |pointer: &str| -> Vec<String> {
        let mut values: Vec<String> = documents
            .iter()
            .filter_map(|(_, document)| document.pointer(pointer))
            .map(|value| {
                value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_string)
            })
            .collect();
        values.sort();
        values.dedup();
        values
    };
    let expectations: [(&str, &[&str]); 3] = [
        (
            "/analysis_outcome_status",
            &["complete", "incomplete", "invalid", "missing"],
        ),
        ("/status", &["advisory", "incomplete", "invalid"]),
        (
            "/seam/change",
            &["improved", "new", "regressed", "resolved", "unchanged"],
        ),
    ];
    for (pointer, expected) in expectations {
        let values = seen(pointer);
        if values != expected {
            return Err(format!(
                "the issued receipts cover {pointer} = {values:?}, expected {expected:?}"
            ));
        }
    }
    let with = |member: &str| {
        documents
            .iter()
            .any(|(_, document)| document.get(member).is_some())
    };
    if !documents
        .iter()
        .any(|(_, document)| document["seam"]["guidance_note"].is_string())
    {
        return Err("no issued receipt carried a `guidance_note`".to_string());
    }
    if !with("repair_attempt") {
        return Err("no issued receipt carried `repair_attempt`".to_string());
    }
    if !documents.iter().any(|(_, document)| {
        document["verification"]["commands_run"]
            .as_array()
            .is_some_and(|commands| !commands.is_empty())
    }) {
        return Err("no issued receipt recorded a caller command".to_string());
    }
    let find = |pointer: &str, value: &str| {
        documents
            .iter()
            .find(|(_, document)| document.pointer(pointer).and_then(Value::as_str) == Some(value))
            .map(|(_, document)| document)
            .ok_or_else(|| format!("no issued receipt has {pointer} = {value}"))
    };
    let new_gap = find("/seam/change", "new")?;
    rejects(
        new_gap,
        &schema,
        "a before class on a new gap",
        "receipt.seam.before",
        |doc| doc["seam"]["before"] = json!("weakly_gripped"),
    )?;
    rejects(
        new_gap,
        &schema,
        "a movement kind that is not the new-gap kind",
        "receipt.summary.next_action.kind",
        |doc| doc["summary"]["next_action"]["kind"] = json!("unchanged"),
    )?;
    rejects(
        new_gap,
        &schema,
        "an after class missing on a new gap",
        "receipt.provenance.after_class",
        |doc| doc["provenance"]["after_class"] = Value::Null,
    )?;
    let missing = find("/analysis_outcome_status", "missing")?;
    rejects(
        missing,
        &schema,
        "an advisory status with no producer outcome",
        "receipt.status",
        |doc| doc["status"] = json!("advisory"),
    )?;
    rejects(
        missing,
        &schema,
        "a missing outcome with no reason",
        "receipt.analysis_outcome_error",
        |doc| doc["analysis_outcome_error"] = Value::Null,
    )?;
    #[cfg(feature = "lang-typescript")]
    {
        let gap = documents
            .iter()
            .map(|(_, document)| document)
            .find(|document| document.get("bound_gap").is_some())
            .ok_or("the gap-bound attempt receipt carried no `bound_gap`")?;
        rejects(
            gap,
            &schema,
            "an open bound gap",
            "receipt.bound_gap.closed",
            |doc| doc["bound_gap"]["closed"] = json!(false),
        )?;
        rejects(
            gap,
            &schema,
            "a bound gap that did not reach exposed",
            "receipt.bound_gap.after_classification",
            |doc| doc["bound_gap"]["after_classification"] = json!("weakly_exposed"),
        )?;
        rejects(
            gap,
            &schema,
            "a bound gap on a seam that did not improve",
            "receipt.seam.change",
            |doc| {
                doc["seam"]["change"] = json!("unchanged");
                doc["provenance"]["movement"] = json!("unchanged");
                doc["summary"]["receipt_state"] = json!("receipt_movement_unchanged");
                doc["summary"]["next_action"]["kind"] = json!("unchanged");
            },
        )?;
        rejects(
            gap,
            &schema,
            "a gap binding without its commit",
            "`base_commit`",
            |doc| {
                if let Some(binding) = doc["repair_attempt"]["gap_binding"].as_object_mut() {
                    binding.remove("base_commit");
                }
            },
        )?;
    }
    Ok(())
}

/// The negative experiment: the schema rejects a real receipt once one
/// contract term is broken.
#[test]
fn published_receipt_schema_rejects_documents_it_forbids() -> Result<(), String> {
    type Case = (&'static str, &'static str, fn(&mut Value));
    let schema = published_schema::read(RECEIPT_SCHEMA)?;
    let repaired = seam_repair_receipt()?;
    conforms(&repaired, &schema)?;
    let cases: [Case; 16] = [
        ("unknown field", "`verdict`", |doc| {
            doc["verdict"] = json!("ok")
        }),
        ("another version", "receipt.schema_version", |doc| {
            doc["schema_version"] = json!("0.4")
        }),
        (
            "an incomplete status over a complete outcome",
            "receipt.status",
            |doc| doc["status"] = json!("incomplete"),
        ),
        (
            "a complete status with no outcome",
            "receipt.analysis_outcome",
            |doc| doc["analysis_outcome"] = Value::Null,
        ),
        (
            "an outcome error beside a present outcome",
            "receipt.analysis_outcome_error",
            |doc| doc["analysis_outcome_error"] = json!("stale"),
        ),
        ("a missing field", "`analysis_outcome_error`", |doc| {
            if let Some(object) = doc.as_object_mut() {
                object.remove("analysis_outcome_error");
            }
        }),
        ("a claimed test run", "receipt.verification.status", |doc| {
            doc["verification"]["status"] = json!("verification_executed_pass")
        }),
        (
            "a runtime adequacy claim",
            "receipt.provenance.limits.runtime_adequacy_claim",
            |doc| doc["provenance"]["limits"]["runtime_adequacy_claim"] = json!(true),
        ),
        (
            "a provenance movement that disagrees with the seam",
            "receipt.provenance.movement",
            |doc| doc["provenance"]["movement"] = json!("regressed"),
        ),
        (
            "a lifecycle state that disagrees with the movement",
            "receipt.summary.receipt_state",
            |doc| doc["summary"]["receipt_state"] = json!("receipt_found"),
        ),
        (
            "a one-sided grip class on a matched seam",
            "receipt.seam.grip_class",
            |doc| doc["seam"]["grip_class"] = json!("weakly_gripped"),
        ),
        (
            "an unavailable render time",
            "receipt.provenance.generated_at",
            |doc| doc["provenance"]["generated_at"] = json!("unavailable"),
        ),
        (
            "a packet digest without its algorithm",
            "receipt.repair_attempt.packet_sha256",
            |doc| {
                let digest = doc["repair_attempt"]["packet_sha256"]
                    .as_str()
                    .unwrap_or_default()
                    .trim_start_matches("sha256:")
                    .to_string();
                doc["repair_attempt"]["packet_sha256"] = json!(digest);
            },
        ),
        (
            "a repair binding that no longer matches the worktree",
            "receipt.repair_attempt.current",
            |doc| doc["repair_attempt"]["current"] = json!(false),
        ),
        (
            "an edit-cage violation on an issued receipt",
            "receipt.repair_attempt.edit_cage_verdict.violations",
            |doc| {
                doc["repair_attempt"]["edit_cage_verdict"]["violations"] =
                    json!([{"kind": "outside_cage", "path": "src/lib.rs", "reason": "edited"}])
            },
        ),
        (
            "a violated edit cage",
            "receipt.repair_attempt.edit_cage_verdict.status",
            |doc| doc["repair_attempt"]["edit_cage_verdict"]["status"] = json!("violated"),
        ),
    ];
    for (label, location, mutate) in cases {
        rejects(&repaired, &schema, label, location, mutate)?;
    }
    Ok(())
}
