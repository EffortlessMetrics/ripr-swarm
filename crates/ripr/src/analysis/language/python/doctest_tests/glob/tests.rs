#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! `--doctest-glob` text-file doctests (#17649). Negatives state the ways a
//! text file could be read as reaching a function it does not run.

use super::{GlobDoctests, glob_matches};
use std::path::{Path, PathBuf};

const CONFIG: &str = "[tool.pytest.ini_options]\naddopts = \"--doctest-glob=docs/*.rst\"\n";
const MODULE: &str = "def double(x):\n    return x * 3\n";
const USAGE: &str = "Usage\n=====\n\n>>> from pkg.core import double\n>>> double(5)\n10\n";

fn root(label: &str, config: &str, files: &[(&str, &str)]) -> Result<PathBuf, String> {
    let suffix = crate::testing::unique_temp_suffix();
    let root = std::env::temp_dir().join(format!("ripr-doctest-glob-{label}-{suffix}"));
    std::fs::create_dir_all(&root).map_err(|err| format!("mkdir: {err}"))?;
    std::fs::write(root.join("pyproject.toml"), config).map_err(|err| format!("write: {err}"))?;
    for (path, text) in files {
        let path = root.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| format!("mkdir: {err}"))?;
        }
        std::fs::write(path, text).map_err(|err| format!("write: {err}"))?;
    }
    Ok(root)
}

/// The `(file, line)` of each test the text files yield for `pkg/core.py`.
fn read(
    label: &str,
    config: &str,
    files: &[(&str, &str)],
) -> Result<Vec<(PathBuf, usize)>, String> {
    let root = root(label, config, files)?;
    let tests = GlobDoctests::collect(&root).tests_for(Path::new("pkg/core.py"), MODULE);
    let _ = std::fs::remove_dir_all(&root);
    Ok(tests
        .into_iter()
        .map(|test| (test.file, test.line))
        .collect())
}

#[test]
fn a_globbed_text_example_reaches_the_function_opaquely() -> Result<(), String> {
    let root = root("reaches", CONFIG, &[("docs/usage.rst", USAGE)])?;
    let tests = GlobDoctests::collect(&root).tests_for(Path::new("pkg/core.py"), MODULE);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(tests.len(), 1, "{tests:?}");
    let test = &tests[0];
    assert_eq!(test.line, 5);
    assert_eq!(test.file, Path::new("docs/usage.rst"));
    // Opaque: no assertion is credited as an exact value.
    assert!(
        test.assertions
            .iter()
            .all(|assertion| assertion.oracle_strength.rank()
                < crate::domain::OracleStrength::Strong.rank()),
        "{test:?}"
    );
    // The separate-token form of the flag reads the same.
    let spaced = "[tool.pytest.ini_options]\naddopts = \"--doctest-glob docs/*.rst\"\n";
    assert_eq!(
        read("spaced", spaced, &[("docs/usage.rst", USAGE)])?.len(),
        1
    );
    Ok(())
}

#[test]
fn text_files_pytest_does_not_collect_yield_nothing() -> Result<(), String> {
    for (label, config) in [
        ("none", "[tool.pytest.ini_options]\naddopts = \"-q\"\n"),
        (
            "ignored",
            "[tool.pytest.ini_options]\naddopts = \"--doctest-glob=docs/*.rst --ignore=docs\"\n",
        ),
        (
            "marker",
            "[tool.pytest.ini_options]\naddopts = \"--doctest-glob=docs/*.rst -m slow\"\n",
        ),
        (
            "class",
            "[tool.pytest.ini_options]\naddopts = \"--doctest-glob=docs/[a-z]*.rst\"\n",
        ),
        (
            "elsewhere",
            "[tool.pytest.ini_options]\naddopts = \"--doctest-glob=docs/*.rst\"\ntestpaths = [\"tests\"]\n",
        ),
        (
            "other-glob",
            "[tool.pytest.ini_options]\naddopts = \"--doctest-glob=*.txt\"\n",
        ),
    ] {
        assert_eq!(
            read(label, config, &[("docs/usage.rst", USAGE)])?,
            Vec::new(),
            "{config}"
        );
    }
    // Under a directory pytest does not recurse into.
    assert_eq!(
        read("hidden", CONFIG, &[(".venv/docs/usage.rst", USAGE)])?,
        Vec::new()
    );
    Ok(())
}

