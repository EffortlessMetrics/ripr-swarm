//! A package below the repository root without a `src` folder
//! (`libs/pkg0/pkg0/m.py`) is imported as `pkg0.m`. Its tests get the same
//! credit as those of a package at the repository root.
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
        "ripr-nested-flat-package-{}-{}",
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

#[test]
fn a_nested_package_without_a_src_folder_gets_the_credit_of_a_root_package() -> Result<(), String> {
    let mut lost = Vec::new();
    for (case, source, edit, test) in [
        (
            "bare assert on a function",
            OVER,
            (">", ">="),
            "from pkg0.m import over\n\n\ndef test_over():\n    assert not over(5)\n    assert over(6)\n",
        ),
        (
            "bare assert on a method",
            CAP,
            ("n > ", "n >= "),
            "from pkg0.m import Cap\n\n\ndef test_over():\n    cap = Cap(5)\n    assert not cap.over(5)\n    assert cap.over(6)\n",
        ),
        (
            "equality on a method",
            CAP,
            ("n > ", "n >= "),
            "from pkg0.m import Cap\n\n\ndef test_over():\n    cap = Cap(5)\n    assert cap.over(5) == False\n    assert cap.over(6) == True\n",
        ),
        (
            "value the constructor stores",
            STORE,
            ("limit + 0", "limit + 1"),
            "from pkg0.m import Store\n\n\ndef test_store():\n    store = Store(5)\n    assert store.limit == 5\n",
        ),
        (
            "default from the environment",
            LIMIT,
            ("\"5\"", "\"6\""),
            "from pkg0.m import limit\n\n\ndef test_limit(monkeypatch):\n    monkeypatch.delenv(\"LIMIT\", raising=False)\n    assert limit() == \"5\"\n",
        ),
    ] {
        for (place, owner, init) in [
            (
                "src",
                "libs/pkg0/src/pkg0/m.py",
                "libs/pkg0/src/pkg0/__init__.py",
            ),
            (
                "no src",
                "libs/pkg0/pkg0/m.py",
                "libs/pkg0/pkg0/__init__.py",
            ),
        ] {
            let found = classes(
                owner,
                edit,
                &[
                    (init, ""),
                    (owner, source),
                    ("libs/pkg0/tests/test_m.py", test),
                ],
            )?;
            if found.iter().any(|class| class != "exposed") {
                lost.push((case, place, found));
            }
        }
    }
    assert_eq!(lost, Vec::new());
    Ok(())
}

#[test]
fn a_test_of_a_same_named_module_in_another_package_gives_no_credit() -> Result<(), String> {
    let test = "from common.m import over\n\n\ndef test_over():\n    assert not over(5)\n    assert over(6)\n";
    let found = classes(
        "libs/pkg0/common/m.py",
        (">", ">="),
        &[
            ("libs/pkg0/common/__init__.py", ""),
            ("libs/pkg0/common/m.py", OVER),
            ("libs/pkg1/common/__init__.py", ""),
            ("libs/pkg1/common/m.py", OVER),
            ("libs/pkg1/tests/test_m.py", test),
        ],
    )?;
    assert!(!found.contains(&"exposed".to_string()), "{found:?}");
    Ok(())
}
