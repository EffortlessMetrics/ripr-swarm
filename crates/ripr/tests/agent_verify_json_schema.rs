//! The published agent verify schema, checked against bytes the real command
//! wrote.
//!
//! `schemas/ripr/agent-verify.schema.json` describes the stdout document of
//! `ripr agent verify --json` (#17458). The runs below build snapshots in
//! temporary repositories: a Rust package compared across one commit (every
//! bucket: improved, regressed, unchanged, new and resolved seams), the same
//! pair once the repository moves on, an after snapshot taken from uncommitted
//! edits before and after they are committed, an owner opt-out, and a
//! TypeScript gap compared through `check-findings-json`, unbound and bound
//! with `--gap-id`.

#![cfg(feature = "lang-typescript")]

use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;
#[path = "common/published_schema.rs"]
mod published_schema;

use common::fixture_git::{fixture_git_ok, fixture_git_output};

const VERIFY_SCHEMA: &str = "schemas/ripr/agent-verify.schema.json";
const EXPOSURE_SCHEMA: &str = "schemas/ripr/repo-exposure.schema.json";
/// Snapshots live under the ignored `target/` so writing them leaves the
/// worktree clean.
const BEFORE: &str = "target/ripr/workflow/before.json";
const AFTER: &str = "target/ripr/workflow/after.json";
const TS_FIXTURE: &str = "fixtures/blind_journey_installed_typescript/repository";

const BASE_LIB: &str = "pub fn discounted_total(amount: u64, threshold: u64) -> u64 {\n    if amount >= threshold {\n        amount - 10\n    } else {\n        amount\n    }\n}\n\npub fn small_order(amount: u64) -> bool {\n    amount < 20\n}\n\npub fn fee_applies(amount: u64) -> bool {\n    amount > 50\n}\n\npub fn legacy_cap(amount: u64) -> bool {\n    amount < 1000\n}\n";
const BASE_TESTS: &str = "use pricing::*;\n\n#[test]\nfn big_amount_gets_discount() {\n    assert!(discounted_total(500, 100) < 500);\n}\n\n#[test]\nfn fee() {\n    assert!(fee_applies(60));\n}\n\n#[test]\nfn cap() {\n    assert!(legacy_cap(5));\n}\n\n#[test]\nfn small() {\n    assert_eq!(small_order(5), true);\n    assert_eq!(small_order(19), true);\n    assert_eq!(small_order(20), false);\n}\n";
/// Pins the threshold and the fee (improved), drops the `small` assertions
/// (regressed), and swaps `legacy_cap` for `surcharge_applies` (resolved and
/// new seams).
const AFTER_LIB: &str = "pub fn discounted_total(amount: u64, threshold: u64) -> u64 {\n    if amount >= threshold {\n        amount - 10\n    } else {\n        amount\n    }\n}\n\npub fn small_order(amount: u64) -> bool {\n    amount < 20\n}\n\npub fn fee_applies(amount: u64) -> bool {\n    amount > 50\n}\n\npub fn surcharge_applies(amount: u64) -> bool {\n    amount > 9000\n}\n";
const AFTER_TESTS: &str = "use pricing::*;\n\n#[test]\nfn big_amount_gets_discount() {\n    assert!(discounted_total(500, 100) < 500);\n}\n\n#[test]\nfn at_threshold() {\n    assert_eq!(discounted_total(100, 100), 90);\n}\n\n#[test]\nfn fee() {\n    assert!(fee_applies(60));\n    assert!(fee_applies(70));\n    assert!(!fee_applies(10));\n}\n\n#[test]\nfn surcharge() {\n    assert!(surcharge_applies(9500));\n}\n\n#[test]\nfn small() {\n    let _ = small_order(19);\n}\n";

