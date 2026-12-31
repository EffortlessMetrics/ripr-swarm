//! A class built through its imported module (`m.Cap(5)`) lends its constructor
//! argument to the method that reads the field, as `Cap(5)` does.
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
        "ripr-class-through-module-{}-{}",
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

const SOURCE: &str = "class Cap:\n    def __init__(self, limit):\n        self.limit = limit\n\n    def over(self, n):\n        return n > self.limit\n\n\nclass Other(Cap):\n    def over(self, n):\n        return n == 5\n";
const BUILD: &str =
    "    c = m.Cap(5)\n    assert c.over(5) is False\n    assert c.over(6) is True\n";

/// The classes of the `>` to `>=` edit in `Cap.over`, with `test` and any
/// `extra` files beside it.
fn read(test: &str, extra: &[(&str, &str)]) -> Result<Vec<String>, String> {
    let mut files = vec![
        (
            "pyproject.toml",
            "[project]\nname = \"acme\"\nversion = \"1\"\n",
        ),
        ("acme/__init__.py", ""),
        ("acme/m.py", SOURCE),
        ("tests/test_m.py", test),
    ];
    files.extend_from_slice(extra);
    classes("acme/m.py", ("n > self.limit", "n >= self.limit"), &files)
}

#[test]
fn a_class_built_through_its_module_is_read_as_by_name() -> Result<(), String> {
    for test in [
        format!("from acme import m\n\n\ndef test_over():\n{BUILD}"),
        format!(
            "from acme import m as mod\n\n\ndef test_over():\n{}",
            BUILD.replace("m.Cap", "mod.Cap")
        ),
        format!(
            "import acme.m as mod\n\n\ndef test_over():\n{}",
            BUILD.replace("m.Cap", "mod.Cap")
        ),
        format!(
            "import acme.m\n\n\ndef test_over():\n{}",
            BUILD.replace("m.Cap", "acme.m.Cap")
        ),
        "from acme import m\n\n\ndef test_over():\n    assert m.Cap(5).over(5) is False\n"
            .to_string(),
        format!(
            "from acme.m import Cap\n\n\ndef test_over():\n{}",
            BUILD.replace("m.Cap", "Cap")
        ),
    ] {
        assert_eq!(read(&test, &[])?, ["exposed"], "{test}");
    }
    Ok(())
}

#[test]
fn a_module_that_may_hold_another_class_gives_no_credit() -> Result<(), String> {
    let test = |before: &str, body: &str| {
        format!(
            "from unittest import mock\nfrom acme import m\n\n\n{before}def test_over():\n{body}"
        )
    };
    let indented = BUILD.replace("    ", "        ");
    for text in [
        // Not on the boundary.
        test("", "    c = m.Cap(5)\n    assert c.over(9) is True\n"),
        // The class is replaced for the test.
        test(
            "",
            &format!("    with mock.patch.object(m, \"Cap\", m.Other):\n{indented}"),
        ),
        test(
            "",
            &format!("    with mock.patch(\"acme.m.Cap\", mock.Mock()):\n{indented}"),
        ),
        test("@mock.patch.object(m, \"Cap\", m.Other)\n", BUILD),
        test("@mock.patch(\"acme.m.Cap\", m.Other)\n", BUILD),
        test("m.Cap = m.Other\n\n\n", BUILD),
        test("def setup_function():\n    m.Cap = m.Other\n\n\n", BUILD),
        test(
            "def setup_function():\n    setattr(m, \"Cap\", m.Other)\n\n\n",
            BUILD,
        ),
        test("", &format!("    m.Cap = m.Other\n{BUILD}")),
        test(
            "def swap(module):\n    module.Cap = module.Other\n\n\n",
            &format!("    swap(m)\n{BUILD}"),
        ),
        test("", &format!("    setattr(m, \"Cap\", m.Other)\n{BUILD}")),
        // Another class of the module.
        test("", &BUILD.replace("m.Cap", "m.Other")),
        // The module is another object.
        test("", &format!("    m = mock.Mock()\n{BUILD}")),
    ] {
        let seen = read(&text, &[])?;
        assert!(
            !seen.iter().any(|class| class == "exposed"),
            "{text}: {seen:?}"
        );
    }
    let plain = format!("from acme import m\n\n\ndef test_over():\n{BUILD}");
    for conftest in [
        "from acme import m\n\nm.Cap = m.Other\n",
        "import pytest\nfrom acme import m\n\n\n@pytest.fixture(autouse=True)\ndef swap(monkeypatch):\n    monkeypatch.setattr(m, \"Cap\", m.Other)\n",
        "import pytest\n\n\n@pytest.fixture(autouse=True)\ndef swap(monkeypatch):\n    monkeypatch.setattr(\"acme.m.Cap\", object)\n",
    ] {
        let seen = read(&plain, &[("tests/conftest.py", conftest)])?;
        assert!(
            !seen.iter().any(|class| class == "exposed"),
            "{conftest}: {seen:?}"
        );
    }
    Ok(())
}
