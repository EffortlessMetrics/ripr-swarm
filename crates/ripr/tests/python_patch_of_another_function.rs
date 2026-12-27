//! #21999: a test that patches another function says nothing about the changed
//! one, and a test on the moved end of a range check notices the move.

#![cfg(feature = "lang-python")]

use ripr::app::check_workspace_with_config;
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use ripr::{CheckInput, Mode, OutputFormat, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `CHECK` is the changed line; `suffix` is run by the changed function and
/// `greet` is not.
const MODULE: &str = "def greet():\n    return \"hi\"\n\n\ndef suffix():\n    return \"th\"\n\n\ndef words(value, low=0, high=10):\n    CHECK\n        return str(value)\n    return str(value) + suffix()\n";
const PLAIN: (&str, &str) = ("if not value < 10:", "if not value <= 10:");
const RANGE: (&str, &str) = ("if not 0 <= value < 10:", "if not 0 <= value <= 10:");

/// The class and limit of the one finding for `edit` under `tests`.
fn read(module: &str, edit: (&str, &str), tests: &[&str]) -> Result<(String, String), String> {
    read_under("", module, edit, tests)
}

/// [`read`] with a `conftest.py`.
fn read_under(
    conftest: &str,
    module: &str,
    edit: (&str, &str),
    tests: &[&str],
) -> Result<(String, String), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-py-patch-of-another-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let root = &scratch.0;
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|error| error.to_string())
    };
    std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
    write("ripr.toml", "[languages]\nenabled = ['python']\n")?;
    write("conftest.py", conftest)?;
    write("demo.py", &module.replace("CHECK", edit.1))?;
    // Beside a store, a test file may import only the changed module.
    let tools = if conftest.is_empty() {
        "import pytest\nfrom unittest.mock import patch\n"
    } else {
        ""
    };
    for (index, body) in tests.iter().enumerate() {
        write(
            &format!("tests/test_{index}.py"),
            &format!("import demo\n{tools}\n\n{body}"),
        )?;
    }
    let at = module
        .lines()
        .position(|line| line.trim() == "CHECK")
        .ok_or("premise: the module has the changed line")?
        + 1;
    let indent = module
        .lines()
        .find_map(|line| line.strip_suffix("CHECK"))
        .unwrap_or_default();
    write(
        "change.diff",
        &format!(
            "diff --git a/demo.py b/demo.py\n--- a/demo.py\n+++ b/demo.py\n@@ -{at} +{at} @@\n-{indent}{}\n+{indent}{}\n",
            edit.0, edit.1
        ),
    )?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let report = check_workspace_with_config(
        CheckInput {
            root: root.clone(),
            diff_file: Some(root.join("change.diff")),
            mode: Mode::Ready,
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
        return Err(format!("premise: one finding, got {json}"));
    };
    let text = |key: &str| finding[key].as_str().unwrap_or_default().to_owned();
    Ok((text("classification"), text("static_limit_kind")))
}

fn assert_reads(
    module: &str,
    edit: (&str, &str),
    tests: &[&str],
    class: &str,
    limit: &str,
) -> Result<(), String> {
    let found = read(module, edit, tests)?;
    if found == (class.to_owned(), limit.to_owned()) {
        Ok(())
    } else {
        Err(format!(
            "expected {class} {limit:?}, got {found:?} for {edit:?} {tests:#?}"
        ))
    }
}

const ON_THE_END: &str = "def test_words():\n    assert demo.words(10) == \"10\"\n";

#[test]
fn a_test_that_patches_another_function_still_checks_the_changed_one() -> Result<(), String> {
    for patch in [
        "monkeypatch.setattr(demo, \"greet\", lambda: \"yo\")",
        "monkeypatch.setattr(\"demo.greet\", lambda: \"yo\")",
        "patch.object(demo, \"greet\", return_value=\"yo\").start()",
        "patch(\"demo.greet\", return_value=\"yo\").start()",
    ] {
        let on = format!(
            "def test_greet(monkeypatch):\n    {patch}\n    assert demo.words(10) == \"10\"\n"
        );
        let off = on.replace("words(10) == \"10\"", "words(1) == \"1th\"");
        for edit in [PLAIN, RANGE] {
            assert_reads(MODULE, edit, &[&on], "exposed", "")?;
            // It is read like any other test, so an input off the boundary
            // is a gap and no longer an analysis limit.
            assert_reads(MODULE, edit, &[&off], "weakly_exposed", "")?;
            assert_reads(MODULE, edit, &[ON_THE_END, &off], "exposed", "")?;
        }
    }
    Ok(())
}

