//! Public-API cases for an `if` a change inserts with its whole body, whose
//! comparison is strict (#21929).
//!
//! `if v < 0: return 0` does not run for `v == 0`, so a test at the boundary
//! passes on both versions. The finding asks for an input that enters the arm
//! and only a call with one clears it. Each `exposed` row's test passes on the
//! new file and stops passing on the old one; each `weakly_exposed` row's test
//! passes on both, unless the row says otherwise. Some rows use names the file
//! does not define (`LOCK`, `check`); they are read, not run.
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
            "ripr-python-inserted-guard-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // The guard owns only a directory this call created, and owns it
        // before anything is written inside.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        std::fs::create_dir(scratch.0.join("tests")).map_err(|error| error.to_string())?;
        Ok(scratch)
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

/// One hunk that turns `before` into `after`.
fn diff(before: &str, after: &str) -> String {
    let (old, new): (Vec<&str>, Vec<&str>) = (before.lines().collect(), after.lines().collect());
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let room = old.len().min(new.len()) - head;
    let tail = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    let lines = |sign: &str, part: &[&str]| -> String {
        part.iter().map(|line| format!("{sign}{line}\n")).collect()
    };
    let context = lines(" ", &old[..head]);
    let removed = lines("-", &old[head..old.len() - tail]);
    let added = lines("+", &new[head..new.len() - tail]);
    format!(
        "diff --git a/guard.py b/guard.py\n--- a/guard.py\n+++ b/guard.py\n@@ -1,{} +1,{} @@\n{context}{removed}{added}",
        old.len() - tail,
        new.len() - tail,
    )
}

/// The first predicate finding for the edit `before` -> `after`, with `tests` as the
/// body of one test function.
fn finding(before: &str, after: &str, tests: &str) -> Result<Value, String> {
    let scratch = Scratch::create()?;
    scratch.write("guard.py", after)?;
    scratch.write("tests/__init__.py", "")?;
    let body: String = tests.lines().map(|line| format!("    {line}\n")).collect();
    scratch.write(
        "tests/test_guard.py",
        &format!("import pytest\nfrom guard import pick\n\n\ndef test_pick():\n{body}"),
    )?;
    scratch.write("change.diff", &diff(before, after))?;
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
    // The inserted header is the first changed line; its body may test too.
    findings
        .iter()
        .filter(|finding| finding["probe"]["family"] == "predicate")
        .min_by_key(|finding| finding["probe"]["line"].as_u64())
        .cloned()
        .ok_or_else(|| format!("expected a predicate finding: {json}"))
}

/// The class, and the input the finding asks for (empty when it names none).
fn read(finding: &Value) -> (&str, &str) {
    (
        finding["classification"].as_str().unwrap_or(""),
        finding["activation"]["missing_discriminators"][0]["value"]
            .as_str()
            .unwrap_or(""),
    )
}

/// `pick(parameters)` without and with `guard` above its last line.
struct Edit<'a> {
    parameters: &'a str,
    setup: &'a str,
    guard: &'a str,
    rest: &'a str,
}

const PLAIN: Edit<'static> = Edit {
    parameters: "count",
    setup: "",
    guard: "if count < 0:\n    return 0",
    rest: "return count * 2",
};

impl Edit<'_> {
    fn finding(&self, tests: &str) -> Result<Value, String> {
        let file = |parts: &[&str]| {
            let body: String = parts
                .iter()
                .flat_map(|part| part.lines())
                .map(|line| format!("    {line}\n"))
                .collect();
            format!(
                "import logging\n\nlogger = logging.getLogger(__name__)\nLIMIT = 100\nTABLE = {{}}\n\n\ndef pick({}):\n{body}",
                self.parameters
            )
        };
        finding(
            &file(&[self.setup, self.rest]),
            &file(&[self.setup, self.guard, self.rest]),
            tests,
        )
    }

    fn reads(&self, name: &str, tests: &str, expected: (&str, &str)) -> Result<(), String> {
        let found = self.finding(tests)?;
        assert_eq!(read(&found), expected, "{name}: {}", found["missing"]);
        Ok(())
    }
}

const RAISES: &str = "with pytest.raises(ValueError, match=\"negative\"):\n    pick(-1)";

/// `PLAIN` with another guard.
fn plain(guard: &str) -> Edit<'_> {
    Edit { guard, ..PLAIN }
}

