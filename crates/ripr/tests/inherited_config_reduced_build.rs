//! A `ripr.toml` that enables a preview language this binary was built without
//! (#16130). A file in the analysis root states what the user asked for there,
//! so it is refused with the missing Cargo feature named. A file inherited from
//! an ancestor is repository policy written for the repository's full build: a
//! reduced build analyzes Rust as it would with no config, and the run keeps
//! the preview-language files named in a limitation and the run incomplete
//! instead of refusing.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const POLICY: &str = "[languages]\nenabled = [\"rust\", \"python\"]\n";

const LIB: &str = "pub fn over(amount: i32) -> bool {\n    amount > 1\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn over_boundary() {\n        assert!(super::over(2));\n        assert!(!super::over(1));\n    }\n}\n";

const PY: &str = "def over(amount):\n    return amount > 1\n";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn over(amount: i32) -> bool {\n-    amount > 0\n+    amount > 1\n }\ndiff --git a/tools/over.py b/tools/over.py\n--- a/tools/over.py\n+++ b/tools/over.py\n@@ -1,2 +1,2 @@\n def over(amount):\n-    return amount > 0\n+    return amount > 1\n";

/// `<repo>/.git`, `<repo>/ripr.toml` and the member crate at `<repo>/member`.
struct Repo(PathBuf);

impl Repo {
    fn new() -> Result<Self, String> {
        Self::with_preview(POLICY, "member/tools/over.py", PY, DIFF)
    }

