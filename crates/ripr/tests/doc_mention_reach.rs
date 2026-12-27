//! A new method that only documentation mentions has no test path (#21271,
//! RIPR-SPEC-0005).
//!
//! indexmap's `IndexSet::select_nth_unstable` was new, no test or code named
//! it, and its docs link the `slice` method it mirrors. The crate also runs its
//! README as doctests. Neither can call the method, so it reads
//! `no_static_path`. Docs that spell the name where it may run, or that ripr
//! cannot read, keep the answer undecided.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const README_DOCTESTS: &str =
    "#[doc = include_str!(\"../README.md\")]\n#[cfg(doctest)]\npub struct ReadmeDoctests;\n";
const PLAIN_README: &str = "# W\n\n```\nassert_eq!(w::W(2).len(), 2);\n```\n";

/// The class of the change to `W::nth`, a method with `docs` above it, in a
/// crate with `extra` items and, when given, a README.
fn class_of(docs: &str, extra: &str, readme: Option<&str>) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-doc-mention-reach-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )),
    };
    let write = |path: &str, text: &str| {
        std::fs::write(repo.root.join(path), text)
            .map_err(|error| format!("write {path} failed: {error}"))
    };
    std::fs::create_dir_all(repo.root.join("src"))
        .map_err(|error| format!("create source directory failed: {error}"))?;
    write(
        "Cargo.toml",
        "[package]\nname = \"w\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    if let Some(readme) = readme {
        write("README.md", readme)?;
    }
    let before = format!(
        "pub struct W(pub u32);\nimpl W {{\n    pub fn len(&self) -> u32 {{\n        self.0\n    }}\n{docs}    pub fn nth(&self) -> u32 {{\n"
    );
    let line = before.lines().count() + 1;
    let lib = format!(
        "{before}        self.0 + 1\n    }}\n}}\n{extra}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn reads_the_length() {{\n        assert_eq!(W(2).len(), 2);\n    }}\n}}\n"
    );
    write("src/lib.rs", &lib)?;
    write(
        "diff.patch",
        &format!(
            "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-        self.0 + 2\n+        self.0 + 1\n"
        ),
    )?;
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    match output.findings.as_slice() {
        [finding] => Ok(finding.class.clone()),
        other => Err(format!("premise: exactly one finding, got {other:?}")),
    }
}

#[test]
fn a_new_method_only_docs_mention_has_no_test_path() -> Result<(), String> {
    for (docs, extra, readme) in [
        ("", "", None),
        ("    /// Analogous to [`slice::nth`].\n", "", None),
        ("    // Was `w.nth()` before.\n", "", None),
        ("", README_DOCTESTS, Some(PLAIN_README)),
        (
            "    /// Analogous to [`slice::nth`].\n",
            README_DOCTESTS,
            Some(PLAIN_README),
        ),
    ] {
        assert_eq!(
            class_of(docs, extra, readme)?,
            ExposureClass::NoStaticPath,
            "{docs}{extra}{readme:?}"
        );
    }
    Ok(())
}

#[test]
fn docs_that_may_call_the_method_keep_the_answer_undecided() -> Result<(), String> {
    let concat = README_DOCTESTS.replace(
        "include_str!(\"../README.md\")",
        "concat!(include_str!(\"../README.md\"), \"\")",
    );
    let own_macro =
        format!("macro_rules! include_str {{ ($path:literal) => {{ \"\" }}; }}\n{README_DOCTESTS}");
    for (docs, extra, readme) in [
        // The README calls it, in a doctest or in prose.
        (
            "",
            README_DOCTESTS,
            Some("```\nassert_eq!(w::W(2).nth(), 3);\n```\n"),
        ),
        ("", README_DOCTESTS, Some("Call `nth` for the next one.\n")),
        // Docs ripr cannot read, or cannot read as that file.
        ("", README_DOCTESTS, None),
        ("", concat.as_str(), Some(PLAIN_README)),
        ("", own_macro.as_str(), Some(PLAIN_README)),
        // The method's own docs may name it without a backtick.
        ("    /// Like slice nth, but owned.\n", "", None),
    ] {
        assert_ne!(
            class_of(docs, extra, readme)?,
            ExposureClass::NoStaticPath,
            "{docs}{extra}{readme:?}"
        );
    }
    Ok(())
}
