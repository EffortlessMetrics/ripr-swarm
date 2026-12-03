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