    fn with_preview(policy: &str, path: &str, source: &str, diff: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let repo = Self(std::env::temp_dir().join(format!(
            "ripr-inherited-config-reduced-build-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )));
        let manifest =
            "[package]\nname = \"member\"\nversion = \"0.0.0\"\nedition = \"2024\"\n".to_string();
        for (relative, text) in [
            (".git/HEAD", "ref: refs/heads/main\n"),
            ("ripr.toml", policy),
            ("member/Cargo.toml", manifest.as_str()),
            ("member/src/lib.rs", LIB),
            (path, source),
            ("member/diff.patch", diff),
        ] {
            let path = repo.0.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create {}: {error}", parent.display()))?;
            }
            std::fs::write(&path, text)
                .map_err(|error| format!("write {}: {error}", path.display()))?;
        }
        Ok(repo)
    }

    /// `ripr check --json` at `root`, through the binary: the library entry
    /// point does not load `ripr.toml`, and config discovery is the subject.
    fn check(&self, root: &Path) -> Result<serde_json::Value, String> {
        let diff = self.0.join("member/diff.patch");
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .arg("check")
            .arg("--root")
            .arg(root)
            .arg("--diff")
            .arg(&diff)
            .args(["--mode", "fast", "--json"])
            .output()
            .map_err(|error| format!("run ripr: {error}"))?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into_owned());
        }
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn inherited_policy_keeps_rust_analysis_and_discloses_uncompiled_preview() -> Result<(), String> {
    let repo = Repo::new()?;
    let json = repo.check(&repo.0.join("member"))?;
    let findings = json["findings"].as_array().ok_or("findings array")?;
    assert!(
        findings
            .iter()
            .any(|finding| finding["canonical_gap"]["language"].as_str() == Some("rust")),
        "the Rust change must still be analyzed: {json:#}"
    );
    let complete = json["analysis_outcome"]["analysis_complete"].as_bool();
    if cfg!(feature = "lang-python") {
        // A full build analyzes both languages; the policy is not degraded.
        assert!(
            findings
                .iter()
                .any(|finding| finding["canonical_gap"]["language"].as_str() == Some("python")),
            "{json:#}"
        );
    } else {
        // The configured Python change is named in a public limitation, and
        // the run is not complete over it.
        assert_eq!(complete, Some(false), "{json:#}");
        let limitations = json["analysis_outcome"]["outcome"]["limitations"]
            .as_array()
            .ok_or("limitations array")?;
        let named: Vec<_> = limitations
            .iter()
            .filter(|limitation| {
                limitation["kind"] == "language_adapter_unavailable"
                    && limitation["bounded_detail"].as_str().is_some_and(|detail| {
                        detail.starts_with("python changed 1 file(s)")
                            && detail.contains("`lang-python`")
                            && detail.contains("tools/over.py")
                    })
            })
            .collect();
        assert_eq!(named.len(), 1, "{json:#}");
        assert_eq!(named[0]["affected_items"], 1, "{json:#}");
    }
    Ok(())
}

#[test]
fn direct_policy_still_names_the_missing_feature() -> Result<(), String> {
    let repo = Repo::new()?;
    std::fs::copy(repo.0.join("ripr.toml"), repo.0.join("member/ripr.toml"))
        .map_err(|error| error.to_string())?;
    let result = repo.check(&repo.0.join("member"));
    if cfg!(feature = "lang-python") {
        result?;
    } else {
        let error = result.err().ok_or("a direct config must be refused")?;
        assert!(
            error.contains("built without Cargo feature `lang-python`"),
            "{error}"
        );
    }
    Ok(())
}

#[cfg(all(unix, feature = "lang-go"))]
#[test]
fn public_repo_check_retains_go_syntax_limits_and_production_counts()
-> Result<(), Box<dyn std::error::Error>> {
    use ripr::app::{CheckInput, check_workspace_repo_with_config};

    let root = tempfile::tempdir()?;
    std::fs::write(
        root.path().join("go.mod"),
        "module example.test/pricing\n\ngo 1.22\n",
    )?;
    std::fs::write(
        root.path().join("price.go"),
        "package pricing\nfunc Price() int { return 1 }\n",
    )?;
    std::fs::write(root.path().join("price_test.go"), "package pricing\n")?;
    std::fs::write(
        root.path().join("ripr.toml"),
        "[languages]\nenabled = [\"go\"]\n",
    )?;
    let config = ripr::config::load_for_root(root.path())?;
    let output = check_workspace_repo_with_config(
        CheckInput {
            root: root.path().to_owned(),
            ..CheckInput::default()
        },
        &config,
    )?;
    assert_eq!(output.summary.changed_rust_files, 0);
    assert!(output.findings.is_empty());
    assert_eq!(output.language_runs.len(), 1);
    assert_eq!(output.language_runs[0].language, "go");
    assert_eq!(
        output.language_runs[0].status,
        ripr::LanguageRunStatus::Partial
    );
    assert!(
        output
            .summary
            .changed_files_by_language
            .iter()
            .any(|row| row.language == "go" && row.files == 1)
    );
    Ok(())
}

fn mixed_go_repo() -> Result<Repo, String> {
    let policy = "[languages]\nenabled = [\"rust\", \"go\"]\n";
    let source = "package calc\nfunc over(\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn over(amount: i32) -> bool {\n-    amount > 0\n+    amount > 1\n }\ndiff --git a/calc.go b/calc.go\n--- a/calc.go\n+++ b/calc.go\n@@ -1,2 +1,2 @@\n package calc\n-func over() {}\n+func over(\n";
    Repo::with_preview(policy, "member/calc.go", source, diff)
}

#[test]
fn inherited_go_selection_preserves_rust_evidence() -> Result<(), String> {
    let repo = mixed_go_repo()?;
    let report = repo.check(&repo.0.join("member"))?;
    assert_mixed_go_outcome(&report)
}

#[test]
fn local_go_selection_runs_or_names_the_missing_feature() -> Result<(), String> {
    let repo = mixed_go_repo()?;
    let root = repo.0.join("member");
    std::fs::rename(repo.0.join("ripr.toml"), root.join("ripr.toml"))
        .map_err(|error| error.to_string())?;
    let direct = repo.check(&root);
    if cfg!(feature = "lang-go") {
        assert_mixed_go_outcome(&direct?)
    } else {
        let error = direct
            .err()
            .ok_or("a reduced build must refuse local Go selection")?;
        assert!(
            error.contains("built without Cargo feature `lang-go`"),
            "{error}"
        );
        Ok(())
    }
}

fn assert_mixed_go_outcome(report: &serde_json::Value) -> Result<(), String> {
    assert_eq!(report["analysis_outcome"]["analysis_complete"], false);
    let findings = report["findings"].as_array().ok_or("missing findings")?;
    assert!(!findings.is_empty(), "Rust sibling yielded no evidence");
    assert!(
        findings
            .iter()
            .all(|f| f["canonical_gap"]["language"] == "rust")
    );
    let counts = report["summary"]["changed_files_by_language"]
        .as_array()
        .ok_or("missing changed file counts")?;
    assert!(
        counts
            .iter()
            .any(|r| r["language"] == "rust" && r["files"] == 1)
    );
    assert_eq!(
        go_row(report, "/language_completeness/languages")["status"],
        if cfg!(feature = "lang-go") {
            "partial"
        } else {
            "unavailable"
        },
        "{report:#}"
    );
    if cfg!(feature = "lang-go") {
        assert!(
            counts
                .iter()
                .any(|r| r["language"] == "go" && r["files"] == 1)
        );
        let runs = report["language_runs"]
            .as_array()
            .ok_or("missing language runs")?;
        assert!(
            runs.iter()
                .any(|r| r["language"] == "go" && r["status"] == "partial")
        );
    } else {
        let limits = report["analysis_outcome"]["outcome"]["limitations"]
            .as_array()
            .ok_or("missing limitations")?;
        let unavailable = limits
            .iter()
            .filter(|limit| {
                limit["kind"] == "language_adapter_unavailable"
                    && limit["affected_items"] == 1
                    && limit["bounded_detail"]
                        .as_str()
                        .is_some_and(|s| s.contains("calc.go"))
                    && limit["recovery"]["detail"]
                        .as_str()
                        .is_some_and(|s| s.contains("lang-go"))
            })
            .count();
        assert_eq!(unavailable, 1, "{limits:?}");
    }
    Ok(())
}

fn go_row<'a>(report: &'a serde_json::Value, pointer: &str) -> &'a serde_json::Value {
    let mut rows = report
        .pointer(pointer)
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|row| row["language"] == "go");
    let row = rows.next().unwrap_or(&serde_json::Value::Null);
    assert!(
        rows.next().is_none(),
        "duplicate Go rows at {pointer}: {report:#}"
    );
    row
}