static FIXTURE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique(label: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "ripr-agent-verify-schema-{label}-{}-{stamp}-{}",
        std::process::id(),
        FIXTURE_COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

/// Removes a temp repository on drop once `rendered` finished; a failed
/// render keeps it and prints its path for debugging.
struct TempRoot {
    path: PathBuf,
    keep: bool,
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        if self.keep {
            eprintln!("kept agent verify schema temp repo {}", self.path.display());
        } else {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

fn write(root: &Path, path: &str, text: &str) -> Result<(), String> {
    let target = root.join(path);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("create {path}: {error}"))?;
    }
    std::fs::write(&target, text).map_err(|error| format!("write {path}: {error}"))
}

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

/// A repository under a fresh temp root that `roots` owns before anything is
/// written, so a failed setup step is covered by the same cleanup rule.
fn new_repo(label: &str, roots: &mut Vec<TempRoot>) -> Result<PathBuf, String> {
    let root = unique(label);
    roots.push(TempRoot {
        path: root.clone(),
        keep: true,
    });
    std::fs::create_dir_all(&root).map_err(|error| format!("create root: {error}"))?;
    fixture_git_ok(&root, &["init", "-q", "--initial-branch=main"])?;
    fixture_git_ok(&root, &["config", "user.email", "verify-schema@t.st"])?;
    fixture_git_ok(&root, &["config", "user.name", "verify-schema"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    fixture_git_ok(&root, &["config", "commit.gpgsign", "false"])?;
    Ok(root)
}

fn commit(root: &Path, message: &str) -> Result<(), String> {
    fixture_git_ok(root, &["add", "-A"])?;
    fixture_git_ok(root, &["commit", "-q", "-m", message])
}

/// A committed Rust package; `lib_edit` rewrites its source first, for
/// example to add an owner opt-out.
fn rust_repo(
    label: &str,
    lib_edit: fn(&str) -> String,
    roots: &mut Vec<TempRoot>,
) -> Result<PathBuf, String> {
    let root = new_repo(label, roots)?;
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"pricing\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(&root, ".gitignore", "/target/\n")?;
    write(&root, "src/lib.rs", &lib_edit(BASE_LIB))?;
    write(&root, "tests/pricing.rs", BASE_TESTS)?;
    commit(&root, "base")?;
    Ok(root)
}

/// Runs the built `ripr` in `root` and returns its stdout. The Git ceiling
/// keeps discovery from reaching this repository's checkout, where test temp
/// directories can sit.
fn ripr(root: &Path, args: &[&str]) -> Result<String, String> {
    let ceiling = root.parent().unwrap_or(root);
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .env("GIT_CEILING_DIRECTORIES", ceiling)
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr {args:?} exited {:?}: {}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    String::from_utf8(output.stdout).map_err(|error| format!("ripr {args:?} stdout: {error}"))
}

fn snapshot(root: &Path, path: &str, args: &[&str]) -> Result<(), String> {
    let stdout = ripr(root, &[&["check", "--root", "."], args].concat())?;
    write(root, path, &stdout)
}

fn rust_snapshot(root: &Path, path: &str) -> Result<(), String> {
    snapshot(
        root,
        path,
        &["--mode", "draft", "--format", "repo-exposure-json"],
    )
}

fn verify(root: &Path, extra: &[&str]) -> Result<Value, String> {
    let stdout = ripr(
        root,
        &[
            &[
                "agent", "verify", "--root", ".", "--before", BEFORE, "--after", AFTER,
            ],
            extra,
            &["--json"],
        ]
        .concat(),
    )?;
    serde_json::from_str(&stdout).map_err(|error| format!("parse agent verify stdout: {error}"))
}

fn opt_out_legacy_cap(lib: &str) -> String {
    lib.replace("pub fn legacy_cap", "#[mutants::skip]\npub fn legacy_cap")
}

fn unchanged_lib(lib: &str) -> String {
    lib.to_string()
}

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
        let moved = rust_repo("moved", unchanged_lib, &mut roots)?;
        rust_snapshot(&moved, BEFORE)?;
        write(&moved, "src/lib.rs", AFTER_LIB)?;
        write(&moved, "tests/pricing.rs", AFTER_TESTS)?;
        commit(&moved, "after")?;
        rust_snapshot(&moved, AFTER)?;
        forms.push(("across one commit", verify(&moved, &[])?));
        write(&moved, "README.md", "pricing\n")?;
        commit(&moved, "later")?;
        forms.push(("both snapshots historical", verify(&moved, &[])?));

        let dirty = rust_repo("dirty", unchanged_lib, &mut roots)?;
        rust_snapshot(&dirty, BEFORE)?;
        write(&dirty, "tests/pricing.rs", AFTER_TESTS)?;
        rust_snapshot(&dirty, AFTER)?;
        forms.push(("dirty after snapshot", verify(&dirty, &[])?));
        commit(&dirty, "commit the edit")?;
        forms.push(("dirty after, since committed", verify(&dirty, &[])?));

        let opted = rust_repo("opted", opt_out_legacy_cap, &mut roots)?;
        rust_snapshot(&opted, BEFORE)?;
        write(&opted, "tests/pricing.rs", AFTER_TESTS)?;
        commit(&opted, "after")?;
        rust_snapshot(&opted, AFTER)?;
        forms.push(("owner opt-out", verify(&opted, &[])?));

        let ts = new_repo("ts", &mut roots)?;
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(TS_FIXTURE);
        copy_tree(&fixture.join("base"), &ts)?;
        commit(&ts, "base")?;
        copy_tree(&fixture.join("head"), &ts)?;
        commit(&ts, "head")?;
        write(
            &ts,
            "ripr.toml",
            "[languages]\nenabled = [\"typescript\"]\n",
        )?;
        let base = fixture_git_output(&ts, &["rev-parse", "HEAD~1"])?
            .trim()
            .to_string();
        let findings = ["--base", base.as_str(), "--format", "check-findings-json"];
        snapshot(&ts, BEFORE, &findings)?;
        let before: Value = serde_json::from_str(
            &std::fs::read_to_string(ts.join(BEFORE)).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        let gap = before["findings"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(|finding| finding["canonical_gap_id"].as_str())
            .ok_or("the TypeScript before snapshot names no canonical gap")?
            .to_string();
        let test = ts.join("test/pricing.test.ts");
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
        commit(&ts, "pin the threshold")?;
        snapshot(&ts, AFTER, &findings)?;
        forms.push(("check findings", verify(&ts, &[])?));
        forms.push(("bound gap", verify(&ts, &["--gap-id", &gap])?));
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
    published_schema::check(document, schema, schema, "verify")
}

#[test]
fn the_checker_covers_every_keyword_the_agent_verify_schema_uses() -> Result<(), String> {
    let schema = published_schema::read(VERIFY_SCHEMA)?;
    let ignored = published_schema::unsupported_keywords(&schema);
    if ignored.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the conformance checker ignores these keywords of {VERIFY_SCHEMA}, so it would under-check the schema: {ignored:?}"
        ))
    }
}

/// Verify compares repo-exposure seams, so its grip vocabulary must be the
/// one the repo exposure schema publishes.
#[test]
fn grip_classes_match_the_repo_exposure_schema() -> Result<(), String> {
    let verify = published_schema::read(VERIFY_SCHEMA)?;
    let exposure = published_schema::read(EXPOSURE_SCHEMA)?;
    let theirs = exposure.pointer("/$defs/seam/properties/grip_class");
    let ours = [
        "/$defs/movement/properties/before",
        "/$defs/movement/properties/after",
        "/$defs/seam/properties/grip_class",
    ];
    for pointer in ours {
        if theirs.is_none() || verify.pointer(pointer) != theirs {
            return Err(format!(
                "{pointer} in {VERIFY_SCHEMA} differs from $defs/seam/properties/grip_class in {EXPOSURE_SCHEMA}"
            ));
        }
    }
    Ok(())
}

fn strings_at(document: &Value, buckets: &[&str], field: &str) -> BTreeSet<String> {
    buckets
        .iter()
        .flat_map(|bucket| document[*bucket].as_array().into_iter().flatten())
        .filter_map(|seam| seam[field].as_str().map(str::to_string))
        .collect()
}

/// Every form validates, and the runs reached the forms the schema
/// distinguishes.
#[test]
fn agent_verify_json_conforms_to_the_published_schema() -> Result<(), String> {
    let schema = published_schema::read(VERIFY_SCHEMA)?;
    let rendered = rendered()?;
    let mut failures = Vec::new();
    let mut currentness = BTreeSet::new();
    let mut changes = BTreeSet::new();
    let mut sources = BTreeSet::new();
    let mut optional = BTreeSet::new();
    let buckets = [
        "changed_seams",
        "unchanged_seams",
        "new_gaps",
        "resolved_gaps",
    ];
    for (form, document) in &rendered.forms {
        if let Err(error) = conforms(document, &schema) {
            failures.push(format!("{form}: {error}"));
        }
        if let Some(label) = document["artifact_currentness"].as_str() {
            currentness.insert(format!("{form}={label}"));
        }
        changes.extend(strings_at(document, &buckets, "change"));
        sources.extend(strings_at(document, &buckets, "evidence_source"));
        for member in [
            "owner_opt_outs",
            "bound_gap",
            "before_produced_from_dirty",
            "after_produced_from_dirty",
        ] {
            if document.get(member).is_some() {
                optional.insert(format!("{form}:{member}"));
            }
        }
    }
    if !failures.is_empty() {
        return Err(failures.join("\n"));
    }
    let reached = json!({
        "currentness": currentness,
        "changes": changes,
        "sources": sources,
        "optional": optional,
    });
    let expected = json!({
        "currentness": [
            "both snapshots historical=historical_noncurrent",
            "bound gap=historical_before_current_after",
            "check findings=historical_before_current_after",
            // Both snapshots sit at the current commit while the edit is
            // still uncommitted, so both sides read dirty.
            "dirty after snapshot=dirty_both",
            "dirty after, since committed=historical_noncurrent",
            "across one commit=historical_before_current_after",
            "owner opt-out=historical_before_current_after",
        ],
        "changes": ["improved", "new", "regressed", "resolved", "unchanged"],
        "sources": ["check_output_finding", "evidence_record"],
        "optional": [
            "bound gap:bound_gap",
            "dirty after, since committed:after_produced_from_dirty",
            "owner opt-out:owner_opt_outs",
        ],
    });
    let mut expected_sorted = expected.clone();
    for key in ["currentness", "changes", "sources", "optional"] {
        if let Some(values) = expected_sorted[key].as_array_mut() {
            values.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
        }
    }
    if reached == expected_sorted {
        Ok(())
    } else {
        Err(format!(
            "the runs reached other forms than expected:\nreached  {reached:#}\nexpected {expected_sorted:#}"
        ))
    }
}

type Mutation = (&'static str, String, Box<dyn Fn(&mut Value)>);

fn position(
    document: &Value,
    bucket: &str,
    test: impl Fn(&Value) -> bool,
) -> Result<usize, String> {
    document[bucket]
        .as_array()
        .and_then(|items| items.iter().position(test))
        .ok_or_else(|| format!("no matching entry in {bucket}"))
}

/// Each mutation breaks one rule of the schema on a real document, and the
/// checker has to refuse it at the term it breaks.
#[test]
fn published_agent_verify_schema_rejects_documents_it_forbids() -> Result<(), String> {
    let schema = published_schema::read(VERIFY_SCHEMA)?;
    let rendered = rendered()?;
    let across = rendered.get("across one commit")?.clone();
    let committed = rendered.get("dirty after, since committed")?.clone();
    let opted = rendered.get("owner opt-out")?.clone();
    let bound = rendered.get("bound gap")?.clone();
    let staged = position(&across, "changed_seams", |seam| {
        seam["reach_delta"].is_object()
    })?;
    let mutations: Vec<(&str, &Value, Mutation)> = vec![
        (
            "across one commit",
            &across,
            (
                "another schema version",
                "verify.schema_version:".into(),
                Box::new(|doc| doc["schema_version"] = json!("0.2")),
            ),
        ),
        (
            "across one commit",
            &across,
            (
                "another status",
                "verify.status:".into(),
                Box::new(|doc| doc["status"] = json!("ok")),
            ),
        ),
        (
            "across one commit",
            &across,
            (
                "an undeclared top-level member",
                "verify:".into(),
                Box::new(|doc| doc["passed"] = json!(true)),
            ),
        ),
        (
            "across one commit",
            &across,
            (
                "a short content digest",
                "verify.inputs.before_content_sha256:".into(),
                Box::new(|doc| doc["inputs"]["before_content_sha256"] = json!("sha256:abc")),
            ),
        ),
        (
            "across one commit",
            &across,
            (
                "an unknown currentness label",
                "verify.artifact_currentness:".into(),
                Box::new(|doc| doc["artifact_currentness"] = json!("fresh")),
            ),
        ),
        (
            "across one commit",
            &across,
            (
                "a negative count",
                "verify.summary.improved:".into(),
                Box::new(|doc| doc["summary"]["improved"] = json!(-1)),
            ),
        ),
        (
            "across one commit",
            &across,
            (
                "a gap summary without its closed count",
                "verify.summary.gap_movement:".into(),
                Box::new(|doc| {
                    if let Some(summary) = doc["summary"]["gap_movement"].as_object_mut() {
                        summary.remove("closed");
                    }
                }),
            ),
        ),
        (
            "across one commit",
            &across,
            (
                "an unchanged seam in the changed bucket",
                "verify.changed_seams[0].change:".into(),
                Box::new(|doc| doc["changed_seams"][0]["change"] = json!("unchanged")),
            ),
        ),
        (
            "across one commit",
            &across,
            (
                "an improved seam in the unchanged bucket",
                "verify.unchanged_seams[0].change:".into(),
                Box::new(|doc| doc["unchanged_seams"][0]["change"] = json!("improved")),
            ),
        ),
        (
            "across one commit",
            &across,
            (
                "an unknown grip class",
                "verify.changed_seams[0].after:".into(),
                Box::new(|doc| doc["changed_seams"][0]["after"] = json!("gripped")),
            ),
        ),
        (
            "across one commit",
            &across,
            (
                "an unknown gap movement",
                "verify.changed_seams[0].gap_movement:".into(),
                Box::new(|doc| doc["changed_seams"][0]["gap_movement"] = json!("persisted")),
            ),
        ),
        (
            "across one commit",
            &across,
            (
                "line zero",
                "verify.changed_seams[0].line:".into(),
                Box::new(|doc| doc["changed_seams"][0]["line"] = json!(0)),
            ),
        ),
        (
            "across one commit",
            &across,
            (
                "a stage delta as text",
                format!("verify.changed_seams[{staged}].reach_delta:"),
                Box::new(move |doc| {
                    doc["changed_seams"][staged]["reach_delta"] = json!("yes -> yes")
                }),
            ),
        ),
        (
            "across one commit",
            &across,
            (
                "an undeclared stage delta member",
                format!("verify.changed_seams[{staged}].reach_delta:"),
                Box::new(move |doc| {
                    doc["changed_seams"][staged]["reach_delta"]["delta"] = json!(1)
                }),
            ),
        ),
        (
            "across one commit",
            &across,
            (
                "a movement without its open legs",
                "verify.changed_seams[0]:".into(),
                Box::new(|doc| {
                    if let Some(seam) = doc["changed_seams"][0].as_object_mut() {
                        seam.remove("after_open_legs");
                    }
                }),
            ),
        ),
        (
            "across one commit",
            &across,
            (
                "missing discriminators as text",
                "verify.changed_seams[0].after_missing_discriminators:".into(),
                Box::new(|doc| {
                    doc["changed_seams"][0]["after_missing_discriminators"] = json!("none")
                }),
            ),
        ),
        (
            "across one commit",
            &across,
            (
                "a resolved seam in the new bucket",
                "verify.new_gaps[0].change:".into(),
                Box::new(|doc| doc["new_gaps"][0]["change"] = json!("resolved")),
            ),
        ),
        (
            "across one commit",
            &across,
            (
                "an undeclared resolved seam member",
                "verify.resolved_gaps[0]:".into(),
                Box::new(|doc| doc["resolved_gaps"][0]["gap_movement"] = json!("closed")),
            ),
        ),
        (
            "dirty after, since committed",
            &committed,
            (
                "a dirty flag set to false",
                "verify.after_produced_from_dirty:".into(),
                Box::new(|doc| doc["after_produced_from_dirty"] = json!(false)),
            ),
        ),
        (
            "owner opt-out",
            &opted,
            (
                "an opt-out withholding nothing",
                "verify.owner_opt_outs.withheld:".into(),
                Box::new(|doc| doc["owner_opt_outs"]["withheld"] = json!(0)),
            ),
        ),
        (
            "owner opt-out",
            &opted,
            (
                "another opt-out reason",
                "verify.owner_opt_outs.reason:".into(),
                Box::new(|doc| doc["owner_opt_outs"]["reason"] = json!("owner_cfg_test")),
            ),
        ),
        (
            "bound gap",
            &bound,
            (
                "a bound gap still weak after",
                "verify.bound_gap.after_classification:".into(),
                Box::new(|doc| doc["bound_gap"]["after_classification"] = json!("weakly_exposed")),
            ),
        ),
        (
            "bound gap",
            &bound,
            (
                "a bound gap left open",
                "verify.bound_gap.closed:".into(),
                Box::new(|doc| doc["bound_gap"]["closed"] = json!(false)),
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