#[test]
fn a_test_that_patches_what_the_changed_function_runs_is_not_credited() -> Result<(), String> {
    for name in ["words", "suffix", "str"] {
        for patch in [
            format!("monkeypatch.setattr(demo, \"{name}\", lambda *a: \"10\", raising=False)"),
            format!("monkeypatch.setattr(\"demo.{name}\", lambda *a: \"10\", raising=False)"),
            format!("patch.object(demo, \"{name}\", lambda *a: \"10\", create=True).start()"),
            format!("patch(\"demo.{name}\", lambda *a: \"10\", create=True).start()"),
        ] {
            let test = format!(
                "def test_words(monkeypatch):\n    {patch}\n    assert demo.words(10) == \"10\"\n"
            );
            for edit in [PLAIN, RANGE] {
                let (class, _) = read(MODULE, edit, &[&test])?;
                if class == "exposed" {
                    return Err(format!("credited {edit:?} for {test}"));
                }
            }
        }
    }
    Ok(())
}

#[test]
fn only_a_call_on_the_moved_end_notices_a_moved_range() -> Result<(), String> {
    let test = |call: &str, result: &str| {
        format!("def test_words():\n    assert demo.words({call}) == \"{result}\"\n")
    };
    for (edit, call, result, class) in [
        (RANGE, "10", "10", "exposed"),
        (RANGE, "9", "9th", "weakly_exposed"),
        (RANGE, "11", "11", "weakly_exposed"),
        (RANGE, "0", "0th", "weakly_exposed"),
        (
            ("if not 0 <= value < 10:", "if not 0 < value < 10:"),
            "0",
            "0th",
            "exposed",
        ),
        (
            ("if not 0 <= value < 10:", "if not 0 < value < 10:"),
            "10",
            "10",
            "weakly_exposed",
        ),
        (
            (
                "if not low <= value < high:",
                "if not low <= value <= high:",
            ),
            "10",
            "10",
            "exposed",
        ),
        (
            (
                "if not low <= value < high:",
                "if not low <= value <= high:",
            ),
            "4, high=4",
            "4",
            "exposed",
        ),
        // On the moved end, but the other end already decided.
        (
            (
                "if not low <= value < high:",
                "if not low <= value <= high:",
            ),
            "10, 11",
            "10",
            "weakly_exposed",
        ),
        (
            (
                "if not 0 <= value and value < 10:",
                "if not 0 <= value and value <= 10:",
            ),
            "10",
            "10th",
            "weakly_exposed",
        ),
        (
            (
                "if 0 <= value and value < 10:",
                "if 0 <= value and value <= 10:",
            ),
            "10",
            "10th",
            "exposed",
        ),
        (
            (
                "if 0 <= value or value < 10:",
                "if 0 <= value or value <= 10:",
            ),
            "10",
            "10",
            "weakly_exposed",
        ),
    ] {
        assert_reads(MODULE, edit, &[&test(call, result)], class, "")?;
    }
    // A comment on the line changes nothing. `None < None` raises on both
    // versions, so its handler answers alike; equal strings do not.
    let commented = (
        "if not 0 <= value < 10:  # the range",
        "if not 0 <= value <= 10:  # the range",
    );
    assert_reads(MODULE, commented, &[&test("10", "10")], "exposed", "")?;
    let handled = "def words(value, low=None, high=None):\n    try:\n        CHECK\n            return \"in\"\n    except TypeError:\n        return \"none\"\n    return \"out\"\n";
    let edit = (
        "if 0 <= value and low < high:",
        "if 0 <= value and low <= high:",
    );
    for (call, result, class) in [
        ("10", "none", "weakly_exposed"),
        ("10, 'a', 'a'", "in", "exposed"),
    ] {
        assert_reads(handled, edit, &[&test(call, result)], class, "")?;
    }
    Ok(())
}