const GO_ONLY: &str = "[languages]\nenabled = [\"go\"]\n";
const VALID_GO: &str = include_str!("../../../fixtures/go_core_valid_zero/input/doc.go");
const VALID_DIFF: &str = include_str!("../../../fixtures/go_core_valid_zero/diff.patch");

#[test]
fn go_only_selection_keeps_syntax_and_behavior_separate() -> Result<(), String> {
    let malformed = include_str!("../../../fixtures/go_core_malformed_mixed/input/value.go");
    let mixed_diff = include_str!("../../../fixtures/go_core_malformed_mixed/diff.patch");
    let start = mixed_diff
        .find("diff --git a/value.go")
        .ok_or("missing Go section")?;
    let malformed_diff = &mixed_diff[start..];
    for (path, source, patch, detail) in [
        ("doc.go", VALID_GO, VALID_DIFF, "Go syntax was inspected."),
        ("value.go", malformed, malformed_diff, "invalid syntax"),
    ] {
        let repo = Repo::with_preview(GO_ONLY, &format!("member/{path}"), source, patch)?;
        let root = repo.0.join("member");
        let report = repo.check(&root)?;
        assert_eq!(
            report["analysis_outcome"]["analysis_complete"], false,
            "{report:#}"
        );
        assert_eq!(report["findings"], serde_json::json!([]), "{report:#}");
        assert_eq!(
            go_row(&report, "/summary/changed_files_by_language")["files"],
            1,
            "{report:#}"
        );
        let advisory = go_row(&report, "/preview_languages");
        assert_eq!(advisory["file_count"], 1, "{report:#}");
        assert_eq!(advisory["enabled"], cfg!(feature = "lang-go"), "{report:#}");
        assert_eq!(advisory["analyzed"], false, "{report:#}");
        if cfg!(feature = "lang-go") {
            assert!(
                advisory["why"]
                    .as_str()
                    .is_some_and(|why| why.contains("syntax inspection")),
                "{report:#}"
            );
        }
        let expected_status = if cfg!(feature = "lang-go") {
            "partial"
        } else {
            "unavailable"
        };
        assert_eq!(
            go_row(&report, "/language_completeness/languages")["status"],
            expected_status,
            "{report:#}"
        );
        let limits = report["analysis_outcome"]["outcome"]["limitations"]
            .as_array()
            .ok_or("limitations")?;
        if cfg!(feature = "lang-go") {
            assert_eq!(
                go_row(&report, "/language_runs")["status"],
                "partial",
                "{report:#}"
            );
            if cfg!(unix) {
                assert!(
                    limits
                        .iter()
                        .any(|l| l["kind"] == "language_scope_unsupported"
                            && l["producer_stage"] == "language_adapter"
                            && l["affected_items"] == 1
                            && l["bounded_detail"]
                                .as_str()
                                .is_some_and(|text| text.contains(detail))
                            && (path == "doc.go" || l["path"] == path)),
                    "{report:#}"
                );
            } else {
                assert!(
                    limits.iter().any(|l| l["kind"] == "producer_failure"),
                    "{report:#}"
                );
            }
        } else {
            assert!(
                limits
                    .iter()
                    .any(|l| l["kind"] == "language_adapter_unavailable"
                        && l["bounded_detail"]
                            .as_str()
                            .is_some_and(|s| s.contains(path))
                        && l["recovery"]["detail"]
                            .as_str()
                            .is_some_and(|s| s.contains("lang-go"))),
                "{report:#}"
            );
        }
    }
    Ok(())
}

