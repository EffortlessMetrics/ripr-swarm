//! A `ripr.toml` that enables a preview language this binary was built without
//! (#16130). A file in the analysis root states what the user asked for there,
//! so it is refused with the missing Cargo feature named. A file inherited from
//! an ancestor is repository policy written for the repository's full build: a
//! reduced build analyzes Rust as it would with no config, and the run keeps
//! the preview-language files named in a limitation and the run incomplete
//! instead of refusing. With no file at all, `ripr doctor` names the missing
//! feature instead of calling an absent `ripr.toml` invalid (#20845).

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
            ("ripr.toml", POLICY),
            ("member/Cargo.toml", manifest.as_str()),
            ("member/src/lib.rs", LIB),
            ("member/tools/over.py", PY),
            ("member/diff.patch", DIFF),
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
        let output = ripr()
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

/// The one spawn of the built binary that every test here goes through.
fn ripr() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
}

/// `ripr doctor` stdout at `root`, human or `--json`. A failing doctor exits
/// non-zero and still prints its report, so the status is not checked.
fn doctor(root: &Path, extra: &[&str]) -> Result<String, String> {
    let output = ripr()
        .args(["doctor", "--root"])
        .arg(root)
        .args(extra)
        .output()
        .map_err(|error| format!("run ripr doctor: {error}"))?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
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

/// Limitations that name the changed `tools/over.py` as an unavailable adapter.
fn python_unavailable_limitations(
    json: &serde_json::Value,
) -> Result<Vec<serde_json::Value>, String> {
    let limitations = json["analysis_outcome"]["outcome"]["limitations"]
        .as_array()
        .ok_or("limitations array")?;
    Ok(limitations
        .iter()
        .filter(|limitation| {
            limitation["kind"] == "language_adapter_unavailable"
                && limitation["bounded_detail"]
                    .as_str()
                    .is_some_and(|detail| detail.contains("tools/over.py"))
        })
        .cloned()
        .collect())
}

/// #17502: a `ripr.toml` in the analysis root that sets no `[languages]
/// enabled` list keeps project detection. In a reduced build, detected Python
/// cannot be analyzed, so the Rust run goes ahead and names the changed Python
/// file instead of dropping it without a word. An explicit Rust-only list is
/// the alternate: Python was switched off, so nothing is disclosed.
#[test]
fn list_less_policy_names_detected_python_the_build_cannot_read() -> Result<(), String> {
    let repo = Repo::new()?;
    std::fs::remove_file(repo.0.join("ripr.toml")).map_err(|error| error.to_string())?;
    let member = repo.0.join("member");
    std::fs::write(
        member.join("pyproject.toml"),
        "[project]\nname = \"member\"\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        member.join("ripr.toml"),
        "[severity.findings]\nweakly_exposed = \"note\"\n",
    )
    .map_err(|error| error.to_string())?;
    let json = repo.check(&member)?;
    let findings = json["findings"].as_array().ok_or("findings array")?;
    assert!(
        findings
            .iter()
            .any(|finding| finding["canonical_gap"]["language"].as_str() == Some("rust")),
        "the Rust change must still be analyzed: {json:#}"
    );
    let named = python_unavailable_limitations(&json)?;
    if cfg!(feature = "lang-python") {
        assert!(
            findings
                .iter()
                .any(|finding| finding["canonical_gap"]["language"].as_str() == Some("python")),
            "{json:#}"
        );
        assert!(named.is_empty(), "{json:#}");
    } else {
        assert_eq!(
            json["analysis_outcome"]["analysis_complete"].as_bool(),
            Some(false),
            "{json:#}"
        );
        assert_eq!(named.len(), 1, "{json:#}");
        assert_eq!(named[0]["affected_items"], 1, "{json:#}");
        let recovery = named[0]["recovery"]["detail"].as_str().unwrap_or_default();
        assert!(
            recovery.contains("`lang-python`") && recovery.contains("project detection"),
            "{json:#}"
        );
    }

    std::fs::write(
        member.join("ripr.toml"),
        "[severity.findings]\nweakly_exposed = \"note\"\n\n[languages]\nenabled = [\"rust\"]\n",
    )
    .map_err(|error| error.to_string())?;
    let explicit = repo.check(&member)?;
    assert!(
        python_unavailable_limitations(&explicit)?.is_empty(),
        "{explicit:#}"
    );

    // With no file at all, a reduced build still refuses detected Python.
    std::fs::remove_file(member.join("ripr.toml")).map_err(|error| error.to_string())?;
    let result = repo.check(&member);
    if cfg!(feature = "lang-python") {
        result?;
    } else {
        let error = result
            .err()
            .ok_or("detected Python with no config must be refused")?;
        assert!(
            error.contains("built without Cargo feature `lang-python`"),
            "{error}"
        );
    }
    Ok(())
}

/// Removes the fixture's `ripr.toml` and marks the member as a Python project,
/// next to its Rust crate.
fn mixed_member_without_config(repo: &Repo) -> Result<PathBuf, String> {
    std::fs::remove_file(repo.0.join("ripr.toml")).map_err(|error| error.to_string())?;
    let member = repo.0.join("member");
    std::fs::write(
        member.join("pyproject.toml"),
        "[project]\nname = \"member\"\n[tool.ripr]\nmode = \"fast\"\n",
    )
    .map_err(|error| error.to_string())?;
    Ok(member)
}

#[cfg(not(feature = "lang-python"))]
#[test]
fn doctor_without_a_config_names_the_missing_feature_not_an_invalid_file() -> Result<(), String> {
    let repo = Repo::new()?;
    let member = mixed_member_without_config(&repo)?;
    let human = doctor(&member, &[])?;
    assert!(
        human.contains("! Config: this ripr binary was built without Cargo feature `lang-python`"),
        "{human}"
    );
    for wrong in [
        "invalid ripr.toml",
        "Config path:",
        "correct `ripr.toml`",
        "ripr.toml could not be read",
    ] {
        assert!(!human.contains(wrong), "{wrong}: {human}");
    }
    assert!(
        human.contains(
            "Recommended first command: use a ripr binary built with Cargo feature `lang-python`"
        ),
        "{human}"
    );
    assert!(
        human.contains("pyproject.toml [tool.ripr] is ignored"),
        "{human}"
    );

    let json: serde_json::Value =
        serde_json::from_str(&doctor(&member, &["--json"])?).map_err(|error| error.to_string())?;
    let route = json["canonical_next_action"]["stop"]["recovery_route"]
        .as_str()
        .ok_or("recovery route")?;
    assert!(route.contains("`lang-python`"), "{route}");
    assert!(!route.contains("ripr.toml"), "{route}");
    Ok(())
}

/// A Python-only root: the Rust checks are skipped, and the reason must not
/// blame a `ripr.toml` that is not there.
#[cfg(not(feature = "lang-python"))]
#[test]
fn doctor_without_a_config_skips_rust_checks_without_blaming_a_file() -> Result<(), String> {
    let repo = Repo::new()?;
    let member = mixed_member_without_config(&repo)?;
    std::fs::remove_file(member.join("Cargo.toml")).map_err(|error| error.to_string())?;
    std::fs::remove_dir_all(member.join("src")).map_err(|error| error.to_string())?;
    let human = doctor(&member, &[])?;
    assert!(
        human.contains("! Config: this ripr binary was built without Cargo feature `lang-python`"),
        "{human}"
    );
    assert!(
        human.contains(
            "Rust not detected at this root (no Cargo.toml or .rs files); detected: python"
        ),
        "{human}"
    );
    assert!(!human.contains("ripr.toml could not be read"), "{human}");
    Ok(())
}

/// A Rust-only list beside preview-language sections: the warning must not tell
/// the user to list a language this binary cannot analyze (#20845). It holds
/// for the root's own file, where listing it is refused, and for an inherited
/// file, where the listed language is left out.
#[cfg(not(any(feature = "lang-python", feature = "lang-typescript")))]
#[test]
fn check_inert_preview_sections_do_not_advise_an_uncompiled_language() -> Result<(), String> {
    for inherited in [false, true] {
        let repo = Repo::new()?;
        let member = repo.0.join("member");
        let config = if inherited {
            repo.0.join("ripr.toml")
        } else {
            member.join("ripr.toml")
        };
        std::fs::write(
            &config,
            "[languages]\nenabled = [\"rust\"]\n\n[languages.python]\n\n[typescript]\n",
        )
        .map_err(|error| error.to_string())?;
        let output = ripr()
            .arg("check")
            .arg("--root")
            .arg(&member)
            .arg("--diff")
            .arg(member.join("diff.patch"))
            .output()
            .map_err(|error| format!("run ripr check: {error}"))?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "inherited={inherited}: {stderr}");
        for (section, language, feature) in [
            ("[languages.python]", "python", "lang-python"),
            ("[typescript]", "typescript", "lang-typescript"),
        ] {
            let expected = format!(
                "{section} has no effect because languages.enabled does not list `{language}`, and this ripr binary was built without Cargo feature `{feature}`, so this build cannot analyze `{language}` even when it is listed"
            );
            assert!(
                stderr.contains(&expected),
                "inherited={inherited}: {stderr}"
            );
            assert!(
                !stderr.contains(&format!("add `{language}` to languages.enabled")),
                "inherited={inherited}: {stderr}"
            );
            assert!(
                !stderr.contains("would be refused"),
                "inherited={inherited}: {stderr}"
            );
        }
    }
    Ok(())
}

/// The alternate: a `ripr.toml` that does not parse is still the file's fault,
/// in every build.
#[test]
fn doctor_with_a_malformed_config_still_calls_the_file_invalid() -> Result<(), String> {
    let repo = Repo::new()?;
    let member = mixed_member_without_config(&repo)?;
    std::fs::write(member.join("ripr.toml"), "not = [toml\n").map_err(|error| error.to_string())?;
    let human = doctor(&member, &[])?;
    assert!(human.contains("! Config: invalid ripr.toml"), "{human}");
    assert!(
        human.contains("Recommended first command: correct `ripr.toml` so it loads"),
        "{human}"
    );
    assert!(!human.contains("built without Cargo feature"), "{human}");
    Ok(())
}
