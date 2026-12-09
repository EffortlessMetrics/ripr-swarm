//! A change only to test, bench or example Rust code says why nothing was
//! checked (#18038).
//!
//! ripr reads `tests/`, `benches/`, `examples/` and loose files outside a
//! `src` layout as test evidence, so they seed no probe. A diff that changes
//! only such files used to report `no_behavioral_candidates` with no reason,
//! which every format rendered like an all-clear. The producer now attaches an
//! advisory `evidence_only_change` disclosure, and each format shows it. A
//! diff that also changes a production file is left alone.

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

const MANIFEST: &str =
    "[package]\nname = \"fx\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n";

const LIB: &str = "pub fn f(x: i32) -> bool {\n    x > 1\n}\n";

/// One file's change: path, old text, new text (equal line counts).
struct Edit<'a> {
    path: &'a str,
    old: &'a str,
    new: &'a str,
}

/// Positional whole-file unified diff section for one edit.
fn section(edit: &Edit<'_>) -> String {
    let old: Vec<&str> = edit.old.lines().collect();
    let new: Vec<&str> = edit.new.lines().collect();
    assert_eq!(old.len(), new.len(), "positional edit only");
    let mut body = String::new();
    for (before, after) in old.iter().zip(&new) {
        if before == after {
            body.push_str(&format!(" {before}\n"));
        } else {
            body.push_str(&format!("-{before}\n+{after}\n"));
        }
    }
    format!(
        "diff --git a/{p} b/{p}\n--- a/{p}\n+++ b/{p}\n@@ -1,{n} +1,{n} @@\n{body}",
        p = edit.path,
        n = old.len()
    )
}

struct Fixture {
    base: PathBuf,
}