const EXPOSED: (&str, &str) = ("exposed", "");

fn weak(asked: &str) -> (&str, &str) {
    ("weakly_exposed", asked)
}

#[test]
fn the_boundary_of_a_strict_inserted_guard_neither_clears_nor_is_asked_for() -> Result<(), String> {
    let low = (["50", "0"], ["-1", "-7"]);
    let high = (["50", "100"], ["101", "900"]);
    for (guard, asked, (blind, entering)) in [
        ("if count < 0:", "count == -1", low),
        ("if count > 100:", "count == 101", high),
        ("if 0 > count:", "count == -1", low),
        (
            "if count > 1.5:",
            "count == 2",
            (["1", "1.5"], ["2", "1.75"]),
        ),
        ("if count > LIMIT:", "count == 101", high),
    ] {
        let text = format!("{guard}\n    return 7");
        let edit = plain(&text);
        for input in blind {
            edit.reads(
                guard,
                &format!("assert pick({input}) == {input} * 2"),
                weak(asked),
            )?;
        }
        for input in entering {
            edit.reads(guard, &format!("assert pick({input}) == 7"), EXPOSED)?;
        }
    }
    Ok(())
}

#[test]
fn an_inclusive_or_moved_or_wrapping_guard_keeps_the_boundary() -> Result<(), String> {
    let inclusive = plain("if count <= 0:\n    return 7");
    inclusive.reads("away", "assert pick(50) == 100", weak("count == 0"))?;
    inclusive.reads("at", "assert pick(0) == 7", EXPOSED)?;
    // `not (count < 0)` holds at the boundary.
    let negated = plain("if not (count < 0):\n    return 7");
    negated.reads("negated", "assert pick(0) == 7", EXPOSED)?;
    // The old code ran for every input; at the boundary the new one skips it.
    let old = "def pick(count):\n    out = [count]\n    out.append(9)\n    return out\n";
    let new = "def pick(count):\n    out = [count]\n    if count > 0:\n        out.append(9)\n    return out\n";
    let at = finding(old, new, "assert pick(0) == [0]")?;
    assert_eq!(read(&at), EXPOSED);
    let past = finding(old, new, "assert pick(3) == [3, 9]")?;
    assert_eq!(read(&past), weak("count == 0"));
    // An `else` that is new too runs for the boundary value.
    let both = finding(
        "def pick(count):\n    return count * 2\n",
        "def pick(count):\n    if count < 0:\n        return 0\n    else:\n        return count * 2 + 1\n",
        "assert pick(0) == 1",
    )?;
    assert_eq!(read(&both), EXPOSED);
    Ok(())
}

#[test]
fn an_inserted_elif_is_read_like_an_if() -> Result<(), String> {
    let old = "def pick(count):\n    if count == 5:\n        return 1\n    else:\n        return count * 2\n";
    let new = "def pick(count):\n    if count == 5:\n        return 1\n    elif count < 0:\n        return 7\n    else:\n        return count * 2\n";
    for (tests, expected) in [
        ("assert pick(0) == 0", weak("count == -1")),
        ("assert pick(3) == 6", weak("count == -1")),
        ("assert pick(-1) == 7", EXPOSED),
    ] {
        assert_eq!(read(&finding(old, new, tests)?), expected, "{tests}");
    }
    Ok(())
}

#[test]
fn a_call_an_earlier_branch_takes_is_no_witness() -> Result<(), String> {
    let edit = Edit {
        parameters: "flag, count",
        setup: "if flag:\n    return 1",
        ..PLAIN
    };
    edit.reads("taken", "assert pick(True, -1) == 1", weak("count < 0"))?;
    edit.reads("passed", "assert pick(False, -1) == 0", EXPOSED)?;
    edit.reads("away", "assert pick(False, 3) == 6", weak("count == -1"))?;
    // The nearest value is one an earlier branch returns for.
    let edit = Edit {
        setup: "if count == 9:\n    return 1",
        guard: "if count < 10:\n    return 7",
        ..PLAIN
    };
    edit.reads("taken", "assert pick(50) == 100", weak("count == 8"))
}

