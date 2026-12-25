//! A test that uses the crate's own macro from another file hides no call to a
//! function nothing names (#21279, RIPR-SPEC-0117).
//!
//! indexmap's `IndexSet::select_nth_unstable` was new and no test named it,
//! but its neighbour tests build their sets with `indexset!`, defined in
//! `src/macros.rs`. That definition is in the workspace, so the method reads
//! `no_static_path`. A macro that can build a name, or that another crate may
//! answer, keeps the answer undecided.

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

/// The class of the change to `Bag::nth` when the only test, in
/// `src/bag/tests.rs`, builds its value with `bag!`. `macros` is
/// `src/macros.rs` and `imports` the start of `src/bag.rs`.
fn class_of(macros: &str, imports: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-crate-macro-reach-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )),
    };
    std::fs::create_dir_all(repo.root.join("tests"))
        .map_err(|error| format!("create test directory failed: {error}"))?;
    std::fs::create_dir_all(repo.root.join("src/bag"))
        .map_err(|error| format!("create source directory failed: {error}"))?;
    let write = |path: &str, text: &str| {
        std::fs::write(repo.root.join(path), text)
            .map_err(|error| format!("write {path} failed: {error}"))
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"w\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[features]\nstd = []\n\n[workspace]\n",
    )?;
    write(
        "src/lib.rs",
        "#[macro_use]\nmod macros;\npub mod bag;\npub use crate::bag::Bag;\n",
    )?;
    write("src/macros.rs", macros)?;
    // An item macro ripr does not read, in another test crate: it cannot
    // rebind the `cfg!` that `src/bag/tests.rs` calls.
    write(
        "tests/quick.rs",
        "quickcheck::quickcheck! {\n    fn prop(value: u32) -> bool {\n        value == value\n    }\n}\n",
    )?;
    write(
        "src/bag/tests.rs",
        "use super::*;\n\n#[test]\nfn a_bag_has_a_length() {\n    let last = if cfg!(miri) { 2 } else { 3 };\n    assert_eq!(bag![1, last].len(), 2);\n}\n",
    )?;
    let before = format!(
        "{imports}pub struct Bag(pub Vec<u32>);\nimpl Bag {{\n    pub fn len(&self) -> usize {{\n        self.0.len()\n    }}\n    pub fn nth(&self) -> usize {{\n"
    );
    let line = before.lines().count() + 1;
    write(
        "src/bag.rs",
        &format!("{before}        self.0.len() + 1\n    }}\n}}\n\n#[cfg(test)]\nmod tests;\n"),
    )?;
    write(
        "diff.patch",
        &format!(
            "diff --git a/src/bag.rs b/src/bag.rs\nindex 1111111..2222222 100644\n--- a/src/bag.rs\n+++ b/src/bag.rs\n@@ -{line},1 +{line},1 @@\n-        self.0.len() + 2\n+        self.0.len() + 1\n"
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
        findings => Err(format!("expected one finding, got {}", findings.len())),
    }
}

const BAG: &str = "/// Builds a bag.\n#[cfg(feature = \"std\")]\n#[cfg_attr(docsrs, doc(cfg(feature = \"std\")))]\n#[macro_export]\nmacro_rules! bag {\n    ($($value:expr),*) => {{\n        let mut values = Vec::new();\n        // One push per value.\n        $(values.push($value);)*\n        $crate::Bag(values)\n    }};\n}\n";

#[test]
fn a_crate_macro_from_another_file_hides_no_call() -> Result<(), String> {
    assert_eq!(class_of(BAG, "")?, ExposureClass::NoStaticPath);
    Ok(())
}

#[test]
fn a_crate_macro_that_may_hide_a_call_keeps_reach_undecided() -> Result<(), String> {
    let builds_a_name = BAG.replace("$crate::Bag(values)", "paste!([<make_ bag>](values))");
    let names_the_method = BAG.replace(
        "$crate::Bag(values)",
        "{ let made = $crate::Bag(values); made.nth(); made }",
    );
    for (macros, imports) in [
        (builds_a_name.as_str(), ""),
        (names_the_method.as_str(), ""),
        // Without the `std` feature, a glob may bring in another `bag!`.
        (BAG, "use other::prelude::*;\n"),
        (BAG, "use other::bag;\n"),
    ] {
        let class = class_of(macros, imports)?;
        assert_ne!(class, ExposureClass::NoStaticPath, "{macros}{imports}");
        assert_ne!(class, ExposureClass::Exposed, "{macros}{imports}");
    }
    Ok(())
}
