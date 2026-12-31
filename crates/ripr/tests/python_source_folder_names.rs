//! A package in a source folder that is not called `src` (maturin's `python/`)
//! is imported by its own name, although the project file is outside the folder.
#![cfg(feature = "lang-python")]

use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use ripr::{CheckInput, Mode, OutputFormat, check_workspace_with_config, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The classes of the edit of line `line` of `owner` from `old` to `new`,
/// in a workspace that holds `files`.
fn classes(owner: &str, edit: (&str, &str), files: &[(&str, &str)]) -> Result<Vec<String>, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-source-folder-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let source = files
        .iter()
        .find(|(name, _)| *name == owner)
        .map(|(_, text)| *text)
        .ok_or("no owner file")?;
    let line = source
        .lines()
        .position(|line| line.contains(edit.0))
        .ok_or("no changed line")?;
    let changed = source.lines().nth(line).ok_or("no changed line")?;
    let diff = format!(
        "--- a/{owner}\n+++ b/{owner}\n@@ -{0} +{0} @@\n-{changed}\n+{1}\n",
        line + 1,
        changed.replace(edit.0, edit.1)
    );
    let after = source.replacen(edit.0, edit.1, 1);
    let mut all = vec![("change.diff", diff.as_str())];
    all.extend(files.iter().map(|(name, text)| {
        let text = if *name == owner { after.as_str() } else { text };
        (*name, text)
    }));
    for (name, text) in all {
        let path = scratch.0.join(name);
        let folder = path.parent().ok_or("no folder")?;
        std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        std::fs::write(path, text).map_err(|error| error.to_string())?;
    }
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let report = check_workspace_with_config(
        CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(scratch.0.join("change.diff")),
            mode: Mode::Draft,
            format: OutputFormat::Json,
            ..CheckInput::default()
        },
        &config,
    )?;
    let text = render_check(&report, &OutputFormat::Json)?;
    let json: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    json["findings"]
        .as_array()
        .filter(|findings| !findings.is_empty())
        .ok_or_else(|| format!("no findings in {text}"))?
        .iter()
        .map(|finding| {
            finding["classification"]
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| "no classification".to_string())
        })
        .collect()
}

const OVER: &str = "def over(n):\n    return n > 5\n";
const CAP: &str = "class Cap:\n    def __init__(self, limit):\n        self.limit = limit\n\n    def over(self, n):\n        return n > self.limit\n";
const TEST: &str = "from pkg.m import over\n\n\ndef test_over():\n    assert over(5) == False\n    assert over(6) == True\n";
const CAP_TEST: &str = "from pkg.m import Cap\n\n\ndef test_over():\n    cap = Cap(5)\n    assert cap.over(5) == False\n    assert cap.over(6) == True\n";
const PACKAGE_TEST: &str = "from pkg import over\n\n\ndef test_over():\n    assert over(5) == False\n    assert over(6) == True\n";
const OWNER: &str = "python/pkg/m.py";

#[test]
fn a_package_in_any_source_folder_is_imported_by_its_name() -> Result<(), String> {
    let mut lost = Vec::new();
    for project in ["", "bindings/python/"] {
        for folder in ["src", "python", "py_src", "source", "services/api"] {
            for tests in ["tests".to_string(), format!("{folder}/tests")] {
                for (source, test, init) in [
                    (OVER, TEST, ""),
                    (CAP, CAP_TEST, ""),
                    (OVER, PACKAGE_TEST, "from .m import over\n"),
                    (OVER, PACKAGE_TEST, "from pkg.m import over\n"),
                ] {
                    // The field of a class is read through another name table,
                    // which learns the folder with #23631.
                    if test == CAP_TEST && folder != "src" {
                        continue;
                    }
                    let owner = format!("{project}{folder}/pkg/m.py");
                    let found = classes(
                        &owner,
                        (">", ">="),
                        &[
                            (&format!("{project}pyproject.toml"), ""),
                            (&format!("{project}{folder}/pkg/__init__.py"), init),
                            (&owner, source),
                            (&format!("{project}{tests}/test_m.py"), test),
                        ],
                    )?;
                    if found.iter().any(|class| class != "exposed") {
                        lost.push((owner, tests.clone(), test, init, found));
                    }
                }
            }
        }
    }
    assert_eq!(lost, Vec::new());
    Ok(())
}

#[test]
fn a_namespace_package_and_a_root_without_a_project_file_keep_the_name() -> Result<(), String> {
    let mut lost = Vec::new();
    let namespace_test = TEST.replace("pkg.m", "acme.pkg.m");
    for (case, owner, files) in [
        (
            "a namespace package",
            "python/acme/pkg/m.py",
            vec![
                ("pyproject.toml", ""),
                ("python/acme/pkg/__init__.py", ""),
                ("python/acme/pkg/m.py", OVER),
                ("tests/test_m.py", namespace_test.as_str()),
            ],
        ),
        (
            "Pants, with the test beside the module",
            "src/python/pkg/m.py",
            vec![
                ("pants.toml", ""),
                ("src/python/pkg/__init__.py", ""),
                ("src/python/pkg/m.py", OVER),
                ("src/python/pkg/m_test.py", TEST),
            ],
        ),
        (
            "the bindings of a C++ library",
            OWNER,
            vec![
                ("CMakeLists.txt", ""),
                ("python/pkg/__init__.py", ""),
                (OWNER, OVER),
                ("python/tests/test_m.py", TEST),
            ],
        ),
    ] {
        let found = classes(owner, (">", ">="), &files)?;
        if found.iter().any(|class| class != "exposed") {
            lost.push((case, found));
        }
    }
    assert_eq!(lost, Vec::new());
    Ok(())
}

#[test]
fn a_name_that_may_be_another_file_gives_no_credit() -> Result<(), String> {
    let mut credited = Vec::new();
    for (case, files) in [
        (
            "another package of the name at the repository root",
            vec![
                ("pyproject.toml", ""),
                ("python/pkg/__init__.py", ""),
                (OWNER, OVER),
                ("pkg/__init__.py", ""),
                ("pkg/m.py", OVER),
                ("tests/test_m.py", TEST),
            ],
        ),
        (
            "another source folder with the package",
            vec![
                ("pyproject.toml", ""),
                ("python/pkg/__init__.py", ""),
                (OWNER, OVER),
                ("legacy/pkg/__init__.py", ""),
                ("legacy/pkg/m.py", OVER),
                ("tests/test_m.py", TEST),
            ],
        ),
        (
            "the test of a nested project with its own package of the name",
            vec![
                ("pyproject.toml", ""),
                ("python/pkg/__init__.py", ""),
                (OWNER, OVER),
                ("tools/x/pyproject.toml", ""),
                ("tools/x/pkg/__init__.py", ""),
                ("tools/x/pkg/m.py", OVER),
                ("tools/x/tests/test_m.py", TEST),
            ],
        ),
        (
            "a source folder that is a package itself",
            vec![
                ("pyproject.toml", ""),
                ("python/__init__.py", ""),
                ("python/pkg/__init__.py", ""),
                (OWNER, OVER),
                ("tests/test_m.py", TEST),
            ],
        ),
    ] {
        let found = classes(OWNER, (">", ">="), &files)?;
        if found.iter().any(|class| class == "exposed") {
            credited.push(case);
        }
    }
    assert_eq!(credited, Vec::<&str>::new());
    Ok(())
}