#[test]
fn the_rest_of_the_condition_must_hold_too() -> Result<(), String> {
    let edit = Edit {
        parameters: "count, flag",
        guard: "if count < 0 and flag:\n    return 0",
        ..PLAIN
    };
    let whole = weak("count < 0 and flag");
    edit.reads("off", "assert pick(-1, False) == -2", whole)?;
    edit.reads("on", "assert pick(-1, True) == 0", EXPOSED)?;
    edit.reads("away", "assert pick(3, True) == 6", weak("count == -1"))
}

#[test]
fn two_compared_parameters_are_asked_for_by_the_condition() -> Result<(), String> {
    let edit = Edit {
        parameters: "count, floor",
        guard: "if count < floor:\n    return 7",
        ..PLAIN
    };
    edit.reads("equal", "assert pick(3, 3) == 6", weak("count < floor"))?;
    edit.reads("above", "assert pick(4, 3) == 8", weak("count < floor"))?;
    edit.reads("below", "assert pick(2, 3) == 7", EXPOSED)
}

#[test]
fn an_entered_arm_the_result_does_not_show_earns_no_credit() -> Result<(), String> {
    for (name, guard) in [
        ("log", "if count < 0:\n    logger.warning(\"negative\")"),
        ("an unread local", "if count < 0:\n    seen = True"),
        (
            "an assertion",
            "if count < 0:\n    assert count > -5, \"low\"",
        ),
        ("a module table", "if count < 0:\n    TABLE[\"n\"] = 7"),
    ] {
        let edit = plain(guard);
        edit.reads(name, "assert pick(-1) == -2", weak(""))?;
    }
    let nested = Edit {
        parameters: "count, strict",
        guard: "if count < 0:\n    if strict:\n        raise ValueError(\"negative\")",
        ..PLAIN
    };
    nested.reads("a nested raise", "assert pick(-1, False) == -2", weak(""))?;
    // A changed parameter, a grown local and an exception all show.
    let clamp = plain("if count < 0:\n    count = 7");
    clamp.reads("a changed parameter", "assert pick(-1) == 14", EXPOSED)?;
    let grown = Edit {
        setup: "out = [count]",
        guard: "if count < 0:\n    out.append(9)",
        rest: "return out",
        ..PLAIN
    };
    grown.reads("a grown local", "assert pick(-1) == [-1, 9]", EXPOSED)?;
    let raises = plain("if count < 0:\n    raise ValueError(\"negative\")");
    raises.reads("an exception", RAISES, EXPOSED)?;
    let asserts = plain("if count < 0:\n    assert count > -5, \"negative\"");
    let raised = "with pytest.raises(AssertionError, match=\"negative\"):\n    pick(-9)";
    asserts.reads("an assertion", raised, EXPOSED)?;
    let holds = "pytest.raises(TypeError, pick, None)\nassert pick(-1) == -2";
    asserts.reads("below a one-line check", holds, weak(""))
}

#[test]
fn an_input_both_versions_answer_alike_is_neither_asked_for_nor_credited() -> Result<(), String> {
    // `pick(0)` is 0 with and without the guard.
    let edit = plain("if count < 1:\n    return 0");
    edit.reads("away", "assert pick(5) == 10", weak("count == -1"))?;
    edit.reads("alike", "assert pick(0) == 0", weak("count == -1"))?;
    edit.reads("different", "assert pick(-1) == 0", EXPOSED)?;
    // Clamping to -1 changes nothing for -1.
    let clamp = plain("if count < 0:\n    count = -1");
    clamp.reads("alike", "assert pick(-1) == -2", weak("count == -2"))?;
    clamp.reads("clamped", "assert pick(-5) == -2", EXPOSED)
}

#[test]
fn a_length_guard_needs_only_a_length_that_enters_it() -> Result<(), String> {
    let edit = Edit {
        parameters: "items",
        guard: "if len(items) > 3:\n    return 7",
        rest: "return len(items)",
        ..PLAIN
    };
    let asked = weak("len(items) == 4");
    edit.reads("bound", "assert pick([1, 2, 3]) == 3", asked)?;
    edit.reads("below", "assert pick([1]) == 1", asked)?;
    edit.reads("above", "assert pick([1, 2, 3, 4]) == 7", EXPOSED)
}

/// No strong assertion was read, so the ask comes from the guard alone.
#[test]
fn a_weak_assertion_is_asked_for_an_entering_input_too() -> Result<(), String> {
    PLAIN.reads("weak", "assert pick(3)", weak("count == -1"))
}