/// One line of a longer condition does not decide it, an `elif (` stays an
/// `elif`, and text in a string is no condition: both versions agree.
#[test]
fn only_a_line_that_is_the_whole_condition_is_read() -> Result<(), String> {
    let multi = |keyword: &str, rest: &str| {
        format!(
            "def words(value, force=False):\n    if value == 10 and not force:\n        return \"ten\"\n    {keyword} (\n        CHECK\n        {rest}\n    ):\n        return \"in\"\n    return \"out\"\n"
        )
    };
    let edit = ("0 <= value < 10", "0 <= value <= 10");
    let twin = "\n\ndef other(value):\n    if 0 <= value <= 10:\n        return 1\n    return 2\n";
    let text = "def words(value):\n    text = '''\n    CHECK\n    '''\n    return str(text.count(\"if\"))\n";
    for (module, edit, call, result, class) in [
        (multi("if", ""), edit, "10, True", "in", "exposed"),
        (
            multi("if", "or force"),
            edit,
            "10, True",
            "in",
            "weakly_exposed",
        ),
        // The same condition elsewhere in the file does not stand in for it.
        (
            multi("if", "or force") + twin,
            edit,
            "10, True",
            "in",
            "weakly_exposed",
        ),
        // What is around the ternary drops the difference.
        (
            "def words(value):\n    return min(\n        CHECK,\n        \"3\",\n    )\n"
                .to_owned(),
            (
                "'5' if 0 <= value < 10 else '9'",
                "'5' if 0 <= value <= 10 else '9'",
            ),
            "10",
            "3",
            "weakly_exposed",
        ),
        (multi("if not", ""), edit, "10, True", "out", "exposed"),
        (multi("elif", ""), edit, "10", "ten", "weakly_exposed"),
        (
            text.to_owned(),
            ("if 0 <= value < 10:", "if 0 <= value <= 10:"),
            "10",
            "1",
            "weakly_exposed",
        ),
        (
            "def words(value):\n    CHECK\n".to_owned(),
            (
                r"return 'it\'s #1' if 0 <= value < 10 else 'b'",
                r"return 'it\'s #1' if 0 <= value <= 10 else 'b'",
            ),
            "10",
            "it's #1",
            "exposed",
        ),
    ] {
        let test = format!("def test_words():\n    assert demo.words({call}) == \"{result}\"\n");
        assert_reads(&module, edit, &[&test], class, "")?;
    }
    Ok(())
}

/// An earlier branch answers the call, so both versions agree.
#[test]
fn an_elif_range_is_not_credited() -> Result<(), String> {
    let module = MODULE.replace(
        "    CHECK\n",
        "    if value > 9:\n        return \"big\"\n    CHECK\n",
    );
    let test = "def test_words():\n    assert demo.words(10) == \"big\"\n";
    let edit = ("elif 0 <= value < 10:", "elif 0 <= value <= 10:");
    assert_reads(&module, edit, &[test], "weakly_exposed", "")
}

#[test]
fn a_converted_argument_keeps_its_place_and_any_other_rebinding_does_not() -> Result<(), String> {
    let module = |step: &str| MODULE.replace("    CHECK\n", &format!("{step}    CHECK\n"));
    let converted =
        "    try:\n        value = int(value)\n    except ValueError:\n        return \"\"\n";
    assert_reads(&module(converted), RANGE, &[ON_THE_END], "exposed", "")?;
    // A text or a fraction is not known to be 10 at the comparison.
    for call in ["\"10\"", "10.5"] {
        let test = format!("def test_words():\n    assert demo.words({call}) == \"10\"\n");
        assert_reads(&module(converted), RANGE, &[&test], "weakly_exposed", "")?;
    }
    for step in [
        "    value = value - 1\n",
        "    value -= 1\n",
        "    value = int(value) - 1\n",
    ] {
        assert_reads(&module(step), RANGE, &[ON_THE_END], "weakly_exposed", "")?;
    }
    Ok(())
}

