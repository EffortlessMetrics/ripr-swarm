//! A bare `assert f(..)` pins the result when every way out of `f` gives a
//! `bool`, not only when its body is one `return` (#21717).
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

/// Whether the edit of the one `@` in `source` from `>` to `>=` reads
/// `exposed` with `test` as the whole test file.
fn exposed(source: &str, test: &str) -> Result<bool, String> {
    exposed_after(source, (">", ">="), test)
}

/// The same for the edit of `@` from the one text to the other.
fn exposed_after(source: &str, (old, new): (&str, &str), test: &str) -> Result<bool, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-every-return-bool-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let line = source
        .lines()
        .position(|line| line.contains('@'))
        .ok_or("no changed line")?;
    let changed = source.lines().nth(line).ok_or("no changed line")?;
    let diff = format!(
        "--- a/gate.py\n+++ b/gate.py\n@@ -{0} +{0} @@\n-{1}\n+{2}\n",
        line + 1,
        changed.replace('@', old),
        changed.replace('@', new)
    );
    for (name, text) in [
        (
            "pyproject.toml",
            "[project]\nname = \"gate\"\nversion = \"0.1.0\"\n[tool.pytest.ini_options]\n",
        ),
        ("gate.py", source.replace('@', new).as_str()),
        ("test_gate.py", test),
        ("change.diff", diff.as_str()),
    ] {
        std::fs::create_dir_all(&scratch.0).map_err(|error| error.to_string())?;
        std::fs::write(scratch.0.join(name), text).map_err(|error| error.to_string())?;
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
    let findings = json["findings"]
        .as_array()
        .filter(|findings| !findings.is_empty())
        .ok_or_else(|| format!("no findings in {text}"))?;
    Ok(findings
        .iter()
        .all(|finding| finding["classification"] == "exposed"))
}

const AT_LIMIT: &str =
    "from gate import over\n\n\ndef test_over():\n    assert over(5)\n    assert not over(4)\n";
const METHOD: &str = "from gate import Cap\n\n\ndef test_over():\n    cap = Cap(5)\n    assert cap.over(5)\n    assert not cap.over(4)\n";

#[test]
fn a_function_whose_every_return_is_a_bool_is_pinned_by_a_bare_assert() -> Result<(), String> {
    let mut lost = Vec::new();
    for (case, source, test) in [
        (
            "two returns",
            "def over(n):\n    if n @ 5:\n        return True\n    return False\n",
            AT_LIMIT,
        ),
        (
            "both branches",
            "def over(n):\n    \"\"\"Whether.\"\"\"\n    if n @ 5:\n        return True\n    else:\n        return False\n",
            AT_LIMIT,
        ),
        (
            "a method and its field",
            "class Cap:\n    def __init__(self, limit):\n        self.limit = limit\n\n    def over(self, n):\n        if n @ self.limit:\n            return True\n        return False\n",
            METHOD,
        ),
        (
            "a guard that raises",
            "def over(n):\n    if n < 0:\n        raise ValueError(\"negative\")\n    if n @ 5:\n        return True\n    return False\n",
            AT_LIMIT,
        ),
    ] {
        if !exposed(source, test)? {
            lost.push(case);
        }
    }
    assert_eq!(lost, Vec::<&str>::new());
    Ok(())
}

#[test]
fn a_bare_assert_pins_nothing_where_another_value_may_come_back() -> Result<(), String> {
    let far =
        "from gate import over\n\n\ndef test_over():\n    assert over(9)\n    assert not over(1)\n";
    let mut credited = Vec::new();
    for (case, source, test) in [
        (
            "a path runs off the end",
            "def over(n):\n    if n @ 5:\n        return True\n",
            AT_LIMIT,
        ),
        (
            "a bare return",
            "def over(n):\n    if n @ 5:\n        return True\n    return\n",
            AT_LIMIT,
        ),
        (
            "a number comes back",
            "def over(n):\n    if n @ 5:\n        return n\n    return False\n",
            AT_LIMIT,
        ),
        (
            "a loop holds another value",
            "def over(n):\n    for step in [n]:\n        if step @ 5:\n            return step\n    return False\n",
            AT_LIMIT,
        ),
        (
            "a manager may swallow the exception",
            "def over(n):\n    with quiet():\n        if n @ 5:\n            return True\n        return False\n",
            AT_LIMIT,
        ),
        (
            "both versions agree on the inputs",
            "def over(n):\n    if n @ 5:\n        return True\n    return False\n",
            far,
        ),
    ] {
        if exposed(source, test)? {
            credited.push(case);
        }
    }
    assert_eq!(credited, Vec::<&str>::new());
    Ok(())
}

/// The old value and the new one are both true, or both false, at the input of
/// the assertion, which so passes on both versions.
#[test]
fn a_bare_assert_does_not_see_another_value_become_a_bool() -> Result<(), String> {
    let last = "def over(n):\n    if n > 90:\n        return True\n    return @\n";
    let first = "def over(n):\n    if n > 5:\n        return @\n    return False\n";
    let sole = "def over(n):\n    return @\n";
    let not_six = "from gate import over\n\n\ndef test_over():\n    assert not over(6)\n";
    let six = "from gate import over\n\n\ndef test_over():\n    assert over(6)\n";
    let six_is_true = "from gate import over\n\n\ndef test_over():\n    assert over(6) is True\n";
    let above =
        "def over(n):\n    n = n + @\n    if n > 5:\n        return True\n    return False\n";
    let mut wrong = Vec::new();
    for (source, edit, test, expected) in [
        (last, ("None", "False"), not_six, false),
        (last, ("0", "False"), not_six, false),
        (last, ("\"\"", "False"), not_six, false),
        (first, ("1", "True"), six, false),
        (first, ("n", "True"), six, false),
        (sole, ("n", "n > 0"), six, false),
        (sole, ("1", "n > 0"), six, false),
        (above, ("2", "1"), six, false),
        // The old value was a `bool` too, or of the other truth.
        (last, ("True", "False"), not_six, true),
        (last, ("None", "True"), six, true),
        (first, ("0", "True"), six, true),
        (sole, ("n > 6", "n > 5"), six, true),
        // `1 is True` is false.
        (first, ("1", "True"), six_is_true, true),
    ] {
        if exposed_after(source, edit, test)? != expected {
            wrong.push((source, edit, expected));
        }
    }
    assert_eq!(wrong, []);
    Ok(())
}