#[test]
fn only_the_call_an_assertion_reads_can_enter_the_arm() -> Result<(), String> {
    let asked = weak("count == -1");
    PLAIN.reads("unread", "pick(-1)\nassert pick(3) == 6", asked)?;
    let loose = PLAIN.finding("assert pick(-1) is not None\nassert pick(3) == 6")?;
    assert_eq!(read(&loose).0, "weakly_exposed", "{}", loose["missing"]);
    Ok(())
}

/// Old code that already chose by the value is not a new guard: its boundary
/// tells `>=` from `>`, and a value past it does not.
#[test]
fn a_guard_that_replaces_old_code_keeps_the_boundary() -> Result<(), String> {
    let rows = [
        (
            "a conditional expression",
            "def pick(count):\n    rate = 5 if count >= 100 else 0\n    return count + rate\n",
            "def pick(count):\n    rate = 0\n    if count > 100:\n        rate = 5\n    return count + rate\n",
            "assert pick(101) == 106",
            "assert pick(100) == 100",
        ),
        (
            "below a new comment",
            "def pick(count):\n    return count * 2 if count >= 10 else 0\n",
            "def pick(count):\n    # Large orders only.\n    if count > 10:\n        return count * 2\n    return 0\n",
            "assert pick(11) == 22",
            "assert pick(10) == 0",
        ),
        (
            "a moved guard",
            "def pick(count):\n    size = 1\n    if count <= 0:\n        return 7\n    return size\n",
            "def pick(count):\n    if count < 0:\n        return 3 + 4\n    size = 1\n    return size\n",
            "assert pick(-1) == 7",
            "assert pick(0) == 1",
        ),
    ];
    for (name, before, after, past, boundary) in rows {
        for (tests, class) in [(past, "weakly_exposed"), (boundary, "exposed")] {
            let found = finding(before, after, tests)?;
            assert_eq!(read(&found).0, class, "{name}: {}", found["missing"]);
        }
    }
    Ok(())
}

#[test]
fn a_guard_in_a_with_or_try_block_or_a_new_chain_is_read() -> Result<(), String> {
    let rows = [
        (
            "with",
            "def pick(count):\n    with LOCK:\n        return count * 2\n",
            "def pick(count):\n    with LOCK:\n        if count < 0:\n            return 7\n        return count * 2\n",
        ),
        (
            "try",
            "def pick(count):\n    try:\n        return count * 2\n    except TypeError:\n        return 1\n",
            "def pick(count):\n    try:\n        if count < 0:\n            return 7\n        return count * 2\n    except TypeError:\n        return 1\n",
        ),
        (
            "chain",
            "def pick(count):\n    return count * 2\n",
            "def pick(count):\n    if count < 0:\n        return 7\n    elif count > 100:\n        return 8\n    return count * 2\n",
        ),
    ];
    for (name, before, after) in rows {
        let (bound, past) = ("assert pick(0) == 0", "assert pick(-1) == 7");
        for (tests, expected) in [(bound, weak("count == -1")), (past, EXPOSED)] {
            let found = finding(before, after, tests)?;
            assert_eq!(read(&found), expected, "{name}: {}", found["missing"]);
        }
    }
    Ok(())
}

/// There was no old code for the boundary to run.
#[test]
fn a_guard_in_a_new_function_keeps_the_boundary() -> Result<(), String> {
    let after = "SIZE = 1\n\n\ndef pick(count):\n    if count < 0:\n        return 7\n    return count * 2\n";
    let found = finding("SIZE = 1\n", after, "assert pick(3) == 6")?;
    assert_eq!(read(&found), weak("count == 0"), "{}", found["missing"]);
    Ok(())
}

#[test]
fn a_check_that_only_raises_is_passed_by_a_call_that_returns() -> Result<(), String> {
    for setup in [
        "if not isinstance(count, int):\n    raise TypeError(\"type\")",
        "assert isinstance(count, int)",
    ] {
        let edit = Edit { setup, ..PLAIN };
        edit.reads(setup, "assert pick(-1) == 0", EXPOSED)?;
    }
    let leaves = Edit {
        setup: "if count in SEEN:\n    return 0",
        ..PLAIN
    };
    leaves.reads("an unread return", "assert pick(-1) == 0", weak(""))?;
    // The message the test expects is the inserted one, so nothing earlier
    // raised.
    for (name, setup, wanted) in [
        ("the inserted message", "size = int(count)", EXPOSED),
        ("an earlier message", "check(count, \"negative\")", weak("")),
    ] {
        let edit = Edit {
            setup,
            guard: "if count < 0:\n    raise ValueError(\"negative\")",
            ..PLAIN
        };
        edit.reads(name, RAISES, wanted)?;
    }
    Ok(())
}

