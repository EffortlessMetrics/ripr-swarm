//! A change only to test, bench or example Rust code says why nothing was
//! checked (#18038).
//!
//! ripr reads `tests/`, `benches/`, `examples/` and loose files outside a
//! `src` layout as test evidence, so they seed no probe. A diff that changes
//! only such files used to report `no_behavioral_candidates` with no reason,
//! which every format rendered like an all-clear. The producer now attaches an
//! advisory `evidence_only_change` disclosure, and each format shows it. A
//! diff that also changes a production file is left alone.
//!
//! #18055 extends it to a production file whose changed lines all sit in
//! inline test code, and #18053 to Python and TypeScript test files. The run
//! keeps the disclosure only when every language with changed files vouched
//! for it, so a test edit beside another language's production edit, or a
//! deleted source file, never reads as "only tests changed".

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
        Self::with_files(edits, &[])
    }

    /// Like [`Fixture::new`], plus unchanged `files` written before the edits.
    fn with_files(edits: &[Edit<'_>], files: &[(&str, &str)]) -> Result<Self, String> {
        let diff = edits.iter().map(section).collect::<String>();
        let mut all = files.to_vec();
        all.extend(edits.iter().map(|edit| (edit.path, edit.new)));
        Self::raw(&all, &diff)
    }

    /// The workspace holding `files` (after `Cargo.toml` and `src/lib.rs`,
    /// which a listed file may replace) and `diff` as the change.
    fn raw(files: &[(&str, &str)], diff: &str) -> Result<Self, String> {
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
        for (path, text) in files {
            write(&root.join(path), text)?;
        }
        write(&base.join("change.diff"), diff)?;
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
    // #20835: nothing failed, so the recovery must not read as a failure.
    assert_eq!(
        disclosed[0]["recovery"]["kind"], "verify_separately",
        "{json}"
    );

    let human = fixture.run("human")?;
    assert!(
        human.contains(
            "Nothing to check: every changed source file in scope is test code (test, bench or example files, inline test modules, or files outside a source layout), so ripr examined no production behavior."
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
    let full = fixture.run("human-full")?;
    assert!(
        full.contains("evidence_only_change") && !full.contains("inspect the failure"),
        "{full}"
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

const INLINE_OLD: &str = "pub fn f(x: i32) -> bool {\n    x > 1\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n        assert!(super::f(11));\n    }\n}\n";
const INLINE_NEW: &str = "pub fn f(x: i32) -> bool {\n    x > 1\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n        assert!(super::f(12));\n    }\n}\n";

#[test]
fn an_edit_only_inside_an_inline_test_module_is_named() -> Result<(), String> {
    let fixture = Fixture::new(&[Edit {
        path: "src/lib.rs",
        old: INLINE_OLD,
        new: INLINE_NEW,
    }])?;
    let json = fixture.json()?;
    assert_eq!(outcome_kind(&json), "no_behavioral_candidates", "{json}");
    assert_eq!(json["analysis_outcome"]["analysis_complete"], true);
    let disclosed = evidence_only(&json);
    assert_eq!(disclosed.len(), 1, "{json}");
    let detail = disclosed[0]["bounded_detail"].as_str().unwrap_or_default();
    assert!(
        detail.contains("(inline test code: 1 file(s), 2 line(s))"),
        "{detail}"
    );
    assert!(detail.ends_with(": src/lib.rs"), "{detail}");
    let agent = fixture.run("agent")?;
    assert!(agent.contains("\nnote=evidence_only_change|"), "{agent}");
    assert!(
        agent.contains("inline test code (`#[cfg(test)]` modules or `#[test]` functions)"),
        "{agent}"
    );
    Ok(())
}

#[test]
fn adding_a_whole_inline_test_module_is_named() -> Result<(), String> {
    let base = "pub fn f(x: i32) -> bool {\n    x > 1\n}\n";
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,10 @@\n{}+\n+#[cfg(test)]\n+mod tests {{\n+    #[test]\n+    fn t() {{ assert!(super::f(11)); }}\n+}}\n+\n",
        base.lines()
            .map(|line| format!(" {line}\n"))
            .collect::<String>()
    );
    let new = format!(
        "{base}\n#[cfg(test)]\nmod tests {{\n    #[test]\n    fn t() {{ assert!(super::f(11)); }}\n}}\n\n"
    );
    let fixture = Fixture::raw(&[("src/lib.rs", &new)], &diff)?;
    let json = fixture.json()?;
    let disclosed = evidence_only(&json);
    assert_eq!(disclosed.len(), 1, "{json}");
    assert_eq!(disclosed[0]["affected_items"], 1);
    Ok(())
}

#[test]
fn a_production_line_beside_an_inline_test_edit_adds_no_disclosure() -> Result<(), String> {
    let fixture = Fixture::new(&[Edit {
        path: "src/lib.rs",
        old: INLINE_OLD,
        new: &INLINE_NEW.replace("x > 1", "x >= 1"),
    }])?;
    let json = fixture.json()?;
    assert!(evidence_only(&json).is_empty(), "{json}");
    assert_ne!(json["findings"].as_array().map(Vec::len), Some(0), "{json}");
    Ok(())
}

#[test]
fn a_production_item_deleted_just_above_a_test_fn_is_not_test_code() -> Result<(), String> {
    // The removed line's new-side position is the `#[test] fn` line, which
    // the test fn owns; only its earlier neighbour shows it was production.
    let new =
        "pub fn f(x: i32) -> bool {\n    x > 1\n}\n#[test] fn t() {\n    assert!(f(11));\n}\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,5 +1,4 @@\n pub fn f(x: i32) -> bool {\n     x > 1\n }\n-pub use std::fmt::Debug;\n #[test] fn t() {\n";
    let fixture = Fixture::raw(&[("src/lib.rs", new)], diff)?;
    let json = fixture.json()?;
    assert_eq!(outcome_kind(&json), "no_behavioral_candidates", "{json}");
    assert!(evidence_only(&json).is_empty(), "{json}");
    Ok(())
}

#[test]
fn a_production_item_deleted_just_above_a_test_module_is_not_test_code() -> Result<(), String> {
    // `use` lines seed no probe, so only the removed-line rule keeps this
    // deletion from reading as an inline test edit.
    let new = "pub fn f(x: i32) -> bool {\n    x > 1\n}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n        assert!(super::f(11));\n    }\n}\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,6 +1,5 @@\n pub fn f(x: i32) -> bool {\n     x > 1\n }\n-pub use std::fmt::Debug;\n #[cfg(test)]\n mod tests {\n";
    let fixture = Fixture::raw(&[("src/lib.rs", new)], diff)?;
    let json = fixture.json()?;
    assert_eq!(outcome_kind(&json), "no_behavioral_candidates", "{json}");
    assert!(evidence_only(&json).is_empty(), "{json}");
    Ok(())
}

#[cfg(feature = "lang-python")]
const PY_PROD: &str = "def f(x):\n    return x > 1\n";
#[cfg(feature = "lang-python")]
const PY_TEST_OLD: &str = "from m import f\n\ndef test_f():\n    assert f(6)\n";
#[cfg(feature = "lang-python")]
const PY_TEST_NEW: &str = "from m import f\n\ndef test_f():\n    assert f(7)\n";

#[cfg(feature = "lang-python")]
#[test]
fn a_python_test_only_change_is_named() -> Result<(), String> {
    let fixture = Fixture::with_files(
        &[Edit {
            path: "test_m.py",
            old: PY_TEST_OLD,
            new: PY_TEST_NEW,
        }],
        &[("m.py", PY_PROD)],
    )?;
    let json = fixture.json()?;
    assert_eq!(outcome_kind(&json), "no_behavioral_candidates", "{json}");
    let disclosed = evidence_only(&json);
    assert_eq!(disclosed.len(), 1, "{json}");
    let detail = disclosed[0]["bounded_detail"].as_str().unwrap_or_default();
    assert!(
        detail.starts_with("1 changed Python file(s) in scope are test files (test: 1)"),
        "{detail}"
    );
    assert!(detail.ends_with(": test_m.py"), "{detail}");
    let agent = fixture.run("agent")?;
    assert!(agent.contains("\nnote=evidence_only_change|"), "{agent}");
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn a_typescript_test_only_change_is_named() -> Result<(), String> {
    let fixture = Fixture::with_files(
        &[Edit {
            path: "web/m.test.ts",
            old: "import { f } from \"./m\";\ntest(\"f\", () => {\n  expect(f(6)).toBe(true);\n});\n",
            new: "import { f } from \"./m\";\ntest(\"f\", () => {\n  expect(f(7)).toBe(true);\n});\n",
        }],
        &[
            (
                "ripr.toml",
                "[languages]\nenabled = [\"rust\", \"typescript\"]\n",
            ),
            ("package.json", "{\"name\":\"fx\",\"version\":\"1.0.0\"}\n"),
            (
                "web/m.ts",
                "export function f(x: number): boolean {\n  return x > 1;\n}\n",
            ),
        ],
    )?;
    let json = fixture.json()?;
    assert_eq!(outcome_kind(&json), "no_behavioral_candidates", "{json}");
    let disclosed = evidence_only(&json);
    assert_eq!(disclosed.len(), 1, "{json}");
    let detail = disclosed[0]["bounded_detail"].as_str().unwrap_or_default();
    assert!(
        detail.starts_with("1 changed TypeScript/JavaScript file(s) in scope are test files"),
        "{detail}"
    );
    assert!(detail.ends_with(": web/m.test.ts"), "{detail}");
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn a_python_test_edit_beside_an_unprobed_rust_production_edit_adds_no_disclosure()
-> Result<(), String> {
    // The Rust edit seeds no probe (a `use` line) and the Python edit is a
    // test: the Python adapter alone would vouch, but the run must not.
    let fixture = Fixture::with_files(
        &[
            Edit {
                path: "test_m.py",
                old: PY_TEST_OLD,
                new: PY_TEST_NEW,
            },
            Edit {
                path: "src/lib.rs",
                old: &format!("use std::fmt::Debug;\n{LIB}"),
                new: &format!("use std::fmt::Display;\n{LIB}"),
            },
        ],
        &[("m.py", PY_PROD)],
    )?;
    let json = fixture.json()?;
    assert_eq!(outcome_kind(&json), "no_behavioral_candidates", "{json}");
    assert!(evidence_only(&json).is_empty(), "{json}");
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn rust_and_python_test_edits_are_each_named() -> Result<(), String> {
    let fixture = Fixture::with_files(
        &[
            Edit {
                path: "test_m.py",
                old: PY_TEST_OLD,
                new: PY_TEST_NEW,
            },
            Edit {
                path: "tests/it.rs",
                old: TEST_OLD,
                new: TEST_NEW,
            },
        ],
        &[("m.py", PY_PROD)],
    )?;
    let json = fixture.json()?;
    assert_eq!(outcome_kind(&json), "no_behavioral_candidates", "{json}");
    assert_eq!(evidence_only(&json).len(), 2, "{json}");
    Ok(())
}

#[test]
fn a_deleted_source_file_beside_a_test_edit_adds_no_disclosure() -> Result<(), String> {
    let diff = format!(
        "{}diff --git a/m.py b/m.py\ndeleted file mode 100644\n--- a/m.py\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-def f(x):\n-    return x > 1\n",
        section(&Edit {
            path: "tests/it.rs",
            old: TEST_OLD,
            new: TEST_NEW,
        })
    );
    let fixture = Fixture::raw(&[("tests/it.rs", TEST_NEW)], &diff)?;
    let json = fixture.json()?;
    assert!(evidence_only(&json).is_empty(), "{json}");
    Ok(())
}

#[test]
fn gating_an_existing_module_behind_cfg_test_is_a_production_change() -> Result<(), String> {
    // Adding `#[cfg(test)]` drops `helpers` from non-test builds; the added
    // attribute frames a test module only when the diff added that module.
    let old = "pub fn f(x: i32) -> bool {\n    x > 1\n}\n\nmod helpers {\n    pub fn h() -> i32 {\n        1\n    }\n}\n";
    let new = "pub fn f(x: i32) -> bool {\n    x > 1\n}\n#[cfg(test)]\nmod helpers {\n    pub fn h() -> i32 {\n        1\n    }\n}\n";
    let fixture = Fixture::new(&[Edit {
        path: "src/lib.rs",
        old,
        new,
    }])?;
    let json = fixture.json()?;
    assert!(evidence_only(&json).is_empty(), "{json}");
    Ok(())
}

#[test]
fn a_production_item_deleted_between_two_flat_test_fns_is_not_test_code() -> Result<(), String> {
    // Both neighbours of the removed line are test code (the end of `a`, the
    // `#[test] fn b` line), but they belong to different test fns.
    let new = "pub fn f(x: i32) -> bool {\n    x > 1\n}\n#[test] fn a() {\n    assert!(f(11));\n}\n#[test] fn b() {\n    assert!(f(12));\n}\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -4,5 +4,4 @@\n #[test] fn a() {\n     assert!(f(11));\n }\n-pub use std::fmt::Debug;\n #[test] fn b() {\n";
    let fixture = Fixture::raw(&[("src/lib.rs", new)], diff)?;
    let json = fixture.json()?;
    assert_eq!(outcome_kind(&json), "no_behavioral_candidates", "{json}");
    assert!(evidence_only(&json).is_empty(), "{json}");
    Ok(())
}
