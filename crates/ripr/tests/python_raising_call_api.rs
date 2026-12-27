//! Public-API cases for calls that raise before the changed line (#21846).
//! They run the whole-workspace steps the unit tests skip, such as the search
//! for uses of the changed function that no input row holds.
//!
//! Static evidence only: no case here claims a runtime mutation outcome.

#![cfg(feature = "lang-python")]

use ripr::app::{CheckInput, Mode, OutputFormat, check_workspace_with_config, render_check};
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-python-raising-call-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // The guard owns only a directory this call created.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        std::fs::write(self.0.join(name), text).map_err(|error| error.to_string())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const SIZE: &str =
    "def size_of(size, top):\n    if size > top:\n        return 7\n    return size\n";
const DIFF: &str = "diff --git a/size.py b/size.py\n--- a/size.py\n+++ b/size.py\n@@ -3,1 +3,1 @@\n-        return 6\n+        return 7\n";

/// The class of the edit of `return 6` to `return 7` beside `tests`.
fn class(tests: &str) -> Result<String, String> {
    class_beside(DIFF, &[("size.py", SIZE), ("test_size.py", tests)])
}

/// The class of the one edit in `diff`, in a workspace of `files`.
fn class_beside(diff: &str, files: &[(&str, &str)]) -> Result<String, String> {
    let scratch = Scratch::create()?;
    for (name, text) in files {
        scratch.write(name, text)?;
    }
    scratch.write("change.diff", diff)?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let report = check_workspace_with_config(
        CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(scratch.0.join("change.diff")),
            mode: Mode::Fast,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        },
        &config,
    )?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    let findings = json["findings"].as_array().ok_or("missing findings")?;
    let [finding] = findings.as_slice() else {
        return Err(format!("expected one finding: {json}"));
    };
    Ok(finding["classification"]
        .as_str()
        .unwrap_or_default()
        .to_string())
}

/// A test class whose one method holds `raising`, a call that stays below the
/// guard, and `more`.
fn tests(raising: &str, more: &str) -> String {
    format!(
        "import unittest\nimport pytest\nfrom size import size_of\n\n\nclass TestSize(unittest.TestCase):\n    def test_size(self):\n        {raising}\n        assert size_of(4, 5) == 4\n{more}"
    )
}

#[test]
fn a_call_that_raises_at_the_guard_gives_no_credit() -> Result<(), String> {
    for raising in [
        "with pytest.raises(TypeError): size_of('a', 5)",
        "with self.assertRaises(TypeError): size_of('a', 5)",
        "pytest.raises(TypeError, size_of, 'a', 5)",
        "self.assertRaises(TypeError, size_of, 'a', 5)",
        "self.assertRaisesRegex(TypeError, 'not supported', size_of, 'a', 5)",
    ] {
        assert_eq!(class(&tests(raising, ""))?, "weakly_exposed", "{raising}");
        let entered = "        assert size_of(9, 5) == 7\n";
        assert_eq!(class(&tests(raising, entered))?, "exposed", "{raising}");
    }
    Ok(())
}

#[test]
fn a_function_also_handed_to_other_code_keeps_credit() -> Result<(), String> {
    let raising = "self.assertRaises(TypeError, size_of, 'a', 5)";
    for more in [
        "\n\nBIG = list(map(size_of, [9], [5]))\n\n\ndef test_big():\n    assert BIG == [7]\n",
        "\n\ndef test_big():\n    assert list(map(size_of, [9], [5])) == [7]\n",
        "\n\ndef big(*args):\n    pytest.raises(TypeError, size_of, *args)\n    return size_of(9, 5)\n\n\ndef test_big():\n    assert big('a', 5) == 7\n",
    ] {
        assert_eq!(class(&tests(raising, more))?, "exposed", "{more}");
    }
    Ok(())
}

/// A rule that does not read the raising call must not take its file as read:
/// the second file's own exact check catches this edit through an alias.
#[test]
fn a_raises_call_in_a_file_no_rule_reads_keeps_credit() -> Result<(), String> {
    let diff = "diff --git a/core.py b/core.py\n--- a/core.py\n+++ b/core.py\n@@ -2,1 +2,1 @@\n-    return n * 12 + top\n+    return n * 13 + top\n";
    let files = [
        ("core.py", "def total(n, top):\n    return n * 13 + top\n"),
        ("api.py", "from core import total\n"),
        (
            "test_core.py",
            "from core import total\n\n\ndef test_f():\n    assert total(0, 5) == 5\n",
        ),
        (
            "test_b.py",
            "import pytest\nfrom api import total as go\n\n\ndef test_b():\n    pytest.raises(TypeError, go, 'a', 5)\n    assert go(1, 5) == 17\n",
        ),
    ];
    assert_eq!(class_beside(diff, &files)?, "exposed");
    Ok(())
}

/// Another test file that takes a function calling the changed one reaches it,
/// however it runs that function.
#[test]
fn a_caller_of_the_function_in_another_test_file_keeps_credit() -> Result<(), String> {
    let source = format!(
        "{SIZE}\n\ndef cap(size):\n    return size_of(size, 5)\n\n\ndef halve(size):\n    return size / 2\n"
    );
    for (other, class) in [
        (
            "from size import cap\n\n\ndef test_cap():\n    assert list(map(cap, [9])) == [7]\n",
            "exposed",
        ),
        (
            "import pytest\nfrom size import cap\n\n\n@pytest.mark.parametrize('step', [cap])\ndef test_cap(step):\n    assert step(9) == 7\n",
            "exposed",
        ),
        (
            "from size import halve\n\n\ndef test_halve():\n    assert halve(9) == 4.5\n",
            "weakly_exposed",
        ),
    ] {
        let first = tests("pytest.raises(TypeError, size_of, 'a', 5)", "");
        let files = [
            ("size.py", source.as_str()),
            ("test_size.py", first.as_str()),
            ("test_other.py", other),
        ];
        assert_eq!(class_beside(DIFF, &files)?, class, "{other}");
    }
    Ok(())
}