#[test]
fn the_asked_value_satisfies_the_whole_condition() -> Result<(), String> {
    let excluded = plain("if count < 0 and count != -1:\n    return 0");
    excluded.reads("not -1", "assert pick(3) == 6", weak("count == -2"))?;
    let unread = plain("if count > 10 and count % 2 == 0:\n    return 0");
    let whole = weak("count > 10 and count % 2 == 0");
    unread.reads("a part not read", "assert pick(3) == 6", whole)?;
    // Without a strong assertion the ask comes from the guard alone, and
    // `pick(0)` is 0 with and without it.
    let alike = plain("if count < 1:\n    return 0");
    alike.reads("no strong assertion", "assert pick(3)", weak("count == -1"))
}

#[test]
fn a_stored_attribute_shows_in_a_test_that_asserts_on_it() -> Result<(), String> {
    let old = "class Box:\n    low = False\n\n\ndef pick(box, count):\n    return count * 2\n";
    let new = "class Box:\n    low = False\n\n\ndef pick(box, count):\n    if count < 0:\n        box.low = True\n    return count * 2\n";
    for (tests, expected) in [
        (
            "box = Box()\nassert pick(box, -1) == -2\nassert box.low is True",
            EXPOSED,
        ),
        (
            "box = Box()\nassert box.low is False\nassert pick(box, -1) == -2",
            weak(""),
        ),
        (
            "box = Box()\nbox.low = 1\nassert pick(box, -1) == -2",
            weak(""),
        ),
    ] {
        let tests = format!("from guard import Box\n{tests}");
        assert_eq!(read(&finding(old, new, &tests)?), expected, "{tests}");
    }
    Ok(())
}

#[test]
fn a_length_guard_that_returns_the_old_value_earns_no_credit() -> Result<(), String> {
    let edit = Edit {
        parameters: "items",
        guard: "if len(items) < 1:\n    return \"\"",
        rest: "return items",
        ..PLAIN
    };
    edit.reads("alike", "assert pick(\"\") == \"\"", weak(""))?;
    let differs = Edit {
        guard: "if len(items) < 1:\n    return \"none\"",
        ..edit
    };
    differs.reads("different", "assert pick(\"\") == \"none\"", EXPOSED)
}

/// Neither a call that mentions the parameter before a comma nor a comment the
/// guard replaces changes what the guard compares.
#[test]
fn a_mention_or_a_removed_comment_above_the_guard_changes_nothing() -> Result<(), String> {
    let mention = Edit {
        setup: "size = round(count, 2)",
        ..PLAIN
    };
    mention.reads("a mention", "assert pick(0) == 0", weak("count == -1"))?;
    mention.reads("a mention, past", "assert pick(-1) == 0", EXPOSED)?;
    let old = "def pick(count):\n    # todo: validate\n    return count * 2\n";
    let new = "def pick(count):\n    if count < 0:\n        return 7\n    return count * 2\n";
    for (tests, expected) in [
        ("assert pick(0) == 0", weak("count == -1")),
        ("assert pick(-1) == 7", EXPOSED),
    ] {
        assert_eq!(read(&finding(old, new, tests)?), expected, "{tests}");
    }
    Ok(())
}

/// A body line that repeats a removed one is old code moved under the guard.
#[test]
fn a_guard_over_moved_code_keeps_the_boundary() -> Result<(), String> {
    let old = "def pick(count):\n    out = [count]\n    out.append(9)\n    out.append(8)\n    return out\n";
    let new = "def pick(count):\n    out = [count]\n    out.append(8)\n    if count > 0:\n        out.append(9)\n    return out\n";
    let past = finding(old, new, "assert pick(3) == [3, 8, 9]")?;
    assert_eq!(read(&past), weak("count == 0"), "{}", past["missing"]);
    Ok(())
}

