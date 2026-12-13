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

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A root spelled relative to the current directory: one `..` per directory
/// above the scratch project, so it keeps at least two leading `..`.
fn relative_spelling(root: &Path) -> Result<PathBuf, String> {
    let cwd = std::env::current_dir().map_err(|error| format!("cwd: {error}"))?;
    let up = cwd
        .components()
        .filter(|part| matches!(part, Component::Normal(_)))
        .count();
    let below: PathBuf = root
        .components()
        .filter(|part| matches!(part, Component::Normal(_)))
        .collect();
    let mut spelled: PathBuf = (0..up).map(|_| "..").collect();
    spelled.push(below);
    Ok(spelled)
}

/// The class of the changed `>=` in `<source>.rs` (the `[lib] path`), with the
/// project root spelled by `spell`.
fn class_of(
    source: &str,
    spell: impl Fn(&Path) -> Result<PathBuf, String>,
) -> Result<ExposureClass, String> {
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-relative-root-custom-lib-{}-{}",
            std::process::id(),
            source.replace('%', "pct")
        )),
    };
    let root = &repo.root;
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
    for source in ["price%tax", "pricetax"] {
        let plain = class_of(source, absolute)?;
        assert_eq!(
            plain,
            ExposureClass::WeaklyExposed,
            "{source}: absolute root"
        );
        for (label, spell) in [
            ("non-normalized root", through_parents as fn(&Path) -> _),
            ("relative root with leading `..` pairs", relative_spelling),
        ] {
            assert_eq!(class_of(source, spell)?, plain, "{source}: {label}");
        }
    }
    Ok(())
}