#[test]
fn go_module_marker_cannot_enable_go_over_local_rust_only_or_no_config() -> Result<(), String> {
    let repo = Repo::with_preview(GO_ONLY, "member/doc.go", VALID_GO, VALID_DIFF)?;
    let root = repo.0.join("member");
    std::fs::write(
        root.join("go.mod"),
        include_str!("../../../fixtures/go_core_valid_zero/input/go.mod"),
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("ripr.toml"),
        "[languages]\nenabled = [\"rust\"]\n",
    )
    .map_err(|e| e.to_string())?;
    let local = repo.check(&root)?;
    std::fs::remove_file(root.join("ripr.toml")).map_err(|e| e.to_string())?;
    std::fs::remove_file(repo.0.join("ripr.toml")).map_err(|e| e.to_string())?;
    let unconfigured = repo.check(&root)?;
    for report in [local, unconfigured] {
        assert_eq!(
            report["analysis_outcome"]["analysis_complete"], false,
            "{report:#}"
        );
        assert_eq!(report["findings"], serde_json::json!([]), "{report:#}");
        assert!(go_row(&report, "/language_runs").is_null(), "{report:#}");
        let status = if cfg!(feature = "lang-go") {
            "not_selected"
        } else {
            "unsupported"
        };
        assert_eq!(
            go_row(&report, "/language_completeness/languages")["status"],
            status,
            "{report:#}"
        );
    }
    Ok(())
}

#[cfg(feature = "lang-go")]
#[test]
fn go_selection_only_dispatches_exact_source_suffixes() -> Result<(), String> {
    for (path, before, after) in [
        ("upper.GO", "package old", "package new"),
        ("README", "old", "new"),
        ("main.go.txt", "old", "new"),
        (
            "go.mod",
            "module example.test/old",
            "module example.test/new",
        ),
    ] {
        let diff = format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-{before}\n+{after}\n"
        );
        let repo = Repo::with_preview(
            GO_ONLY,
            &format!("member/{path}"),
            &format!("{after}\n"),
            &diff,
        )?;
        let report = repo.check(&repo.0.join("member"))?;
        assert!(
            go_row(&report, "/language_runs").is_null(),
            "{path} was parsed: {report:#}"
        );
        assert!(
            go_row(&report, "/summary/changed_files_by_language").is_null(),
            "{path} counted as Go source: {report:#}"
        );
        if path == "go.mod" {
            let limits = report["analysis_outcome"]["outcome"]["limitations"]
                .as_array()
                .ok_or("graph movement limitations")?;
            assert!(
                limits.iter().any(|l| l["bounded_detail"]
                    .as_str()
                    .is_some_and(|s| s.contains("project graph inputs changed"))),
                "{report:#}"
            );
        }
    }
    Ok(())
}

#[cfg(feature = "lang-go")]
#[test]
fn go_lowercase_and_uppercase_diff_counts_one_parser_input() -> Result<(), String> {
    let diff = format!(
        "{VALID_DIFF}diff --git a/upper.GO b/upper.GO\n--- a/upper.GO\n+++ b/upper.GO\n@@ -1 +1 @@\n-package old\n+package new\n"
    );
    let repo = Repo::with_preview(GO_ONLY, "member/doc.go", VALID_GO, &diff)?;
    let root = repo.0.join("member");
    std::fs::write(root.join("upper.GO"), "package new\n").map_err(|error| error.to_string())?;
    let report = repo.check(&root)?;
    assert_eq!(
        report["analysis_outcome"]["analysis_complete"], false,
        "{report:#}"
    );
    assert_eq!(
        go_row(&report, "/summary/changed_files_by_language")["files"],
        1,
        "{report:#}"
    );
    assert_eq!(
        go_row(&report, "/language_runs")["status"],
        "partial",
        "{report:#}"
    );
    assert_eq!(
        go_row(&report, "/language_completeness/languages")["status"],
        "partial",
        "{report:#}"
    );
    let limits = report["analysis_outcome"]["outcome"]["limitations"]
        .as_array()
        .ok_or("mixed suffix limitations")?;
    assert!(
        limits
            .iter()
            .any(|row| row["kind"] == "language_scope_unsupported"
                && row["affected_items"] == 1
                && row["bounded_detail"]
                    .as_str()
                    .is_some_and(|s| s.contains("upper.GO"))),
        "{report:#}"
    );
    if cfg!(unix) {
        assert!(
            limits.iter().any(|row| row["affected_items"] == 1
                && row["bounded_detail"]
                    .as_str()
                    .is_some_and(|s| s.contains("Go syntax was inspected."))),
            "{report:#}"
        );
    }
    Ok(())
}