/// The call's argument is not what the guard compares.
#[test]
fn an_operand_rebound_above_the_guard_is_not_the_argument() -> Result<(), String> {
    for setup in [
        "size = round(count := count + 5)",
        "assert (count := count + 5) is not None",
        "sizes = [(count := item + 5) for item in [count]]",
        "(\n    count,\n    size,\n) = count + 5, 1",
        "for (\n    count\n) in [count + 5]:\n    pass",
        "match [count + 5]:\n    case [count, *_]:\n        pass",
    ] {
        let edit = Edit { setup, ..PLAIN };
        let found = edit.finding("assert pick(-1) == 8")?;
        assert_ne!(read(&found).1, "count == -1", "{setup}: {found}");
        let limited = found["activation"].to_string().contains("unresolved")
            || found.to_string().contains("boundary_activation");
        assert!(
            read(&found).0 == "weakly_exposed" || limited,
            "{setup}: {found}"
        );
    }
    Ok(())
}

#[test]
fn a_length_guard_nothing_shows_names_no_length() -> Result<(), String> {
    let logs = Edit {
        parameters: "items",
        guard: "if len(items) > 3:\n    print('many')",
        rest: "return 'big'",
        ..PLAIN
    };
    logs.reads("one test", "assert pick([1, 2, 3]) == 'big'", weak(""))?;
    logs.reads(
        "both sides",
        "assert pick([1, 2, 3]) == 'big'\nassert pick([1, 2, 3, 4]) == 'big'",
        weak(""),
    )?;
    let alike = Edit {
        guard: "if len(items) > 3:\n    return items",
        rest: "return items",
        ..logs
    };
    alike.reads("alike", "assert pick('abcdef') == 'abcdef'", weak(""))?;
    let empty = Edit {
        guard: "if len(items) < 1:\n    return []",
        rest: "return items",
        ..logs
    };
    empty.reads("no item", "assert pick([]) == []", weak(""))
}

/// The assignment in the `try` body did not happen when the handler runs.
#[test]
fn a_default_a_failed_try_leaves_in_place_shows() -> Result<(), String> {
    for rest in [
        "try:\n    size = int(text)\nexcept ValueError:\n    return size\nreturn size",
        "try:\n    size = int(text)\nexcept ValueError:\n    pass\nreturn size",
    ] {
        let edit = Edit {
            parameters: "text, count",
            setup: "size = count",
            guard: "if count < 0:\n    size = 0",
            rest,
        };
        edit.reads(rest, "assert pick('x', -5) == 0", EXPOSED)?;
    }
    // The guard stands in the `try` body itself.
    for rest in [
        "    size = int(text)\nexcept ValueError:\n    print('bad')\nreturn size",
        "    return int(text)\nexcept ValueError:\n    return size",
        "    got = int(text)\nexcept ValueError:\n    return size\nelse:\n    return got",
        "    out = [size]\n    size = int(text)\n    out = [size]\nexcept ValueError:\n    return out[0]\nreturn 1",
    ] {
        let edit = Edit {
            parameters: "text, count",
            setup: "size = count\ntry:",
            guard: "    if count < 0:\n        size = 0",
            rest,
        };
        edit.reads(rest, "assert pick('x', -5) == 0", EXPOSED)?;
    }
    for (setup, rest) in [
        (
            "try:",
            "    size: int = -2\n    check(count)\nexcept ValueError:\n    pass\nreturn size",
        ),
        (
            "try:\n    pass\nexcept KeyError:\n    pass\nelse:",
            "    size = -2\nreturn size",
        ),
    ] {
        let edit = Edit {
            setup,
            guard: "    if count < 0:\n        size = 1",
            rest,
            ..PLAIN
        };
        edit.reads(rest, "assert pick(-1) == -2", weak(""))?;
    }
    let after_else = Edit {
        parameters: "text, count",
        setup: "size = count\ntry:\n    got = int(text)\nexcept ValueError:\n    return 1\nelse:",
        guard: "    if count < 0:\n        size = 0",
        rest: "    return got\nfinally:\n    return size",
    };
    after_else.reads("finally", "assert pick('4', -5) == 0", EXPOSED)
}

/// `rest` for each group: the setup, the one-statement body of
/// `if count < 0:`, and what `pick(-1)` gives.
fn read_all(group: [&str; 3], rests: &[&str], expected: (&str, &str)) -> Result<(), String> {
    let [setup, body, result] = group;
    let edit = Edit {
        parameters: "count, log=logger",
        setup,
        guard: &format!("if count < 0:\n    {body}"),
        rest: "",
    };
    for rest in rests {
        let edit = Edit { rest, ..edit };
        edit.reads(rest, &format!("assert pick(-1) == {result}"), expected)?;
    }
    Ok(())
}

