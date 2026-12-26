#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::super::super::tests::unique_command_test_dir;
use super::{SkippedProject, skipped_closer_project, skipped_closer_project_note};
use crate::domain::LanguageId;
use std::path::{Path, PathBuf};

fn tree(label: &str, files: &[&str]) -> Result<PathBuf, String> {
    let root = unique_command_test_dir(label);
    for file in files {
        let path = root.join(file);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| format!("mkdir {file}: {err}"))?;
        }
        std::fs::write(&path, "").map_err(|err| format!("write {file}: {err}"))?;
    }
    std::fs::canonicalize(&root).map_err(|err| format!("canonicalize: {err}"))
}

fn mkdir(root: &Path, dir: &str) -> Result<PathBuf, String> {
    let path = root.join(dir);
    std::fs::create_dir_all(&path).map_err(|err| format!("mkdir {dir}: {err}"))?;
    Ok(path)
}

/// #17531 F3: a Python package below a Cargo workspace root, run from inside
/// its source tree, names the package and `--root ../..`.
#[test]
fn a_python_package_below_a_rust_root_is_named_with_its_root_spelling() -> Result<(), String> {
    let root = tree(
        "closer-project-py",
        &["Cargo.toml", "py/pkg/pyproject.toml"],
    )?;
    let invocation = mkdir(&root, "py/pkg/src/pkg")?;
    let skipped = skipped_closer_project(&invocation, &root, &[LanguageId::Rust]);
    assert_eq!(
        skipped,
        Some(SkippedProject {
            dir: root.join("py/pkg"),
            marker: "pyproject.toml",
            language: LanguageId::Python,
        })
    );
    let note = skipped_closer_project_note(&invocation, &root, &[LanguageId::Rust], |_, _| true)
        .ok_or("no note for a skipped Python package")?;
    assert!(
        note.contains("is a Python project (pyproject.toml)"),
        "{note}"
    );
    assert!(note.contains("Pass `--root ../..`"), "{note}");
    Ok(())
}

/// #17531 F4/F5: the outermost JavaScript project below the root wins, so
/// a run from one package names the workspace that sees its siblings.
#[test]
fn the_outermost_script_project_below_the_root_is_named() -> Result<(), String> {
    let root = tree(
        "closer-project-js",
        &[
            "Cargo.toml",
            "js/pnpm-workspace.yaml",
            "js/packages/web/package.json",
        ],
    )?;
    let invocation = mkdir(&root, "js/packages/web")?;
    let skipped = skipped_closer_project(&invocation, &root, &[LanguageId::Rust])
        .ok_or("no skipped JavaScript workspace")?;
    assert_eq!(skipped.dir, root.join("js"));
    assert_eq!(skipped.marker, "pnpm-workspace.yaml");
    let note = skipped_closer_project_note(&invocation, &root, &[LanguageId::Rust], |_, _| true)
        .ok_or("no note")?;
    assert!(note.contains("Pass `--root ../..`"), "{note}");
    Ok(())
}

/// Quiet controls: the language is enabled at the root (its sibling tests
/// are read there), the run is at the root, or the invocation is outside it.
#[test]
fn an_analyzed_language_or_a_run_at_the_root_stays_quiet() -> Result<(), String> {
    let root = tree(
        "closer-project-quiet",
        &["Cargo.toml", "py/pkg/pyproject.toml", "frontend/nx.json"],
    )?;
    let py = mkdir(&root, "py/pkg")?;
    let enabled = [LanguageId::Rust, LanguageId::Python];
    assert_eq!(skipped_closer_project(&py, &root, &enabled), None);
    let frontend = mkdir(&root, "frontend")?;
    assert_eq!(
        skipped_closer_project(&frontend, &root, &[LanguageId::JavaScript]),
        None
    );
    assert_eq!(skipped_closer_project(&root, &root, &[]), None);
    let elsewhere = unique_command_test_dir("closer-project-elsewhere");
    assert_eq!(skipped_closer_project(&elsewhere, &root, &[]), None);
    // Positive control for the same tree: with only Rust enabled the Nx
    // project is named, from the project directory itself.
    let note = skipped_closer_project_note(&frontend, &root, &[LanguageId::Rust], |_, _| true)
        .ok_or("no note for the Nx project")?;
    assert!(note.contains("(nx.json)"), "{note}");
    assert!(note.contains("Pass `--root .`"), "{note}");
    Ok(())
}

/// #17722 review: an explicit `--root` keeps `ripr.toml` discovery and
/// language detection, so the note offers the outermost project directory
/// that would analyze the language, not merely the outermost one.
#[test]
fn the_offered_root_is_the_outermost_project_that_would_analyze_it() -> Result<(), String> {
    let root = tree(
        "closer-project-offer",
        &[
            "Cargo.toml",
            "web/pnpm-workspace.yaml",
            "web/clients/shop/package.json",
        ],
    )?;
    let shop = mkdir(&root, "web/clients/shop")?;
    let web = root.join("web");
    let note = skipped_closer_project_note(&shop, &root, &[LanguageId::Rust], |dir, _| {
        dir != web.as_path()
    })
    .ok_or("no note")?;
    assert!(note.contains("(pnpm-workspace.yaml)"), "{note}");
    assert!(note.contains("Pass `--root .` to analyze `"), "{note}");
    assert!(!note.contains("--root ../.."), "{note}");
    Ok(())
}

/// #17722 review: when no project directory would analyze the language, the
/// note names the language list instead of a `--root` that changes nothing.
/// A binary without the adapter names its missing Cargo feature, because the
/// language list cannot help there.
#[test]
fn no_offered_root_when_no_project_would_analyze_it() -> Result<(), String> {
    let root = tree(
        "closer-project-none",
        &["Cargo.toml", "py/pkg/pyproject.toml"],
    )?;
    let pkg = mkdir(&root, "py/pkg")?;
    let note = skipped_closer_project_note(&pkg, &root, &[LanguageId::Rust], |_, _| false)
        .ok_or("no note")?;
    assert!(note.contains("is a Python project"), "{note}");
    assert!(!note.contains("Pass `--root"), "{note}");
    let compiled = LanguageId::Python.is_available();
    assert_eq!(note.contains("`[languages] enabled`"), compiled, "{note}");
    assert_eq!(
        note.contains("built without Cargo feature `lang-python`"),
        !compiled,
        "{note}"
    );
    Ok(())
}
