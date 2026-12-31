//! An import in the package's `__init__.py` does not change which file a test
//! imports, so a changed exception type keeps the credit it has beside an empty
//! `__init__.py`.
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
        "ripr-init-imports-{}-{}",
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

const PARSE: &str =
    "def parse(n):\n    if n < 0:\n        raise ValueError(\"neg\")\n    return n\n";

fn read(init: &str, from: &str) -> Result<Vec<String>, String> {
    let test = format!(
        "import pytest\nfrom {from} import parse\n\n\ndef test_a():\n    with pytest.raises(ValueError):\n        parse(-1)\n"
    );
    classes(
        "pkg0/m.py",
        ("ValueError", "KeyError"),
        &[
            ("pkg0/__init__.py", init),
            ("pkg0/m.py", PARSE),
            (
                "pkg0/other.py",
                "def helper():\n    return 1\n\n\nm = None\n",
            ),
            ("tests/test_m.py", &test),
        ],
    )
}

#[test]
fn a_package_whose_initializer_imports_keeps_the_credit() -> Result<(), String> {
    let mut lost = Vec::new();
    for (init, from) in [
        ("", "pkg0.m"),
        ("from .m import parse\n", "pkg0.m"),
        ("from .m import parse\n", "pkg0"),
        ("from .other import helper\nimport os\n", "pkg0.m"),
        (
            "\"\"\"Parsers.\"\"\"\nfrom .m import parse\n\n__all__ = [\"parse\"]\n__version__ = \"1.0\"\n",
            "pkg0",
        ),
    ] {
        let found = read(init, from)?;
        if found.iter().any(|class| class != "exposed") {
            lost.push((init, from, found));
        }
    }
    assert_eq!(lost, Vec::new());
    Ok(())
}

#[test]
fn an_initializer_that_may_put_another_module_there_gives_no_credit() -> Result<(), String> {
    let mut wrong = Vec::new();
    for (init, from) in [
        ("from .other import m\n", "pkg0.m"),
        ("from .other import *\n", "pkg0.m"),
        ("import os as m\n", "pkg0.m"),
        ("from .m import parse\nparse = print\n", "pkg0"),
        ("from .other import helper as parse\n", "pkg0"),
        ("import sys\nsys.modules[\"pkg0.m\"] = sys\n", "pkg0.m"),
    ] {
        let found = read(init, from)?;
        if found.iter().any(|class| class == "exposed") {
            wrong.push((init, from, found));
        }
    }
    assert_eq!(wrong, Vec::new());
    Ok(())
}