impl Fixture {
    /// A one-crate workspace holding `src/lib.rs` plus each edit's new text.
    fn new(edits: &[Edit<'_>]) -> Result<Self, String> {
        let base = std::env::temp_dir().join(format!(
            "ripr-evidence-only-{}-{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("fx");
        let write = |path: &Path, text: &str| -> Result<(), String> {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
            }
            fs::write(path, text).map_err(|error| format!("write {}: {error}", path.display()))
        };
        write(&root.join("Cargo.toml"), MANIFEST)?;
        write(&root.join("src/lib.rs"), LIB)?;
        let mut diff = String::new();
        for edit in edits {
            write(&root.join(edit.path), edit.new)?;
            diff.push_str(&section(edit));
        }
        write(&base.join("change.diff"), &diff)?;
        Ok(Self { base })
    }

    fn run(&self, format: &str) -> Result<String, String> {
        self.run_with(format, &[])
    }

    fn run_with(&self, format: &str, extra: &[&str]) -> Result<String, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(["check", "--mode", "draft"])
            .args(extra)
            .arg("--root")
            .arg(self.base.join("fx"))
            .arg("--diff")
            .arg(self.base.join("change.diff"))
            .args(["--format", format])
            .env("RIPR_CACHE_DIR", self.base.join("cache"))
            .output()
            .map_err(|e| format!("run ripr check: {e}"))?;
        if !output.status.success() {
            return Err(format!(
                "ripr check --format {format} failed: {}\n{}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        String::from_utf8(output.stdout).map_err(|e| format!("stdout utf-8: {e}"))
    }

    fn json(&self) -> Result<Value, String> {
        serde_json::from_str(&self.run("json")?).map_err(|e| format!("parse json: {e}"))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn outcome_kind(json: &Value) -> &str {
    json["analysis_outcome"]["outcome"]["kind"]
        .as_str()
        .unwrap_or_default()
}

fn evidence_only(json: &Value) -> Vec<&Value> {
    json["analysis_outcome"]["outcome"]["limitations"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter(|item| item["kind"] == "evidence_only_change")
                .collect()
        })
        .unwrap_or_default()
}

const TEST_OLD: &str = "#[test]\nfn pins() {\n    assert!(fx::f(2));\n}\n";
const TEST_NEW: &str = "#[test]\nfn pins() {\n    assert!(fx::f(3));\n}\n";
const LOOSE_OLD: &str = "pub fn g(x: i32) -> bool {\n    x > 1\n}\n";
const LOOSE_NEW: &str = "pub fn g(x: i32) -> bool {\n    x >= 1\n}\n";

#[test]
fn a_test_only_change_names_why_nothing_was_checked_in_every_format() -> Result<(), String> {
    let fixture = Fixture::new(&[Edit {
        path: "tests/it.rs",
        old: TEST_OLD,
        new: TEST_NEW,
    }])?;
    let json = fixture.json()?;
    assert_eq!(outcome_kind(&json), "no_behavioral_candidates", "{json}");
    assert_eq!(json["analysis_outcome"]["analysis_complete"], true);
    let disclosed = evidence_only(&json);
    assert_eq!(disclosed.len(), 1, "{json}");
    assert_eq!(disclosed[0]["affected_items"], 1);
    let detail = disclosed[0]["bounded_detail"].as_str().unwrap_or_default();
    assert!(detail.contains("(test: 1)"), "{detail}");
    assert!(detail.ends_with(": tests/it.rs"), "{detail}");

    let human = fixture.run("human")?;
    assert!(
        human.contains(
            "Nothing to check: every changed Rust file in scope is test, bench or example code (or outside a Cargo source layout), so ripr examined no production behavior."
        ),
        "{human}"
    );
    assert!(
        !human.contains("No findings: ripr checked no changed behavior."),
        "{human}"
    );

    let agent = fixture.run("agent")?;
    assert!(agent.contains("\nnote=evidence_only_change|"), "{agent}");
    assert!(
        agent.contains("\ndone=no changed production behavior was checked; see `note=` for why"),
        "{agent}"
    );
    assert!(
        !agent.contains("done=no changed behavior found in scope"),
        "{agent}"
    );

    let missed = fixture.run("missed-txt")?;
    assert!(
        missed.starts_with("# ripr: ") && missed.contains("evidence_only_change"),
        "missed-txt must not be zero bytes: {missed:?}"
    );

    let github = fixture.run("github")?;
    assert!(
        github
            .contains("Limitation: evidence_only_change: Every changed Rust file in scope is test"),
        "{github}"
    );
    Ok(())
}

#[test]
fn example_bench_and_loose_files_are_named_by_role() -> Result<(), String> {
    let fixture = Fixture::new(&[
        Edit {
            path: "benches/b.rs",
            old: LOOSE_OLD,
            new: LOOSE_NEW,
        },
        Edit {
            path: "examples/e.rs",
            old: LOOSE_OLD,
            new: LOOSE_NEW,
        },
        Edit {
            path: "scripts.rs",
            old: LOOSE_OLD,
            new: LOOSE_NEW,
        },
    ])?;
    let json = fixture.json()?;
    assert_eq!(outcome_kind(&json), "no_behavioral_candidates", "{json}");
    let disclosed = evidence_only(&json);
    assert_eq!(disclosed.len(), 1, "{json}");
    assert_eq!(disclosed[0]["affected_items"], 3);
    let detail = disclosed[0]["bounded_detail"].as_str().unwrap_or_default();
    assert!(
        detail.contains("(bench: 1, example: 1, outside a Cargo source layout: 1)"),
        "{detail}"
    );
    assert!(
        detail.ends_with(": benches/b.rs, examples/e.rs, scripts.rs"),
        "{detail}"
    );
    Ok(())
}

#[test]
fn a_change_that_also_touches_production_code_adds_no_disclosure() -> Result<(), String> {
    // Behavior change in src plus a test edit: the ordinary PR shape.
    let fixture = Fixture::new(&[
        Edit {
            path: "src/lib.rs",
            old: LIB,
            new: "pub fn f(x: i32) -> bool {\n    x >= 1\n}\n",
        },
        Edit {
            path: "tests/it.rs",
            old: TEST_OLD,
            new: TEST_NEW,
        },
    ])?;
    let json = fixture.json()?;
    assert!(evidence_only(&json).is_empty(), "{json}");
    assert_ne!(json["findings"].as_array().map(Vec::len), Some(0), "{json}");

    // A comment-only production edit beside a test edit seeds no probe either,
    // but a production file did change, so "only test code changed" is false.
    let fixture = Fixture::new(&[
        Edit {
            path: "src/lib.rs",
            old: LIB,
            new: "pub fn f(x: i32) -> bool {\n    x > 1 // keep\n}\n",
        },
        Edit {
            path: "tests/it.rs",
            old: TEST_OLD,
            new: TEST_NEW,
        },
    ])?;
    let json = fixture.json()?;
    assert_eq!(outcome_kind(&json), "no_behavioral_candidates", "{json}");
    assert!(evidence_only(&json).is_empty(), "{json}");
    let agent = fixture.run("agent")?;
    assert!(!agent.contains("note=evidence_only_change"), "{agent}");
    Ok(())
}

#[test]
fn an_orphan_production_file_keeps_its_incomplete_record_instead() -> Result<(), String> {
    // `src/orphan.rs` is declared by no `mod`, so rustc never compiles it; it
    // keeps the incomplete orphan limitation and the test edit beside it does
    // not turn the run into an "only test code changed" disclosure.
    let fixture = Fixture::new(&[
        Edit {
            path: "src/orphan.rs",
            old: LOOSE_OLD,
            new: LOOSE_NEW,
        },
        Edit {
            path: "tests/it.rs",
            old: TEST_OLD,
            new: TEST_NEW,
        },
    ])?;
    let json = fixture.json()?;
    assert_eq!(outcome_kind(&json), "partial_with_limitations", "{json}");
    assert!(evidence_only(&json).is_empty(), "{json}");
    Ok(())
}

#[test]
fn a_generated_file_beside_a_test_edit_adds_no_disclosure() -> Result<(), String> {
    // A generated production file is skipped before the role loop; it still
    // changed, so "every changed Rust file is test code" would be false.
    let fixture = Fixture::new(&[
        Edit {
            path: "src/gen.rs",
            old: "// @generated by tool\npub fn g(x: i32) -> bool {\n    x > 1\n}\n",
            new: "// @generated by tool\npub fn g(x: i32) -> bool {\n    x >= 1\n}\n",
        },
        Edit {
            path: "tests/it.rs",
            old: TEST_OLD,
            new: TEST_NEW,
        },
    ])?;
    let json = fixture.json()?;
    let kinds = json["analysis_outcome"]["outcome"]["limitations"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|l| l["kind"].as_str())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    assert!(
        kinds.contains(&"language_scope_unsupported"),
        "fixture precondition: src/gen.rs must be skipped as generated: {json}"
    );
    assert!(evidence_only(&json).is_empty(), "{json}");
    Ok(())
}

#[test]
fn a_path_filter_scopes_the_claim_to_the_requested_files() -> Result<(), String> {
    // `--path tests/**` leaves the production edit out at the user's request;
    // the disclosure speaks only for the files in scope and says so.
    let fixture = Fixture::new(&[
        Edit {
            path: "src/lib.rs",
            old: LIB,
            new: "pub fn f(x: i32) -> bool {\n    x >= 1\n}\n",
        },
        Edit {
            path: "tests/it.rs",
            old: TEST_OLD,
            new: TEST_NEW,
        },
    ])?;
    let json: Value = serde_json::from_str(&fixture.run_with("json", &["--path", "tests/**"])?)
        .map_err(|e| format!("parse json: {e}"))?;
    let kinds = json["analysis_outcome"]["outcome"]["limitations"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|l| l["kind"].as_str())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    assert!(kinds.contains(&"requested_scope_excluded"), "{json}");
    let disclosed = evidence_only(&json);
    assert_eq!(disclosed.len(), 1, "{json}");
    let detail = disclosed[0]["bounded_detail"].as_str().unwrap_or_default();
    assert!(detail.contains("in scope"), "{detail}");
    Ok(())
}
