#![cfg(not(ripr_lib_test_skip = "config"))]
//! The bounded detection walk (#16387), marker by marker and limit by limit.

use super::*;
use LanguageId::{JavaScript, Perl, Python, Rust, TypeScript};

type Checked = Result<(), Box<dyn std::error::Error>>;

/// A directory that holds `files`, each empty; a name that ends in `/` is a
/// directory.
fn tree(files: &[&str]) -> std::io::Result<tempfile::TempDir> {
    let root = tempfile::tempdir()?;
    for file in files {
        let path = root.path().join(file);
        if file.ends_with('/') {
            std::fs::create_dir_all(&path)?;
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, "")?;
    }
    Ok(root)
}

fn assert_detected(cases: &[(&[&str], &[LanguageId])]) -> Checked {
    for (files, expected) in cases {
        let root = tree(files)?;
        assert_eq!(detect_languages(root.path()), *expected, "{files:?}");
    }
    Ok(())
}

fn never(_: &str) -> bool {
    false
}

#[test]
fn each_marker_file_names_its_language() -> Checked {
    assert_detected(&[
        (&["Cargo.toml"], &[Rust]),
        (&["tsconfig.json"], &[TypeScript]),
        (&["src/tsconfig.json"], &[TypeScript]),
        (&["deno.json"], &[TypeScript]),
        (&["deno.jsonc"], &[TypeScript]),
        (&["src/package.json"], &[TypeScript]),
        (&["pyproject.toml"], &[Python]),
        (&["setup.cfg"], &[Python]),
        (&["pytest.ini"], &[Python]),
        (&["src/setup.cfg"], &[Python]),
        (&["cpanfile"], &[Perl]),
        (&["Makefile.PL"], &[Perl]),
        (&["Build.PL"], &[Perl]),
        (&["a/b/c/Widget.pm"], &[Perl]),
        (&["a/b/c/widget.pl"], &[Perl]),
        (&["a/b/c/widget.t"], &[Perl]),
        // jsconfig claims the root and names no language.
        (&["jsconfig.json"], &[]),
        (&["README.md", "src/notes.txt"], &[]),
    ])
}

#[test]
fn a_directory_named_like_a_perl_marker_is_none() -> Checked {
    assert_detected(&[
        (&["cpanfile/"], &[]),
        (&["Makefile.PL/x.txt"], &[]),
        (&["lib/Widget.pm/"], &[]),
    ])
}

#[cfg(unix)]
#[test]
fn a_link_to_a_directory_is_no_perl_file() -> Checked {
    let root = tree(&["lib/", "docs/x.txt"])?;
    std::os::unix::fs::symlink(root.path().join("docs"), root.path().join("lib/Widget.pm"))?;
    assert!(detect_languages(root.path()).is_empty());
    Ok(())
}

#[test]
fn a_marker_of_one_language_does_not_hide_another() -> Checked {
    // Directory order differs between hosts, so many files surround the one
    // that a walk ending early would miss.
    let mut rust = vec!["pyproject.toml", "z/only.rs"];
    let mut typescript = vec!["z/only.ts"];
    let mut python = vec!["z/only.py"];
    let more = [
        "a/m.rs", "b/m.rs", "c/m.rs", "d/m.rs", "e/m.rs", "f/m.rs", "g/m.rs", "h/m.rs",
    ];
    rust.extend(["a/m.ts", "b/m.ts", "c/m.ts", "d/m.ts"]);
    typescript.extend(more);
    python.extend(more);
    assert_detected(&[
        (&rust, &[Rust, TypeScript, Python]),
        (&typescript, &[Rust, TypeScript]),
        (&python, &[Rust, Python]),
        (&["Cargo.toml", "a/m.ts"], &[Rust, TypeScript]),
        (
            &["tsconfig.json", "pyproject.toml", "a/m.rs"],
            &[Rust, TypeScript, Python],
        ),
    ])
}

#[test]
fn build_dependency_and_hidden_directories_are_not_entered() -> Checked {
    for skipped in [
        "target",
        "target-x",
        "target.x",
        ".hidden",
        "node_modules",
        "blib",
        "__pycache__",
        "venv",
        "env",
        "site-packages",
        "dist",
        "build",
        "out",
        "vendor",
    ] {
        let files = ["Widget.pm", "m.rs", "m.ts", "m.py", "pkg/pyproject.toml"]
            .map(|file| format!("{skipped}/{file}"));
        let root = tree(&files.each_ref().map(String::as_str))?;
        assert!(detect_languages(root.path()).is_empty(), "{skipped}");
    }
    for entered in ["targets", "outer", "environment"] {
        let file = format!("{entered}/Widget.pm");
        assert_detected(&[(&[&file], &[Perl])])?;
    }
    Ok(())
}

