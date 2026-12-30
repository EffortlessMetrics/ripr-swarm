//! A workspace crate may list itself among its dev-dependencies, usually to
//! turn its own features on for its tests
//! (`demo = { path = ".", features = ["builder"] }`). The name still means
//! the crate's own library, so its integration tests keep every relation and
//! credit they have without the entry.
//!
//! Each row writes a small workspace, changes one boundary, and reads the
//! predicate finding through `check_workspace`. Rows differ from the row
//! without the entry by the entry alone, or by one other stated thing.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir();
        // The workspace redirects the temp directory into `target/`, which a
        // fresh worktree may not hold yet.
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        let path = root.join(format!(
            "ripr-own-dev-dependency-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // Exclusive creation: a colliding directory is never reused or deleted.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }

    fn write(&self, relative: &str, content: &str) -> Result<(), String> {
        let target = self.0.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, content).map_err(|error| error.to_string())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const ROOT: &str = "[workspace]\nmembers = [\"crates/*\"]\nresolver = \"2\"\n";
const INHERITED: &str = "[workspace]\nmembers = [\"crates/*\"]\nresolver = \"2\"\n\n[workspace.dependencies]\ndemo = { path = \"crates/demo\" }\n";

const LIB: &str = "pub const MAX: usize = 3;\n\npub fn fits(len: usize) -> bool {\n    len <= MAX\n}\n\nfn within(len: usize) -> bool {\n    len <= MAX\n}\n\npub fn accept(len: usize) -> bool {\n    within(len)\n}\n";

/// Another package with a `fits` of its own.
const FORK_LIB: &str =
    "pub const MAX: usize = 3;\n\npub fn fits(len: usize) -> bool {\n    len <= MAX\n}\n";

/// Changes the boundary of the public `fits` (line 4) or, with `private`, of
/// `within` (line 8), which tests reach through `accept`.
fn diff(private: bool) -> String {
    let (line, owner) = if private {
        (7, "fn within")
    } else {
        (3, "pub fn fits")
    };
    format!(
        "diff --git a/crates/demo/src/lib.rs b/crates/demo/src/lib.rs\n--- a/crates/demo/src/lib.rs\n+++ b/crates/demo/src/lib.rs\n@@ -{line},3 +{line},3 @@\n {owner}(len: usize) -> bool {{\n-    len < MAX\n+    len <= MAX\n }}\n"
    )
}

const FITS: &str = "use demo::fits;\n\n#[test]\nfn limits() {\n    assert_eq!(fits(3), true);\n    assert_eq!(fits(4), false);\n}\n";
const FITS_FAR: &str =
    "use demo::fits;\n\n#[test]\nfn limits() {\n    assert_eq!(fits(1), true);\n}\n";
const ACCEPT: &str = "use demo::accept;\n\n#[test]\nfn limits() {\n    assert_eq!(accept(3), true);\n    assert_eq!(accept(4), false);\n}\n";

const FEATURES: &str = "\n[features]\nbuilder = []\n";
const OWN: &str = "demo = { path = \".\", features = [\"builder\"] }";
const FORK: &str = "demo = { package = \"demo_fork\", path = \"../fork\" }";

/// The classification of the changed boundary and whether the test `limits`
/// is related to it.
fn outcome(root: &str, entry: &str, test: &str, private: bool) -> Result<(String, bool), String> {
    let scratch = Scratch::create()?;
    let manifest = |name: &str, rest: &str| {
        format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{rest}")
    };
    scratch.write("Cargo.toml", root)?;
    scratch.write(
        "crates/demo/Cargo.toml",
        &manifest(
            "demo",
            &format!("{FEATURES}\n[dev-dependencies]\n{entry}\n"),
        ),
    )?;
    scratch.write("crates/demo/src/lib.rs", LIB)?;
    scratch.write("crates/demo/tests/limits.rs", test)?;
    scratch.write("crates/fork/Cargo.toml", &manifest("demo_fork", ""))?;
    scratch.write("crates/fork/src/lib.rs", FORK_LIB)?;
    scratch.write("change.diff", &diff(private))?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    let line = if private { 8 } else { 4 };
    let finding = json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find(|finding| {
            finding["probe"]["family"] == "predicate"
                && finding["probe"]["line"] == line
                && finding["probe"]["expression"] == "len <= MAX"
        })
        .ok_or_else(|| format!("no finding for the changed boundary: {json}"))?;
    let related = finding["related_tests"]
        .as_array()
        .is_some_and(|tests| tests.iter().any(|test| test["name"] == "limits"));
    let classification = finding["classification"]
        .as_str()
        .ok_or("missing classification")?;
    Ok((classification.to_string(), related))
}

#[test]
fn a_direct_call_keeps_its_credit() -> Result<(), String> {
    let without = outcome(ROOT, "", FITS, false)?;
    assert_eq!(without, ("exposed".to_string(), true));
    assert_eq!(outcome(ROOT, OWN, FITS, false)?, without);
    assert_eq!(
        outcome(INHERITED, "demo = { workspace = true }", FITS, false)?,
        without
    );
    Ok(())
}

#[test]
fn a_test_away_from_the_boundary_gains_nothing() -> Result<(), String> {
    let without = outcome(ROOT, "", FITS_FAR, false)?;
    assert_ne!(without.0, "exposed");
    assert_eq!(outcome(ROOT, OWN, FITS_FAR, false)?, without);
    Ok(())
}

/// Whatever a workspace member's private function reads through its public
/// caller, the entry changes nothing about it.
#[test]
fn a_private_function_reads_alike_with_and_without_the_entry() -> Result<(), String> {
    assert_eq!(
        outcome(ROOT, OWN, ACCEPT, true)?,
        outcome(ROOT, "", ACCEPT, true)?
    );
    Ok(())
}

/// The same import name bound to another package runs another function, however
/// alike the two sources are.
#[test]
fn another_package_under_the_same_name_is_not_credited() -> Result<(), String> {
    assert_ne!(outcome(ROOT, FORK, FITS, false)?.0, "exposed");
    // One target binds the name to the package and another to the fork.
    let split = format!("{OWN}\n\n[target.'cfg(windows)'.dev-dependencies]\n{FORK}");
    assert_ne!(outcome(ROOT, &split, FITS, false)?.0, "exposed");
    Ok(())
}