#[cfg(all(unix, feature = "lang-go"))]
#[test]
fn committed_go_check_reads_git_blobs_when_a_clean_filter_changes_syntax()
-> Result<(), Box<dyn std::error::Error>> {
    let repo = tempfile::tempdir()?;
    let root = repo.path();
    let git = |args: &[&str]| -> Result<String, Box<dyn std::error::Error>> {
        let output = Command::new("git").current_dir(root).args(args).output()?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(String::from_utf8(output.stdout)?)
    };
    git(&["init", "-q"])?;
    git(&["config", "user.name", "ripr test"])?;
    git(&["config", "user.email", "ripr@example.invalid"])?;
    git(&["config", "commit.gpgsign", "false"])?;
    git(&[
        "config",
        "filter.go-source.clean",
        "sed 's/^ambient source$/package sample/'",
    ])?;
    std::fs::write(root.join(".gitattributes"), "*.go filter=go-source\n")?;
    std::fs::write(root.join(".gitignore"), "/hidden/\n/target/\n")?;
    std::fs::create_dir(root.join("hidden"))?;
    std::fs::write(root.join("hidden/tracked.go"), "package nested\n")?;
    git(&["add", "-f", "hidden/tracked.go"])?;
    std::fs::write(root.join("ripr.toml"), GO_ONLY)?;
    git(&["add", "."])?;
    git(&["commit", "-qm", "base"])?;
    std::fs::write(root.join("main.go"), "ambient source\n")?;
    git(&["add", "main.go"])?;
    git(&["commit", "-qm", "selected Go source"])?;
    assert!(git(&["status", "--porcelain"])?.is_empty());
    assert_eq!(git(&["show", "HEAD:main.go"])?, "package sample\n");
    assert_eq!(
        std::fs::read_to_string(root.join("main.go"))?,
        "ambient source\n"
    );
    let check = |source: &str| -> Result<serde_json::Value, Box<dyn std::error::Error>> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(root)
            .args([
                "check", "--root", ".", "--base", "HEAD^", source, "--mode", "fast", "--json",
            ])
            .output()?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(serde_json::from_slice(&output.stdout)?)
    };
    let working = check("--worktree")?;
    let child = go_row(&working, "/language_completeness/languages");
    assert!(
        !child["limitations"]
            .as_array()
            .ok_or("missing child limitations")?
            .iter()
            .any(|entry| entry
                .as_str()
                .is_some_and(|label| label.starts_with("generated_files_skipped"))),
        "{child:#}"
    );
    assert!(
        working
            .pointer("/canonical_next_action/subject/diff_source/working_tree")
            .is_some()
    );
    assert!(
        working
            .pointer("/analysis_outcome/outcome/limitations")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|rows| rows.iter().any(|row| row["path"] == "main.go"
                && row["bounded_detail"]
                    .as_str()
                    .is_some_and(|detail| detail.contains("invalid syntax"))))
    );
    let committed = || -> Result<serde_json::Value, Box<dyn std::error::Error>> {
        let report = check("--committed")?;
        assert!(
            report
                .pointer("/canonical_next_action/subject/diff_source/committed")
                .is_some()
        );
        let limits = report
            .pointer("/analysis_outcome/outcome/limitations")
            .and_then(serde_json::Value::as_array)
            .ok_or("missing limitations")?;
        assert!(
            limits.iter().any(|row| row["bounded_detail"]
                .as_str()
                .is_some_and(|detail| detail.contains("Go syntax was inspected.")
                    && detail.contains("committed"))),
            "{report:#}"
        );
        Ok(report)
    };
    committed()?;
    std::fs::remove_file(root.join("main.go"))?;
    std::fs::write(root.join("local.go"), "untracked invalid syntax\n")?;
    std::fs::write(root.join("hidden/local.go"), "package nested\n")?;
    std::fs::create_dir_all(root.join("target"))?;
    std::fs::write(root.join("target/build.go"), "package generated\n")?;
    let report = committed()?;
    assert_eq!(report["unanalyzed_working_tree"], true);
    for result in [report, check("--worktree")?] {
        assert_eq!(
            result["untracked_working_tree_source_paths"],
            serde_json::json!(["local.go"])
        );
        assert_eq!(
            result["ignored_working_tree_source_paths"],
            serde_json::json!(["hidden/local.go"])
        );
    }
    Ok(())
}
