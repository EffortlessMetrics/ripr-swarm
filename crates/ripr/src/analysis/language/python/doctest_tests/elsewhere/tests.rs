#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::mark_examples_run_elsewhere;
use crate::analysis::language::python::classify::classify_change_with_old;
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use crate::domain::{ExposureClass, StageState};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const EXAMPLE: &str = "    >>> same([1, 1])\n    True\n";
const TOX: &str = "[testenv]\ncommands = pytest --doctest-modules {env_site_packages_dir}/pkg {tox_root}/tests {posargs}\n";
const PLAIN_TEST: &str = "def test_x():\n    assert 1\n";

fn reading(
    doc: &str,
    files: &[(&str, &str)],
    test: &str,
) -> Result<(ExposureClass, StageState, usize), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-doctest-elsewhere-{}",
        crate::testing::unique_temp_suffix()
    ));
    std::fs::create_dir_all(&root).map_err(|err| format!("mkdir: {err}"))?;
    for (name, text) in files {
        let path = root.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| format!("mkdir: {err}"))?;
        }
        std::fs::write(path, text).map_err(|err| format!("write: {err}"))?;
    }
    let source = format!(
        "def same(xs):\n    \"\"\"All equal.\n\n{doc}    \"\"\"\n    return len(set(xs)) <= 1\n"
    );
    let line = source.lines().count();
    let (file, test_file) = (Path::new("pkg/it.py"), Path::new("tests/test_it.py"));
    let mut owners = extract_owners(file, &source);
    let tests = extract_tests(test_file, test);
    let sources: HashMap<PathBuf, String> = [
        (file.to_path_buf(), source),
        (test_file.to_path_buf(), test.to_string()),
    ]
    .into_iter()
    .collect();
    mark_examples_run_elsewhere(&mut owners, &tests, &sources, &[file], &root);
    let _ = std::fs::remove_dir_all(&root);
    let finding = classify_change_with_old(
        file,
        line,
        "    return len(set(xs)) <= 1",
        Some("    return len(set(xs)) < 1"),
        &owners,
        &tests,
    )
    .ok_or("the change must yield a finding")?;
    Ok((
        finding.class,
        finding.ripr.reach.state,
        finding.related_tests.len(),
    ))
}

/// A tox command with a target, a workflow step and `doctest.testmod(..)`:
/// "cannot tell", with no test related.
#[test]
fn examples_the_project_runs_elsewhere_are_not_called_unreached() -> Result<(), String> {
    let testmod = "import doctest\nimport pkg.it\n\n\ndef test_doc():\n    assert doctest.testmod(pkg.it).failed == 0\n";
    let workflow = "jobs:\n  t:\n    steps:\n      - run: pytest --doctest-modules pkg\n";
    for (files, test) in [
        (vec![("tox.ini", TOX)], PLAIN_TEST),
        (vec![(".github/workflows/ci.yml", workflow)], PLAIN_TEST),
        (vec![], testmod),
    ] {
        assert_eq!(
            reading(EXAMPLE, &files, test)?,
            (ExposureClass::StaticUnknown, StageState::Unknown, 0),
            "{files:?} {test}"
        );
    }
    Ok(())
}

#[test]
fn without_an_example_or_a_doctest_run_the_function_stays_unreached() -> Result<(), String> {
    let commented = "[testenv]\n# commands = pytest --doctest-modules pkg\ncommands = pytest\n";
    let own = "import doctest\n\n\ndef test_doc():\n    assert doctest.testmod().failed == 0\n";
    for (doc, files, test) in [
        ("", vec![("tox.ini", TOX)], PLAIN_TEST),
        // The example calls another function.
        (
            "    >>> not_same([1, 1])\n    False\n",
            vec![("tox.ini", TOX)],
            PLAIN_TEST,
        ),
        (EXAMPLE, vec![], PLAIN_TEST),
        (EXAMPLE, vec![("tox.ini", commented)], PLAIN_TEST),
        // The test file's own examples.
        (EXAMPLE, vec![], own),
    ] {
        assert_eq!(
            reading(doc, &files, test)?.0,
            ExposureClass::NoStaticPath,
            "{doc} {files:?} {test}"
        );
    }
    Ok(())
}

/// A test that calls the function decides, as without the doctest run.
#[test]
fn a_related_test_keeps_its_own_reading() -> Result<(), String> {
    let test = "from pkg.it import same\n\n\ndef test_same():\n    assert same([1]) is True\n    assert same([1, 2]) is False\n    assert same([]) is True\n";
    let with = reading(EXAMPLE, &[("tox.ini", TOX)], test)?;
    assert_eq!(with, reading(EXAMPLE, &[], test)?);
    assert_eq!(with.2, 1);
    Ok(())
}
