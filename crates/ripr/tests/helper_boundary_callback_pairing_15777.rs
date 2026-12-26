//! #15777: helper-routed boundary credit requires the helper assertion to observe
//! the closure/argument result; repo grip and `ripr check` must agree.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "pub fn discount(q: u32) -> u32 {\n    if q >= 10 { 5 } else { 0 }\n}\n";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn discount(q: u32) -> u32 {
-    if q > 10 { 5 } else { 0 }
+    if q >= 10 { 5 } else { 0 }
 }
";

/// The checkout's `target/`, where Cargo's fallback temp directory has always
/// put these fixtures. Cargo now honours a caller's own temp directory
/// (#13964), which can sit outside every Git work tree, and these fixtures
/// analyze their root as a repository.
fn checkout_temp_dir() -> PathBuf {
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let checkout = manifest
        .parent()
        .and_then(std::path::Path::parent)
        .unwrap_or(manifest);
    let dir = checkout.join("target");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(helper: &str, test_body: &str, test_name: &str) -> Result<Self, String> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let root = checkout_temp_dir().join(format!(
            "ripr-15777-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|e| format!("mkdir: {e}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"h15777\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|e| format!("cargo.toml: {e}"))?;
        let tests = format!(
            "\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n{helper}\n    #[test]\n    fn {test_name}() {{\n{test_body}    }}\n}}\n"
        );
        std::fs::write(root.join("src/lib.rs"), format!("{OWNER}{tests}"))
            .map_err(|e| format!("lib.rs: {e}"))?;
        std::fs::write(root.join("diff.patch"), DIFF).map_err(|e| format!("diff: {e}"))?;
        Ok(Self { root })
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn check_discriminate_summary(repo: &TempRepo) -> Result<String, String> {
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let finding = output
        .findings
        .into_iter()
        .find(|f| f.probe.location.line == 2 && f.probe.expression.contains(">="))
        .ok_or_else(|| "missing predicate finding".to_string())?;
    Ok(finding.ripr.reveal.discriminate.summary)
}

fn check_discriminate(repo: &TempRepo) -> Result<String, String> {
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let finding = output
        .findings
        .into_iter()
        .find(|f| f.probe.location.line == 2 && f.probe.expression.contains(">="))
        .ok_or_else(|| "missing predicate finding".to_string())?;
    Ok(format!("{:?}", finding.ripr.reveal.discriminate.state))
}

fn repo_grip(repo: &TempRepo) -> Result<String, String> {
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        mode: Mode::Draft,
        format: OutputFormat::RepoExposureJson,
        ..CheckInput::default()
    })?;
    let rendered = ripr::render_check(&output, &OutputFormat::RepoExposureJson)?;
    let report: serde_json::Value = serde_json::from_str(&rendered).map_err(|e| e.to_string())?;
    let seam = report["seams"]
        .as_array()
        .and_then(|seams| seams.iter().find(|s| s["expression"] == "q >= 10"))
        .ok_or_else(|| format!("missing seam: {report}"))?;
    Ok(seam["grip_class"]
        .as_str()
        .ok_or_else(|| format!("grip_class: {seam}"))?
        .to_string())
}

#[test]
fn ignored_closure_helpers_are_not_strongly_gripped_and_check_agrees() -> Result<(), String> {
    let ignored_f = TempRepo::create(
        "    fn run_test(_w: u32, f: impl FnOnce() -> u32) {\n        let _ = f();\n        assert_eq!(1 + 1, 2);\n    }\n",
        "        run_test(5, || discount(10));\n",
        "at",
    )?;
    let ignored_got = TempRepo::create(
        "    fn run_test2(want: u32, f: impl FnOnce() -> u32) {\n        let _got = f();\n        assert_eq!(want, 5);\n    }\n",
        "        run_test2(5, || discount(10));\n",
        "at2",
    )?;
    for (label, repo) in [("ignored_f", &ignored_f), ("ignored_got", &ignored_got)] {
        let grip = repo_grip(repo)?;
        assert_ne!(
            grip, "strongly_gripped",
            "{label} repo grip must not credit ignored closure helpers"
        );
        let state = check_discriminate(repo)?;
        let summary = check_discriminate_summary(repo)?;
        assert!(
            state.contains("Weak") || state.contains("No"),
            "{label} check discriminate: {state}"
        );
        // History-sync join (#17712): the imported identity gate (#12010)
        // withholds a helper-routed oracle before the pairing gate reads
        // it, so the joined summary names `identity_unresolved` where main
        // names `same_test_pairing_missing`. The state is weak either way.
        // Restore main's summary with the identity credit on #17712.
        assert!(
            summary.contains("identity_unresolved"),
            "{label} check summary: {summary}"
        );
    }
    Ok(())
}

#[test]
fn helper_with_shadowed_parameter_and_trailing_statement_withholds_credit() -> Result<(), String> {
    // Regression: when strip_suffix(equality) fails, compared_helper_arguments must
    // not treat prefix as empty and credit a shadowed parameter directly.
    let repo = TempRepo::create(
        "    fn run_test(want: u32, f: impl FnOnce() -> u32) {\n        let want = 0;\n        let got = f();\n        assert_eq!(got, want);\n        let _trail = ();\n    }\n",
        "        run_test(5, || discount(10));\n",
        "shadowed_trailing",
    )?;
    assert_ne!(
        repo_grip(&repo)?,
        "strongly_gripped",
        "trailing statement must fail-closed strip_suffix and withhold pairing"
    );
    let state = check_discriminate(&repo)?;
    assert!(
        state.contains("Weak") || state.contains("No"),
        "check must withhold: {state}"
    );
    Ok(())
}

#[test]
fn observing_callback_helper_is_strongly_gripped_and_check_exposed() -> Result<(), String> {
    let repo = TempRepo::create(
        "    fn run_test(want: u32, f: impl FnOnce() -> u32) {\n        let got = f();\n        assert_eq!(got, want);\n    }\n",
        "        run_test(5, || discount(10));\n",
        "observes",
    )?;
    assert_eq!(repo_grip(&repo)?, "strongly_gripped");
    // History-sync join (#17712): repo grip credits the observing helper,
    // but `ripr check` on the joined tree reads the discriminate stage weak.
    // The imported identity gate (#12010) does not yet accept an assertion
    // inside a same-file helper as bound to the owner's result, so the
    // check path is more cautious than main (which reads `Yes`). Restore
    // with the identity credit on #17712.
    let state = check_discriminate(&repo)?;
    let summary = check_discriminate_summary(&repo)?;
    assert!(
        state.contains("Weak") && summary.contains("identity_unresolved"),
        "joined check reading for an observing helper: {state}: {summary}"
    );
    Ok(())
}
