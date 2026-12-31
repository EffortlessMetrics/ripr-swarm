//! #23296: a test that reads what a function did to the object it was given.
//!
//! `pytest` ran every row on both versions: each credited row fails on the
//! removed line, and the others pass on both.
//!
//! Static evidence only: no row here claims a runtime mutation outcome.

#![cfg(feature = "lang-python")]

use ripr::app::{CheckInput, OutputFormat, check_workspace_with_config, render_check};
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn with(files: &[(&str, &str)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-changed-argument-read-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        for (file, text) in files {
            let file = scratch.0.join(file);
            let folder = file.parent().unwrap_or(Path::new("."));
            std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
            std::fs::write(&file, text).map_err(|error| error.to_string())?;
        }
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of `new`, made from `old`, in `f(o, n)` whose other lines are
/// `rest`; the test builds `object`, hands it over with `1` and runs `check`.
fn class_of(old: &str, new: &str, rest: &str, object: &str, check: &str) -> Result<String, String> {
    let test = format!(
        "from types import SimpleNamespace\nfrom unittest import mock\n\nfrom pkg.lib import f\n\n\nclass O:\n    a = 1\n    n = 1\n    b = 0\n\n\nclass Low:\n    def __setattr__(self, k, v):\n        object.__setattr__(self, k, min(v, 3))\n\n\nAlias = Low\n\n\nclass Inherits(Low):\n    pass\n\n\ndef make():\n    return Low()\n\n\nclass Cap:\n    @property\n    def b(self):\n        return min(self.v, 3)\n\n    @b.setter\n    def b(self, v):\n        self.v = v\n\n\ndef test_b():\n    o = {object}\n    f(o, 1)\n    {check}\n"
    );
    let diff = format!(
        "diff --git a/pkg/lib.py b/pkg/lib.py\n--- a/pkg/lib.py\n+++ b/pkg/lib.py\n@@ -2,1 +2,1 @@\n-    {old}\n+    {new}\n"
    );
    let scratch = Scratch::with(&[
        (
            "pyproject.toml",
            "[project]\nname = \"demo\"\nversion = \"0\"\n",
        ),
        ("pkg/__init__.py", ""),
        ("pkg/lib.py", &format!("def f(o, n):\n    {new}\n{rest}")),
        ("tests/test_lib.py", &test),
        ("change.diff", &diff),
    ])?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let report = check_workspace_with_config(
        CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(scratch.0.join("change.diff")),
            format: OutputFormat::Json,
            ..CheckInput::default()
        },
        &config,
    )?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    match json["findings"].as_array().map(Vec::as_slice) {
        Some([finding]) => finding["classification"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| "the finding has no class".to_string()),
        _ => Err(format!("expected one finding: {}", json["findings"])),
    }
}

#[test]
fn a_read_of_the_written_part_is_credited() -> Result<(), String> {
    for (new, old, rest, object, check) in [
        ("o.b = 3", "o.b = 4", "", "O()", "assert o.b == 3"),
        (
            "o.b = 3",
            "o.b = 4",
            "    return o\n",
            "O()",
            "assert o.b == 3",
        ),
        (
            "o.b = 3",
            "o.b = 4",
            "    o.c = 7\n",
            "O()",
            "assert o.a == 1 and o.b == 3",
        ),
        ("o['b'] = 3", "o['b'] = 4", "", "{}", "assert o == {'b': 3}"),
        (
            "o['b'] = 3",
            "o['b'] = 4",
            "",
            "{'a': 1}",
            "assert o['b'] == 3",
        ),
        (
            "o['b'] = 3",
            "o['b'] = 4",
            "",
            "{}",
            "assert o.get('b') == 3",
        ),
        ("o[n] = 3", "o[n] = 4", "", "{}", "assert o[1] == 3"),
        (
            "o.append(n + 1)",
            "o.append(n)",
            "",
            "[]",
            "assert o == [2]",
        ),
        (
            "o.append(n + 1)",
            "o.append(n)",
            "",
            "[5]",
            "assert o[-1] == 2",
        ),
        (
            "o.append(n + 1)",
            "o.append(n)",
            "",
            "[5]",
            "assert o[1] == 2",
        ),
        (
            "o.append(n + 1)",
            "o.append(n)",
            "    o.append(9)\n",
            "[]",
            "assert o == [2, 9]",
        ),
        ("o.n += 1", "o.n += 2", "", "O()", "assert o.n == 2"),
        ("o.n += 1", "o.n -= 1", "", "O()", "assert o.n == 2"),
        ("o.b = True", "o.b = False", "", "O()", "assert o.b is True"),
        ("o.b = True", "o.b = False", "", "O()", "assert o.b"),
        (
            "o.b = 3",
            "o.b = 4",
            "",
            "SimpleNamespace()",
            "assert o.b == 3",
        ),
        ("o.b = 3", "o.b = 4", "", "mock.Mock()", "assert o.b == 3"),
        (
            "o['b'] = 3",
            "o['b'] = 4",
            "",
            "dict()",
            "assert o['b'] == 3",
        ),
    ] {
        assert_eq!(
            class_of(old, new, rest, object, check)?,
            "exposed",
            "{new}: {check}"
        );
    }
    Ok(())
}

#[test]
fn a_read_of_another_part_is_not_credited() -> Result<(), String> {
    for (new, old, rest, object, check) in [
        ("o.b = 3", "o.b = 4", "", "O()", "assert o.a == 1"),
        ("o.b = 3", "o.b = 4", "", "O()", "assert o.b"),
        ("o.b = 3", "o.b = 4", "", "O()", "assert o.b != 0"),
        (
            "o['b'] = 3",
            "o['b'] = 4",
            "",
            "{'a': 1}",
            "assert o['a'] == 1",
        ),
        ("o['b'] = 3", "o['b'] = 4", "", "{}", "assert 'b' in o"),
        (
            "o.append(n + 1)",
            "o.append(n)",
            "",
            "[]",
            "assert len(o) == 1",
        ),
        (
            "o.append(n + 1)",
            "o.append(n)",
            "",
            "[5]",
            "assert o[0] == 5",
        ),
        (
            "o.b = n > 0",
            "o.b = n > -1",
            "",
            "O()",
            "assert o.b is True",
        ),
        ("o.b = n * 1", "o.b = n", "", "O()", "assert o.b == 1"),
    ] {
        assert_eq!(
            class_of(old, new, rest, object, check)?,
            "weakly_exposed",
            "{new}: {check}"
        );
    }
    Ok(())
}

#[test]
fn a_part_that_may_be_written_again_is_not_credited() -> Result<(), String> {
    for (new, old, rest, object, check) in [
        ("o.b = 3", "o.b = 4", "", "Low()", "assert o.b == 3"),
        ("o.b = 3", "o.b = 4", "", "Inherits()", "assert o.b == 3"),
        (
            "o.b = 3",
            "o.b = 4",
            "    vars(o)['b'] = 7\n",
            "O()",
            "assert o.b == 7",
        ),
        (
            "o.b = 3",
            "o.b = 4",
            "    o.__dict__['b'] = 7\n",
            "O()",
            "assert o.b == 7",
        ),
        (
            "o['b'] = 3",
            "o['b'] = 4",
            "",
            "{}",
            "if len(o) > 5:\n        assert o['b'] == 3",
        ),
        ("o.b = 3", "o.b = 4", "", "Alias()", "assert o.b == 3"),
        ("o.b = 3", "o.b = 4", "", "make()", "assert o.b == 3"),
        ("o.b = 3", "o.b = 4", "", "Cap()", "assert o.b == 3"),
        (
            "o['b'] = 3",
            "o['b'] = 4",
            "",
            "Low()",
            "assert o['b'] == 3",
        ),
        (
            "o.append(n + 1)",
            "o.append(n)",
            "",
            "Low()",
            "assert o == [2]",
        ),
        (
            "o.b = 3",
            "o.b = 4",
            "    o.b = 5\n",
            "O()",
            "assert o.b == 5",
        ),
        (
            "o.b = 3",
            "o.b = 4",
            "    g(o)\n\n\ndef g(o):\n    o.b = 5\n",
            "O()",
            "assert o.b == 5",
        ),
        (
            "o['b'] = 3",
            "o['b'] = 4",
            "    o.clear()\n",
            "{}",
            "assert o == {}",
        ),
        (
            "o.append(n + 1)",
            "o.append(n)",
            "    o.pop()\n",
            "[]",
            "assert o == []",
        ),
        (
            "o.b = 3",
            "o.b = 4",
            "",
            "O()",
            "o.b = 5\n    assert o.b == 5",
        ),
        (
            "o.b = 3",
            "o.b = 4",
            "",
            "O()",
            "setattr(o, 'b', 5)\n    assert o.b == 5",
        ),
        (
            "o.append(n + 1)",
            "o.append(n)",
            "",
            "[]",
            "o.append(7)\n    assert o[-1] == 7",
        ),
        (
            "o.append(n + 1)",
            "o.append(n)",
            "",
            "[]",
            "o.clear()\n    o.append(7)\n    assert o == [7]",
        ),
        (
            "o.b = 3",
            "o.b = 4",
            "    yield 1\n",
            "O()",
            "assert o.b == 0",
        ),
    ] {
        assert_eq!(
            class_of(old, new, rest, object, check)?,
            "weakly_exposed",
            "{new}: {check}"
        );
    }
    Ok(())
}