/// `float(9007199254740993)` is 9007199254740992, so the end is not met.
#[test]
fn an_integer_a_float_cannot_hold_is_not_on_the_end() -> Result<(), String> {
    let module = MODULE.replace("    CHECK\n", "    value = float(value)\n    CHECK\n");
    for (end, class) in [
        ("9007199254740992", "exposed"),
        ("9007199254740993", "weakly_exposed"),
    ] {
        let edit = (
            format!("if not 0 <= value < {end}:"),
            format!("if not 0 <= value <= {end}:"),
        );
        let test = format!("def test_words():\n    assert demo.words({end}) == \"9e15\"\n");
        assert_reads(&module, (&edit.0, &edit.1), &[&test], class, "")?;
    }
    Ok(())
}

/// `1e23` is not the integer `10**23`, and `int` may not be the builtin.
#[test]
fn an_end_or_a_conversion_that_only_looks_right_is_not_credited() -> Result<(), String> {
    let far = "def test_words():\n    assert demo.words(100000000000000000000000) == \"1e23\"\n";
    let edit = ("if not 0 <= value < 1e23:", "if not 0 <= value <= 1e23:");
    assert_reads(MODULE, edit, &[far], "weakly_exposed", "")?;
    let near = ("if not 0 <= value < 10.0:", "if not 0 <= value <= 10.0:");
    assert_reads(MODULE, near, &[ON_THE_END], "exposed", "")?;
    for step in [
        "    int: object = bool\n    value = int(value)\n",
        "    int, other = bool, 1\n    value = int(value)\n",
    ] {
        let module = MODULE.replace("    CHECK\n", &format!("{step}    CHECK\n"));
        assert_reads(&module, RANGE, &[ON_THE_END], "weakly_exposed", "")?;
    }
    for (top, class) in [
        ("int: object = bool", "weakly_exposed"),
        ("from helpers import *", "weakly_exposed"),
        ("from math import *", "exposed"),
        ("class Point:\n    float: float = 0.0", "exposed"),
    ] {
        let step = "    value = int(value)\n    CHECK\n";
        let module = format!("{top}\n\n\n{}", MODULE.replace("    CHECK\n", step));
        assert_reads(&module, RANGE, &[ON_THE_END], class, "")?;
    }
    Ok(())
}

/// #22047 review: the replaced `sqlite3.connect` answers what the edit now
/// writes, so both versions pass.
#[test]
fn a_store_that_hides_what_the_old_version_called_keeps_the_limit() -> Result<(), String> {
    let conftest = "import sqlite3\n\nsqlite3.connect = lambda *args: \"th\"\n";
    let module = "def words(value):\n    CHECK\n";
    let test = "def test_words():\n    assert demo.words(10) == \"th\"\n";
    for (old, class, limit) in [
        ("return \"ht\"", "exposed", ""),
        (
            "import sqlite3; return sqlite3.connect(value)",
            "static_unknown",
            "mocked_module",
        ),
    ] {
        let found = read_under(conftest, module, (old, "return \"th\""), &[test])?;
        assert_eq!(found, (class.to_owned(), limit.to_owned()), "{old}");
    }
    // The same through an import that only the hook makes.
    let module = "def suffix():\n    return \"xx\"\n\n\ndef other():\n    return \"xx\"\n\n\ndef words(value):\n    CHECK\n";
    for (name, class, limit) in [
        ("other", "exposed", ""),
        ("suffix", "static_unknown", "mocked_module"),
    ] {
        let conftest = format!(
            "def pytest_configure(config):\n    import demo\n    demo.{name} = lambda: \"th\"\n"
        );
        let edit = ("return suffix()", "return \"th\"");
        let found = read_under(&conftest, module, edit, &[test])?;
        assert_eq!(found, (class.to_owned(), limit.to_owned()), "{name}");
    }
    // The old version had no such function, so nothing of it is hidden.
    let conftest = "def pytest_configure(config):\n    import demo\n    demo.other = str\n";
    let edit = (
        "def word(value): return \"th\"",
        "def words(value): return \"th\"",
    );
    let module = "def other():\n    return 1\n\n\nCHECK\n";
    let found = read_under(conftest, module, edit, &[test])?;
    assert_eq!(found, ("exposed".to_owned(), String::new()));
    // It imported one, which may read what the hook replaces.
    let edit = ("from legacy import words", edit.1);
    let found = read_under(conftest, module, edit, &[test])?;
    assert_eq!(
        found,
        ("static_unknown".to_owned(), "mocked_module".to_owned())
    );
    Ok(())
}

