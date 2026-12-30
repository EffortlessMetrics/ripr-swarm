//! #18935: a relative analysis root with two or more leading `..` components
//! (`../..`) must classify a `[lib] path` crate the way the absolute spelling
//! of the same root does. The manifest-root reader folded `..` into a retained
//! leading `..`, so the root read as the empty path and the custom library
//! root was lost, which turned a `weakly_exposed` finding into
//! `infection_unknown` ("call identity does not resolve to the owner").

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

const OWNER: &str = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        amount - 10\n    } else {\n        amount\n    }\n}\n";
const TESTS: &str = "use boundary_gap_fixture::discounted_total;\n\n#[test]\nfn below_threshold_has_no_discount() {\n    assert_eq!(discounted_total(50, 100), 50);\n}\n\n#[test]\nfn far_above_threshold_discounts() {\n    assert_eq!(discounted_total(10_000, 100), 9_990);\n}\n";

/// Names the source file the child entry `relative_root_fixture_entry` classifies.
const CHILD_SOURCE: &str = "RIPR_RELATIVE_ROOT_CHILD";
/// Starts the line the child entry prints its result on.
const RESULT: &str = "ripr-relative-root-class=";

/// A scratch tree on one volume: the project under test beside a deeper
/// directory the relative spelling is resolved from, so the spelling keeps
/// leading `..` pairs whatever volumes the checkout and the temp directory sit
/// on (#19665: a runner's `D:` checkout has no relative path to its `C:` temp).
struct Scratch {
    base: PathBuf,
    project: PathBuf,
    saved_cwd: Option<PathBuf>,
}

impl Scratch {
    /// Create the tree; the current directory is left alone.
    fn create() -> Result<Self, String> {
        let base = std::env::temp_dir().join(format!(
            "ripr-relative-root-custom-lib-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let project = base.join("project");
        let scratch = Self {
            base,
            project,
            saved_cwd: None,
        };
        std::fs::create_dir_all(scratch.base.join("a/b"))
            .map_err(|error| format!("create {}: {error}", scratch.base.display()))?;
        std::fs::create_dir_all(&scratch.project)
            .map_err(|error| format!("create {}: {error}", scratch.project.display()))?;
        Ok(scratch)
    }

    /// Move the current directory to the tree's `a/b`, the directory
    /// `../../project` resolves from; restored on drop. The current directory
    /// is process-wide and the suites run a program's tests in parallel, so
    /// only the child entry calls this: there it is the one test that runs.
    fn enter(&mut self) -> Result<(), String> {
        let vantage = self.base.join("a/b");
        let saved = std::env::current_dir().map_err(|error| format!("cwd: {error}"))?;
        std::env::set_current_dir(&vantage)
            .map_err(|error| format!("enter {}: {error}", vantage.display()))?;
        self.saved_cwd = Some(saved);
        Ok(())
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

/// The child of `the_class_does_not_depend_on_how_the_root_is_spelled`: the
/// relative spelling resolves against the current directory, so it runs in a
/// process of its own where this is the one test that runs and the current
/// directory is this test's to move (#8474's exact-test child). Outside that
/// child it does nothing.
#[test]
fn relative_root_fixture_entry() -> Result<(), String> {
    let Ok(source) = std::env::var(CHILD_SOURCE) else {
        return Ok(());
    };
    let mut scratch = Scratch::create()?;
    scratch.enter()?;
    // The stimulus is a root with at least two leading `..` components.
    let spelled = relative_spelling(&scratch.project)?;
    let leading = spelled
        .components()
        .take_while(|part| *part == Component::ParentDir)
        .count();
    if leading < 2 {
        return Err(format!("{spelled:?} has {leading} leading `..`"));
    }
    let class = class_of(&scratch, &source, relative_spelling)?;
    println!(
        "{RESULT}{}",
        serde_json::to_string(&class).map_err(|error| error.to_string())?
    );
    Ok(())
}

/// The class with the relative root, from the child entry.
fn relative_class(source: &str) -> Result<ExposureClass, String> {
    // The entry's test name carries this file's module where a suite program
    // mounts it (`suite_q_r::relative_root_custom_lib_path::…`) and nothing
    // where it is its own program.
    let module = module_path!()
        .split_once("::")
        .map_or("", |(_, module)| module);
    let entry = if module.is_empty() {
        "relative_root_fixture_entry".to_string()
    } else {
        format!("{module}::relative_root_fixture_entry")
    };
    let executable = std::env::current_exe().map_err(|error| format!("current exe: {error}"))?;
    let output = Command::new(executable)
        .args(["--exact", &entry, "--nocapture"])
        .env(CHILD_SOURCE, source)
        .output()
        .map_err(|error| format!("spawn the child entry: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return Err(format!(
            "the child entry failed ({}):\n{stdout}\n{stderr}",
            output.status
        ));
    }
    // A single-threaded libtest writes `test <name> ... ` without a newline
    // before the test runs, so the result can share that line.
    stdout
        .lines()
        .find_map(|line| line.split_once(RESULT).map(|(_, result)| result))
        .ok_or_else(|| format!("the child entry printed no result:\n{stdout}\n{stderr}"))
        .and_then(|text| {
            serde_json::from_str(text).map_err(|error| format!("result {text:?}: {error}"))
        })
}

#[test]
fn the_class_does_not_depend_on_how_the_root_is_spelled() -> Result<(), String> {
    let scratch = Scratch::create()?;
    for source in ["price%tax", "pricetax"] {
        let plain = class_of(&scratch, source, absolute)?;
        assert_eq!(
            plain,
            ExposureClass::WeaklyExposed,
            "{source}: absolute root"
        );
        assert_eq!(
            class_of(&scratch, source, through_parents)?,
            plain,
            "{source}: non-normalized root"
        );
        assert_eq!(
            relative_class(source)?,
            plain,
            "{source}: relative root with leading `..` pairs"
        );
    }
    Ok(())
}