/// The value the body stores is printed, bound again, or shares only its name
/// with what the function returns.
#[test]
fn a_value_the_result_never_uses_earns_no_credit() -> Result<(), String> {
    let rests = [
        "print(low)\nreturn 2",
        "extra = low + 1\nprint(extra)\nreturn 2",
        "low = 2\nreturn low",
        "low, high = 2, 0\nreturn low + high",
        "low: int = 2\nreturn low",
        "if count < 9:\n    low = 2\nelse:\n    low = 3\nreturn low",
        "with LOCK:\n    low = 2\nreturn low",
        "try:\n    return 2\nexcept TypeError:\n    print(low)\n    raise",
        "try:\n    count += 1\nfinally:\n    print(low)\nreturn 2",
        "try:\n    count += 1\nfinally:\n    low = 2\nreturn low",
        "try:\n    count += 1\nexcept TypeError:\n    raise\nelse:\n    low = 2\nreturn low",
        "def show():\n    print(low)\n\nshow()\nreturn 2",
        "return sum(low for low in [1, 1])",
        "return sorted([2, 3], key=lambda low: low)[0]",
        "if (low := 2) > 1:\n    return low\nreturn 2",
        "got = 2\nfor _ in [3]:\n    got = low\n    return 2\nreturn got",
        "def inner():\n    got = low\n    return 2\n\nreturn inner()",
        "if count > 9:\n    BOX.low = low\n    return 1\n\ndef inner():\n    return 2\n\nreturn inner()",
    ];
    read_all(["low = 0", "low = 1", "2"], &rests, weak(""))?;
    let box_rest = ["box.low = 2\nreturn box.low"];
    read_all(["box = BOX", "box.low = 1", "2"], &box_rest, weak(""))?;
    let items = [
        "d['n'] = 2\nreturn d[\"n\"]",
        "return d['a']",
        "return d.get('a')",
    ];
    read_all(["d = {'a': 2}", "d[\"n\"] = 1", "2"], &items, weak(""))?;
    let logged = ["", "log.warning('negative')", "-2"];
    read_all(logged, &["return scale(count, log)"], weak(""))?;
    // `max` gives what the guard gives.
    read_all(["", "return 0", "0"], &["return max(count, 0)"], weak(""))
}

/// What is computed from the value carries it on, and a changed part of a
/// value is the value.
#[test]
fn a_value_the_result_is_made_from_shows() -> Result<(), String> {
    let rests = [
        "size = low + 1\nreturn size",
        "out = []\nout.append(low + 1)\nreturn out[0]",
        "for _ in range(1):\n    count = low + 1\nreturn count",
        "if low:\n    return 2\nreturn 1",
        "try:\n    return low + 1\nfinally:\n    print(count)",
        "out = []\ndef add():\n    out.append(low)\n    return 1\n\nreturn add() + out[0]",
        "try:\n    if count:\n        return 1\n    else:\n        return 0\nfinally:\n    return low + 1",
        "try:\n    if count:\n        return 1\n    low = 5\nfinally:\n    return low + 1",
    ];
    read_all(["low = 0", "low = 1", "2"], &rests, EXPOSED)?;
    let keyed = ["low = 0\nd = [2, 2]", "low = 1", "[2, 3]"];
    read_all(keyed, &["d[low] += 1\nreturn d"], EXPOSED)?;
    let nested = ["d = {'a': {}}", "d['a']['b'] = 1", "{'a': {'b': 1}}"];
    read_all(nested, &["return d"], EXPOSED)?;
    let grown = ["d = {'a': []}", "d['a'].append(1)", "{'a': [1]}"];
    read_all(grown, &["return d"], EXPOSED)?;
    let old = "class Box:\n    def __init__(self):\n        self.items = []\n\n    def pick(self, count):\n        return self.items\n\n\npick = Box().pick\n";
    let new = old.replace(
        "        return self",
        "        if count < 0:\n            self.items.append(count)\n        return self",
    );
    let tests = "from guard import Box\nbox = Box()\nassert box.pick(-1) == [-1]";
    let found = finding(old, &new, tests)?;
    assert_eq!(read(&found), EXPOSED, "{}", found["missing"]);
    Ok(())
}