#[test]
fn a_spent_budget_refuses_every_further_entry() {
    let mut budget = WalkBudget::new(1);
    assert!(budget.step());
    assert!(!budget.stopped(), "the last allowed entry ends nothing");
    assert!(!budget.step());
    assert!(!budget.step());
    assert!(budget.partial && budget.stopped());
    assert_eq!(budget.visited, 1);
}

#[test]
fn a_cancelled_walk_stays_stopped_and_is_not_partial() {
    use crate::analysis::cancellation::{AnalysisAbortKind, AnalysisCancellationToken, with_token};

    let token = AnalysisCancellationToken::new();
    token.cancel(AnalysisAbortKind::Cancelled);
    let mut budget = WalkBudget::new(10);
    assert!(!with_token(&token, || budget.step()));
    assert!(budget.stopped());
    assert!(!budget.step(), "the token is gone, the walk is still over");
    assert!(!budget.partial);
    assert_eq!(budget.visited, 0);
}

#[test]
fn no_walk_reads_past_the_budget() -> Checked {
    // Every other language has its marker file, so only the Perl walk runs.
    let root = tree(&["Cargo.toml", "tsconfig.json", "pyproject.toml", "Widget.pm"])?;
    let none = detect_languages_with_budget(root.path(), 0);
    assert_eq!(none.languages, [Rust, TypeScript, Python]);
    assert!(none.partial);
    let all = detect_languages_with_budget(root.path(), 4);
    assert_eq!(all.languages, [Rust, TypeScript, Python, Perl]);
    assert!(!all.partial);

    let root = tree(&["pkg/m.ts"])?;
    for (entries, expected) in [(0, &[][..]), (1, &[]), (2, &[TypeScript])] {
        let found = detect_languages_with_budget(root.path(), entries);
        assert_eq!(found.languages, expected, "{entries} entries");
        assert!(found.entries_visited <= entries);
        // An entry that the budget refuses is not a match.
        let mut budget = WalkBudget::new(entries);
        let matched = any_shallow_extension(root.path(), &mut budget, |found| found == "ts");
        assert_eq!(matched, entries == 2, "{entries} entries");
    }
    Ok(())
}

#[test]
fn each_entry_is_visited_once() -> Checked {
    let root = tree(&["src/a.txt", "src/b.txt", "docs/deep/c.txt"])?;
    let mut budget = WalkBudget::new(100);
    assert!(!any_shallow_extension(root.path(), &mut budget, never));
    // `src`, its two files, `docs` and `docs/deep`.
    assert_eq!(budget.visited, 5);
    let mut budget = WalkBudget::new(100);
    assert!(!any_shallow_extension(
        &root.path().join("missing"),
        &mut budget,
        never
    ));
    assert_eq!(budget.visited, 0);
    Ok(())
}

/// `src` is read by name when the root itself cannot be listed. An account
/// that may list every directory cannot show this.
#[cfg(unix)]
#[test]
fn src_is_read_when_the_root_cannot_be_listed() -> Checked {
    use std::os::unix::fs::PermissionsExt;

    let root = tree(&["src/m.ts"])?;
    let mode = |mode| std::fs::set_permissions(root.path(), PermissionsExt::from_mode(mode));
    mode(0o300)?;
    let listed = std::fs::read_dir(root.path()).is_ok();
    let detected = detect_languages(root.path());
    let stopped = detect_languages_with_budget(root.path(), 0);
    mode(0o700)?;
    assert_eq!(detected, [TypeScript]);
    if !listed {
        assert!(stopped.languages.is_empty());
    }
    Ok(())
}

#[test]
fn a_claimed_root_has_no_nested_python_package() -> Checked {
    for claim in [
        "Cargo.toml",
        "package.json",
        "tsconfig.json",
        "deno.json",
        "deno.jsonc",
        "jsconfig.json",
        "src/tsconfig.json",
        "web/m.ts",
        "web/m.js",
        "m.mjs",
    ] {
        let root = tree(&["tools/py/pyproject.toml", claim])?;
        assert!(
            nested_python_packages_unclaimed(root.path()).is_empty(),
            "{claim}"
        );
    }
    Ok(())
}