/// #22047 review: the changed function never reads the patched name, but the
/// test's own check does, so both versions pass.
#[test]
fn a_check_that_reads_the_patched_name_is_not_credited() -> Result<(), String> {
    let module = MODULE.replace(
        "def suffix",
        "NAME = \"hi\"\n\n\ndef show():\n    return NAME\n\n\ndef suffix",
    );
    for body in [
        "    with patch(\"demo.greet\", return_value=demo.words(10)):\n        assert demo.words(10) == demo.greet()\n",
        "    with patch(\"demo.greet\", side_effect=lambda: demo.words(10)):\n        assert demo.words(10) == demo.greet()\n",
        "    monkeypatch.setattr(demo, \"NAME\", demo.words(10))\n    assert demo.words(10) == demo.NAME\n",
        "    got = demo.words(10)\n    monkeypatch.setattr(demo, \"NAME\", got)\n    assert got == demo.show()\n",
        "    with patch(\"demo.greet\", return_value=\"x\"):\n        if demo.greet() == \"hi\":\n            assert demo.words(10) == \"1\"\n",
        "    monkeypatch.setattr(demo, \"NAME\", \"\")\n    need()\n    assert demo.words(10) == \"1\"\n",
        "    with patch(\"demo.NAME\", \"\"), patch(\"demo.greet\", new=need()):\n        assert demo.words(10) == \"1\"\n",
        "    with patch(\"demo.NAME\", ANY) as seen:\n        assert demo.words(10) == seen\n",
    ] {
        let test = format!(
            "from unittest.mock import ANY\n\n\ndef need():\n    if not demo.show():\n        pytest.skip(\"down\")\n\n\ndef test_words(monkeypatch):\n{body}"
        );
        for edit in [PLAIN, RANGE] {
            assert_reads(&module, edit, &[&test], "static_unknown", "mocked_module")?;
        }
    }
    Ok(())
}

/// The patched handler type catches what the edit makes the function raise,
/// so both versions pass.
#[test]
fn a_patched_except_type_is_not_credited() -> Result<(), String> {
    let module = "def words(value):\n    try:\n    CHECK\n            raise ValueError(\"big\")\n        return \"small\"\n    except KeyError:\n        return \"small\"\n";
    let test = |name: &str| {
        format!(
            "def test_words(monkeypatch):\n    monkeypatch.setattr(demo, \"{name}\", ValueError, raising=False)\n    assert demo.words(10) == \"small\"\n"
        )
    };
    let edit = ("    if value > 10:", "    if value >= 10:");
    assert_reads(module, edit, &[&test("other")], "exposed", "")?;
    let limited = |module: &str, name: &str| {
        assert_reads(
            module,
            edit,
            &[&test(name)],
            "static_unknown",
            "mocked_module",
        )
    };
    limited(module, "KeyError")?;
    let named = format!(
        "BAD = KeyError\n\n\n{}",
        module.replace("except KeyError", "except BAD")
    );
    limited(&named, "BAD")
}

/// The old line ran the patched function, which answers here what the new line
/// answers: both versions pass.
#[test]
fn a_patch_that_hides_the_edit_is_not_credited() -> Result<(), String> {
    let module = "def suffix():\n    return \"st\"\n\n\ndef words(value):\n    if value:\n    CHECK\n    return \"\"\n";
    let edit = ("    return suffix()", "    return \"th\"");
    let test = |name: &str| {
        format!(
            "def test_words(monkeypatch):\n    monkeypatch.setattr(demo, \"{name}\", lambda: \"th\", raising=False)\n    assert demo.words(1) == \"th\"\n"
        )
    };
    assert_reads(module, edit, &[&test("other")], "exposed", "")?;
    assert_reads(
        module,
        edit,
        &[&test("suffix")],
        "static_unknown",
        "mocked_module",
    )
}