#[test]
fn examples_that_do_not_bind_the_changed_function_yield_nothing() -> Result<(), String> {
    for usage in [
        // No import of the changed module.
        ">>> double(5)\n10\n",
        // Another module's `double`.
        ">>> from other.core import double\n>>> double(5)\n10\n",
        // A renamed import.
        ">>> from pkg.core import double as twice\n>>> twice(5)\n10\n",
        // Rebound after the import.
        ">>> from pkg.core import double\n>>> double = lambda x: x\n>>> double(5)\n5\n",
        // A directive the reader does not model.
        ">>> from pkg.core import double\n>>> double(5)  # doctest: +SKIP\n10\n",
        // No expected output to compare.
        ">>> from pkg.core import double\n>>> double(5)\n",
        // The call is not of the function itself.
        ">>> from pkg.core import double\n>>> str(double(5))\n'10'\n",
    ] {
        assert_eq!(
            read("unbound", CONFIG, &[("docs/usage.rst", usage)])?,
            Vec::new(),
            "{usage}"
        );
    }
    Ok(())
}

#[test]
fn globs_match_like_pytest_fnmatch_ex() {
    assert!(glob_matches("docs/*.rst", "docs/usage.rst"));
    assert!(glob_matches("docs/*.rst", "pkg/docs/usage.rst"));
    assert!(glob_matches("docs/*.rst", "docs/api/usage.rst"));
    assert!(glob_matches("*.rst", "docs/usage.rst"));
    assert!(glob_matches("test*.txt", "tests/test_usage.txt"));
    assert!(!glob_matches("docs/*.rst", "documentation/usage.rst"));
    assert!(!glob_matches("docs/*.rst", "docs/usage.md"));
    assert!(!glob_matches("test*.txt", "tests/usage.txt"));
}

#[test]
fn executable_skip_or_fixture_access_refuses_only_its_file() -> Result<(), String> {
    for control in [
        ">>> import pytest\n>>> pytest . skip('skipped')",
        ">>> import pytest as pt\n>>> pt.skip('skipped')",
        ">>> from pytest import skip as leave\n>>> leave('skipped')",
        ">>> fixture = getfixture('skip_here')",
        ">>> value = f\"{getfixture('skip_here')}\"",
        ">>> if True:\n...     getfixture('skip_here')",
        // A bare `...` is a blank line inside the example, not its end.
        ">>> import pytest\n>>> if True:\n...     marker = 1\n...\n...     pytest.skip('skipped')",
        // Both raise an outcome pytest's doctest runner re-raises, so the
        // later prompts never run (pytest 9.1: `1 skipped`, `1 xfailed`).
        ">>> import pytest\n>>> pytest.importorskip('numpy')",
        ">>> from pytest import importorskip\n>>> np = importorskip('numpy')",
        ">>> import pytest\n>>> pytest.xfail('known')",
        ">>> from pytest import *\n>>> xfail('known')",
    ] {
        let skipped = format!("{control}\n{USAGE}");
        let ordinary = format!(
            "The guide explains pytest.skip() and getfixture().\n{}",
            USAGE.replace(
                ">>> double(5)",
                ">>> description = 'getfixture or pytest.skip'  # pytest.skip()\n>>> double(5)"
            )
        );
        let rows = read(
            "control",
            CONFIG,
            &[
                ("docs/skipped.rst", &skipped),
                ("docs/ordinary.rst", &ordinary),
            ],
        )?;
        assert_eq!(
            rows,
            vec![(PathBuf::from("docs/ordinary.rst"), 7)],
            "{control}"
        );
    }
    Ok(())
}

#[test]
fn one_text_snapshot_preserves_same_stem_prompts_and_multiple_modules() -> Result<(), String> {
    let files = [
        (
            "docs/usage.rst",
            ">>> from pkg.core import double\n>>> double(5)\n10\n>>> from pkg.names import nick\n>>> nick()\n'kit'\n",
        ),
        (
            "other/usage.txt",
            ">>> from pkg.core import double\n>>> double(5)\n10\n",
        ),
    ];
    let root = root(
        "snapshot",
        &CONFIG.replace("docs/*.rst", "*.rst --doctest-glob=*.txt"),
        &files,
    )?;
    let snapshot = GlobDoctests::collect(&root);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove snapshot source: {err}"))?;
    let rows = snapshot.tests_for(Path::new("pkg/core.py"), MODULE);
    let rows: Vec<_> = rows
        .iter()
        .map(|test| (test.file.as_path(), test.line))
        .collect();
    assert_eq!(
        rows,
        vec![
            (Path::new("docs/usage.rst"), 2),
            (Path::new("other/usage.txt"), 2)
        ]
    );
    let rows = snapshot.tests_for(Path::new("pkg/names.py"), "def nick():\n    return 'kit'\n");
    let [test] = rows.as_slice() else {
        return Err(format!("expected one nick prompt: {rows:?}"));
    };
    assert_eq!(test.file, Path::new("docs/usage.rst"));
    assert_eq!(test.line, 5);
    assert!(super::super::super::related_tests::verify_command_for_test(test).is_none());
    Ok(())
}