#[test]
fn nested_python_packages_are_bounded_in_depth_and_count() -> Checked {
    let found = |files: &[&str]| -> std::io::Result<Vec<String>> {
        Ok(nested_python_packages_unclaimed(tree(files)?.path())
            .iter()
            .map(|path| path.to_string_lossy().replace('\\', "/"))
            .collect())
    };
    for marker in ["pyproject.toml", "setup.py", "setup.cfg", "pytest.ini"] {
        assert_eq!(found(&[&format!("a/b/c/{marker}")])?, ["a/b/c"], "{marker}");
        assert!(
            found(&[&format!("a/b/c/d/{marker}")])?.is_empty(),
            "{marker}"
        );
        assert!(found(&[&format!("a/{marker}/")])?.is_empty(), "{marker}/");
    }
    // A package is not searched for further packages.
    assert_eq!(found(&["a/setup.cfg", "a/b/setup.cfg"])?, ["a"]);
    let many: Vec<String> = (0..12).map(|at| format!("p{at:02}/setup.cfg")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let first = found(&many)?;
    assert_eq!(first.len(), 8);
    assert!(first.is_sorted());
    // A directory is no marker file of the root either.
    assert_eq!(found(&["a/setup.cfg", "tox.ini/"])?, ["a"]);
    // Python source at the root or below `tests` makes the root the project.
    for own in ["m.py", "tests/unit/m.py", "src/pkg/m.py"] {
        assert!(found(&["a/setup.cfg", own])?.is_empty(), "{own}");
    }
    Ok(())
}

#[test]
fn a_root_is_a_python_project_by_marker_file_or_source() -> Checked {
    let is_project = |files: &[&str]| -> std::io::Result<bool> {
        Ok(crate::config::python::detect_python_project(
            tree(files)?.path(),
        ))
    };
    for own in ["tox.ini", "m.py", "src/m.py", "test/unit/m.py"] {
        assert!(is_project(&[own])?, "{own}");
    }
    for other in ["tox.ini/", "docs/m.py", "m.txt"] {
        assert!(!is_project(&[other])?, "{other}");
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn a_name_that_is_no_text_does_not_end_the_python_walk() -> Checked {
    use std::os::unix::ffi::OsStrExt;

    let root = tree(&["a/setup.cfg", "b/setup.cfg", "c/setup.cfg", "d/setup.cfg"])?;
    for at in 0..8u8 {
        let name = [0xff, b'0' + at];
        std::fs::create_dir(root.path().join(std::ffi::OsStr::from_bytes(&name)))?;
    }
    assert_eq!(nested_python_packages_unclaimed(root.path()).len(), 4);
    Ok(())
}

#[test]
fn the_doctor_inventory_leaves_a_settled_scope_alone() -> Checked {
    // jsconfig claims the root, so the package below it is only for doctor.
    let root = tree(&["jsconfig.json", "tools/py/pyproject.toml"])?;
    let scope = detect_languages_with_outcome(root.path());
    assert!(scope.languages.is_empty());
    let inventory = doctor_language_inventory(root.path(), &scope);
    assert_eq!(inventory.languages, [Python]);

    let known = LanguageDetectionOutcome {
        languages: vec![Rust, Python],
        partial: false,
        entries_visited: 3,
        entry_budget: 100,
    };
    let cut = LanguageDetectionOutcome {
        languages: vec![Rust],
        partial: true,
        ..known.clone()
    };
    let unclaimed = LanguageDetectionOutcome {
        languages: vec![Perl],
        ..known.clone()
    };
    let root = tree(&["tools/py/pyproject.toml"])?;
    for settled in [known, cut, unclaimed] {
        assert_eq!(doctor_language_inventory(root.path(), &settled), settled);
    }
    // The walk of a JavaScript root has an allowance of its own, so a scope
    // that spent all but one entry does not cut it short (#21979).
    let javascript = LanguageDetectionOutcome {
        languages: vec![JavaScript],
        partial: false,
        entries_visited: 99,
        entry_budget: 100,
    };
    let inventory = doctor_language_inventory(root.path(), &javascript);
    assert_eq!(inventory.languages, [JavaScript, Python]);
    assert!(!inventory.partial);
    assert_eq!(inventory.entries_visited, 99);
    // That allowance is still a limit.
    let short = LanguageDetectionOutcome {
        entries_visited: 0,
        entry_budget: 1,
        ..javascript
    };
    let inventory = doctor_language_inventory(root.path(), &short);
    assert_eq!(inventory.languages, [JavaScript]);
    assert!(inventory.partial);
    assert_eq!(inventory.entries_visited, 1);
    Ok(())
}
