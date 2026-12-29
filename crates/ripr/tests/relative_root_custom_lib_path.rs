//! #18935: a relative analysis root with two or more leading `..` components
//! (`../..`) must classify a `[lib] path` crate the way the absolute spelling
//! of the same root does. The manifest-root reader folded `..` into a retained
//! leading `..`, so the root read as the empty path and the custom library
//! root was lost, which turned a `weakly_exposed` finding into
//! `infection_unknown` ("call identity does not resolve to the owner").

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::{Component, Path, PathBuf};

const OWNER: &str = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        amount - 10\n    } else {\n        amount\n    }\n}\n";
const TESTS: &str = "use boundary_gap_fixture::discounted_total;\n\n#[test]\nfn below_threshold_has_no_discount() {\n    assert_eq!(discounted_total(50, 100), 50);\n}\n\n#[test]\nfn far_above_threshold_discounts() {\n    assert_eq!(discounted_total(10_000, 100), 9_990);\n}\n";

/// A scratch tree on one volume: the project under test beside a deeper
/// directory the test works from, so a relative spelling of the project keeps
/// leading `..` pairs whatever volumes the checkout and the temp directory sit
/// on (#19665: a runner's `D:` checkout has no relative path to its `C:` temp).
struct Scratch {
    base: PathBuf,
    project: PathBuf,
    saved_cwd: Option<PathBuf>,
}

impl Scratch {
    /// Move the current directory into the tree. The current directory is
    /// process-wide, and this is the only test in this binary.
    fn enter() -> Result<Self, String> {
        let base = std::env::temp_dir().join(format!(
            "ripr-relative-root-custom-lib-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let vantage = base.join("a/b");
        std::fs::create_dir_all(&vantage)
            .map_err(|error| format!("create {}: {error}", vantage.display()))?;
        let saved_cwd = std::env::current_dir().map_err(|error| format!("cwd: {error}"))?;
        std::env::set_current_dir(&vantage)
            .map_err(|error| format!("enter {}: {error}", vantage.display()))?;
        let project = base.join("project");
        let scratch = Self {
            base,
            project,
            saved_cwd: Some(saved_cwd),
        };
        std::fs::create_dir_all(&scratch.project)
            .map_err(|error| format!("create {}: {error}", scratch.project.display()))?;
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Some(cwd) = self.saved_cwd.take() {
            let _ = std::env::set_current_dir(cwd);
        }
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn canonical(path: &Path) -> Result<PathBuf, String> {
    std::fs::canonicalize(path).map_err(|error| format!("canonicalize {path:?}: {error}"))
}

/// The project spelled relative to the current directory: one `..` per
/// directory above the two paths' common ancestor, then the directories below
/// it. From the scratch tree's `a/b` the project is `../../project`.
fn relative_spelling(root: &Path) -> Result<PathBuf, String> {
    let cwd = std::env::current_dir().map_err(|error| format!("cwd: {error}"))?;
    let (cwd, root) = (canonical(&cwd)?, canonical(root)?);
    let cwd: Vec<Component> = cwd.components().collect();
    let root: Vec<Component> = root.components().collect();
    let shared = cwd
        .iter()
        .zip(&root)
        .take_while(|(here, there)| here == there)
        .count();
    if shared == 0 {
        return Err(format!("{root:?} has no common ancestor with the cwd"));
    }
    let mut spelled: PathBuf = (0..cwd.len() - shared)
        .map(|_| Component::ParentDir)
        .collect();
    spelled.extend(root[shared..].iter().copied());
    Ok(spelled)
}

/// The class of the changed `>=` in `<source>.rs` (the `[lib] path`), with the
/// project root spelled by `spell`.
fn class_of(
    scratch: &Scratch,
    source: &str,
    spell: impl Fn(&Path) -> Result<PathBuf, String>,
) -> Result<ExposureClass, String> {
    // A fresh project for every spelling: the same path, only this call's files.
    let root = &scratch.project;
    let _ = std::fs::remove_dir_all(root);
    std::fs::create_dir_all(root.join("src"))
        .map_err(|error| format!("create {}: {error}", root.display()))?;
    let path = format!("src/{source}.rs");
    let write = |name: &str, text: &str| -> Result<(), String> {
        let file = root.join(name);
        let parent = file
            .parent()
            .ok_or_else(|| format!("no parent: {}", file.display()))?;
        std::fs::create_dir_all(parent).map_err(|error| format!("dir {file:?}: {error}"))?;
        std::fs::write(&file, text).map_err(|error| format!("write {file:?}: {error}"))
    };
    write(
        "Cargo.toml",
        &format!(
            "[package]\nname = \"boundary_gap_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[lib]\nname = \"boundary_gap_fixture\"\npath = \"{path}\"\n"
        ),
    )?;
    write(&path, OWNER)?;
    write("tests/pricing.rs", TESTS)?;
    std::fs::create_dir_all(root.join("py/deep")).map_err(|error| format!("py/deep: {error}"))?;
    write(
        "diff.patch",
        &format!(
            "diff --git a/{path} b/{path}\nindex 0000000..1111111 100644\n--- a/{path}\n+++ b/{path}\n@@ -1,5 +1,5 @@\n pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {{\n-    if amount > discount_threshold {{\n+    if amount >= discount_threshold {{\n         amount - 10\n     }} else {{\n         amount\n"
        ),
    )?;
    let output = check_workspace(CheckInput {
        root: spell(root)?,
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|error| format!("check: {error}"))?;
    let found = output
        .findings
        .into_iter()
        .find(|finding| {
            finding
                .probe
                .expression
                .contains("amount >= discount_threshold")
        })
        .ok_or_else(|| format!("no finding for the changed `>=` in {path}"))?;
    Ok(found.class)
}

fn absolute(root: &Path) -> Result<PathBuf, String> {
    Ok(root.to_path_buf())
}

fn through_parents(root: &Path) -> Result<PathBuf, String> {
    Ok(root.join("py/deep/../.."))
}

#[test]
fn the_class_does_not_depend_on_how_the_root_is_spelled() -> Result<(), String> {
    let scratch = Scratch::enter()?;
    // The stimulus is a root with at least two leading `..` components.
    let spelled = relative_spelling(&scratch.project)?;
    let leading = spelled
        .components()
        .take_while(|part| *part == Component::ParentDir)
        .count();
    assert!(leading >= 2, "{spelled:?} has {leading} leading `..`");
    for source in ["price%tax", "pricetax"] {
        let plain = class_of(&scratch, source, absolute)?;
        assert_eq!(
            plain,
            ExposureClass::WeaklyExposed,
            "{source}: absolute root"
        );
        for (label, spell) in [
            ("non-normalized root", through_parents as fn(&Path) -> _),
            ("relative root with leading `..` pairs", relative_spelling),
        ] {
            assert_eq!(
                class_of(&scratch, source, spell)?,
                plain,
                "{source}: {label}"
            );
        }
    }
    Ok(())
}
