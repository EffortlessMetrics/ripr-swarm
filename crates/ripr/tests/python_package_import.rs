//! Tests that import a class or a function from the package that re-exports it
//! (`from pkg0 import Cap`) get the same credit as those that import it from
//! its module.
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
/// in a workspace that holds `files` besides one manifest per package.
fn classes(owner: &str, edit: (&str, &str), files: &[(&str, &str)]) -> Result<Vec<String>, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-package-reexport-{}-{}",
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
    let manifest = "[project]\nname = \"pkg\"\nversion = \"0.1.0\"\n";
    let mut all = vec![
        ("libs/pkg0/pyproject.toml", manifest),
        ("libs/pkg1/pyproject.toml", manifest),
        ("change.diff", diff.as_str()),
    ];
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
const STORE: &str =
    "class Store:\n    def __init__(self, limit):\n        self.limit = limit + 0\n";
const LIMIT: &str = "import os\n\n\ndef limit():\n    return os.environ.get(\"LIMIT\", \"5\")\n";

const PARSE: &str =
    "def parse(n):\n    if n < 0:\n        raise ValueError(\"neg\")\n    return n\n";

/// (case, source, edit, imported name, test body)
const CASES: [(&str, &str, (&str, &str), &str, &str); 5] = [
    (
        "boundary in a function",
        OVER,
        (">", ">="),
        "over",
        "def test_a():\n    assert not over(5)\n    assert over(6)\n",
    ),
    (
        "boundary in a method",
        CAP,
        ("n > ", "n >= "),
        "Cap",
        "def test_a():\n    cap = Cap(5)\n    assert cap.over(5) == False\n    assert cap.over(6) == True\n",
    ),
    (
        "value the constructor stores",
        STORE,
        ("limit + 0", "limit + 1"),
        "Store",
        "def test_a():\n    store = Store(5)\n    assert store.limit == 5\n",
    ),
    (
        "default from the environment",
        LIMIT,
        ("\"5\"", "\"6\""),
        "limit",
        "def test_a(monkeypatch):\n    monkeypatch.delenv(\"LIMIT\", raising=False)\n    assert limit() == \"5\"\n",
    ),
    (
        "raised builtin",
        PARSE,
        ("ValueError", "KeyError"),
        "parse",
        "def test_a():\n    with pytest.raises(ValueError):\n        parse(-1)\n",
    ),
];

/// (package folder, test file)
const PLACES: [(&str, &str); 3] = [
    ("pkg0", "tests/test_m.py"),
    ("libs/pkg0/src/pkg0", "libs/pkg0/tests/test_m.py"),
    ("libs/pkg0/pkg0", "libs/pkg0/tests/test_m.py"),
];

fn read(
    case: (&str, &str, (&str, &str), &str, &str),
    place: (&str, &str),
    init: &str,
    from: &str,
) -> Result<Vec<String>, String> {
    let (_, source, edit, name, body) = case;
    let owner = format!("{}/m.py", place.0);
    let package = format!("{}/__init__.py", place.0);
    let other = format!("{}/other.py", place.0);
    let pytest = if body.contains("pytest.") {
        "import pytest\n"
    } else {
        ""
    };
    let test = format!("{pytest}from {from} import {name}\n\n\n{body}");
    classes(
        &owner,
        edit,
        &[
            (&package, init),
            (&owner, source),
            (&other, source),
            (place.1, &test),
        ],
    )
}

#[test]
fn a_package_import_gets_the_credit_of_a_module_import() -> Result<(), String> {
    let mut lost = Vec::new();
    for case in CASES {
        for place in PLACES {
            // #23614: a nested package gives no credit for a changed exception
            // type in either import form.
            if case.0 == "raised builtin" && place.0 != "pkg0" {
                continue;
            }
            let init = format!("from .m import {}\n", case.3);
            for from in ["pkg0.m", "pkg0"] {
                let found = read(case, place, &init, from)?;
                if found.iter().any(|class| class != "exposed") {
                    lost.push((case.0, place.0, from, found));
                }
            }
        }
    }
    assert_eq!(lost, Vec::new());
    Ok(())
}

#[test]
fn a_package_that_gives_another_object_lends_no_credit() -> Result<(), String> {
    let mut wrong = Vec::new();
    for case in CASES {
        for place in PLACES {
            let name = case.3;
            for init in [
                format!("from .other import {name}\n"),
                format!("from .m import {name}\n\n\ndef {name}(*args):\n    return None\n"),
                format!("from .m import {name}\nfrom .other import {name}\n"),
            ] {
                let found = read(case, place, &init, "pkg0")?;
                if found.iter().any(|class| class == "exposed") {
                    wrong.push((case.0, place.0, init, found));
                }
            }
        }
    }
    assert_eq!(wrong, Vec::new());
    Ok(())
}

#[test]
fn a_patch_through_the_package_name_lends_no_credit() -> Result<(), String> {
    let mut wrong = Vec::new();
    for (patch, body) in [
        (
            "@patch(\"pkg0.Cap.over\", lambda self, n: n > 5)",
            "def test_a():\n    cap = Cap(5)\n    assert cap.over(5) == False\n    assert cap.over(6) == True\n",
        ),
        (
            "@patch.object(Cap, \"over\", lambda self, n: n > 5)",
            "def test_a():\n    cap = Cap(5)\n    assert cap.over(5) == False\n    assert cap.over(6) == True\n",
        ),
    ] {
        for place in PLACES {
            let test = format!(
                "from unittest.mock import patch\nfrom pkg0 import Cap\n\n\n{patch}\n{body}"
            );
            let owner = format!("{}/m.py", place.0);
            let package = format!("{}/__init__.py", place.0);
            let found = classes(
                &owner,
                ("n > ", "n >= "),
                &[
                    (&package, "from .m import Cap\n"),
                    (&owner, CAP),
                    (place.1, &test),
                ],
            )?;
            if found.iter().any(|class| class == "exposed") {
                wrong.push((patch, place.0, found));
            }
        }
    }
    assert_eq!(wrong, Vec::new());
    Ok(())
}
