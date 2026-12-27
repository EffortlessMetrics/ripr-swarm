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
    let removed: String = old[head..old.len() - tail]
        .iter()
        .map(|line| format!("-{line}\n"))
        .collect();
    let added: String = new[head..new.len() - tail]
        .iter()
        .map(|line| format!("+{line}\n"))
        .collect();
    let context: String = old[..head]
        .iter()
        .map(|line| format!(" {line}\n"))
        .collect();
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

const EXPOSED: (&str, &str) = ("exposed", "");

fn weak(asked: &str) -> (&str, &str) {
    ("weakly_exposed", asked)
}

#[test]
fn the_boundary_of_a_strict_inserted_guard_neither_clears_nor_is_asked_for() -> Result<(), String> {
    for (guard, asked, blind, entering) in [
        ("if count < 0:", "count == -1", ["50", "0"], ["-1", "-7"]),
        (
            "if count > 100:",
            "count == 101",
            ["50", "100"],
            ["101", "900"],
        ),
        ("if 0 > count:", "count == -1", ["50", "0"], ["-1", "-7"]),
        ("if count > 1.5:", "count == 2", ["1", "1.5"], ["2", "1.75"]),
        (
            "if count > LIMIT:",
            "count == 101",
            ["50", "100"],
            ["101", "900"],
        ),
    ] {
        let text = format!("{guard}\n    return 7");
        let edit = Edit {
            guard: &text,
            ..PLAIN
        };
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
    let inclusive = Edit {
        guard: "if count <= 0:\n    return 7",
        ..PLAIN
    };
    inclusive.reads(
        "inclusive, away",
        "assert pick(50) == 100",
        weak("count == 0"),
    )?;
    inclusive.reads("inclusive, at", "assert pick(0) == 7", EXPOSED)?;
    // `not (count < 0)` holds at the boundary.
    let negated = Edit {
        guard: "if not (count < 0):\n    return 7",
        ..PLAIN
    };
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
    edit.reads(
        "nearest taken",
        "assert pick(50) == 100",
        weak("count == 8"),
    )
}

#[test]
fn the_rest_of_the_condition_must_hold_too() -> Result<(), String> {
    let edit = Edit {
        parameters: "count, flag",
        guard: "if count < 0 and flag:\n    return 0",
        ..PLAIN
    };
    edit.reads(
        "flag off",
        "assert pick(-1, False) == -2",
        weak("count < 0 and flag"),
    )?;
    edit.reads("flag on", "assert pick(-1, True) == 0", EXPOSED)?;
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
        (
            "a log line",
            "if count < 0:\n    logger.warning(\"negative\")",
        ),
        ("an unread local", "if count < 0:\n    seen = True"),
        ("a module table", "if count < 0:\n    TABLE[\"n\"] = 7"),
    ] {
        let edit = Edit { guard, ..PLAIN };
        edit.reads(name, "assert pick(-1) == -2", weak(""))?;
    }
    let nested = Edit {
        parameters: "count, strict",
        guard: "if count < 0:\n    if strict:\n        raise ValueError(\"negative\")",
        ..PLAIN
    };
    nested.reads("a nested raise", "assert pick(-1, False) == -2", weak(""))?;
    // A changed parameter, a grown local and an exception all show.
    let clamp = Edit {
        guard: "if count < 0:\n    count = 7",
        ..PLAIN
    };
    clamp.reads("a changed parameter", "assert pick(-1) == 14", EXPOSED)?;
    let grown = Edit {
        setup: "out = [count]",
        guard: "if count < 0:\n    out.append(9)",
        rest: "return out",
        ..PLAIN
    };
    grown.reads("a grown local", "assert pick(-1) == [-1, 9]", EXPOSED)?;
    let raises = Edit {
        guard: "if count < 0:\n    raise ValueError(\"negative\")",
        ..PLAIN
    };
    raises.reads(
        "an exception",
        "with pytest.raises(ValueError, match=\"negative\"):\n    pick(-1)",
        EXPOSED,
    )
}

#[test]
fn an_input_both_versions_answer_alike_is_neither_asked_for_nor_credited() -> Result<(), String> {
    // `pick(0)` is 0 with and without the guard.
    let edit = Edit {
        guard: "if count < 1:\n    return 0",
        ..PLAIN
    };
    edit.reads("away", "assert pick(5) == 10", weak("count == -1"))?;
    edit.reads("alike", "assert pick(0) == 0", weak("count == -1"))?;
    edit.reads("different", "assert pick(-1) == 0", EXPOSED)?;
    // Clamping to -1 changes nothing for -1.
    let clamp = Edit {
        guard: "if count < 0:\n    count = -1",
        ..PLAIN
    };
    clamp.reads(
        "clamped alike",
        "assert pick(-1) == -2",
        weak("count == -2"),
    )?;
    clamp.reads("clamped", "assert pick(-5) == -2", EXPOSED)
}

#[test]
fn a_stored_attribute_needs_a_test_that_names_it() -> Result<(), String> {
    let edit = Edit {
        parameters: "box, count",
        guard: "if count < 0:\n    box.low = True",
        ..PLAIN
    };
    edit.reads("not named", "assert pick(None, -1) == -2", weak(""))
}

#[test]
fn a_length_guard_needs_only_a_length_that_enters_it() -> Result<(), String> {
    let edit = Edit {
        parameters: "items",
        guard: "if len(items) > 3:\n    return 7",
        rest: "return len(items)",
        ..PLAIN
    };
    edit.reads(
        "bound",
        "assert pick([1, 2, 3]) == 3",
        weak("len(items) == 4"),
    )?;
    edit.reads("below", "assert pick([1]) == 1", weak("len(items) == 4"))?;
    edit.reads("above", "assert pick([1, 2, 3, 4]) == 7", EXPOSED)
}

/// No strong assertion was read, so the ask comes from the guard alone.
#[test]
fn a_weak_assertion_is_asked_for_an_entering_input_too() -> Result<(), String> {
    PLAIN.reads("weak", "assert pick(3)", weak("count == -1"))
}

#[test]
fn only_the_call_an_assertion_reads_can_enter_the_arm() -> Result<(), String> {
    PLAIN.reads(
        "discarded",
        "pick(-1)\nassert pick(3) == 6",
        weak("count == -1"),
    )?;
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
        let past = finding(before, after, past)?;
        assert_eq!(
            read(&past).0,
            "weakly_exposed",
            "{name}: {}",
            past["missing"]
        );
        let boundary = finding(before, after, boundary)?;
        assert_eq!(
            read(&boundary).0,
            "exposed",
            "{name}: {}",
            boundary["missing"]
        );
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
        let bound = finding(before, after, "assert pick(0) == 0")?;
        assert_eq!(
            read(&bound),
            weak("count == -1"),
            "{name}: {}",
            bound["missing"]
        );
        let past = finding(before, after, "assert pick(-1) == 7")?;
        assert_eq!(read(&past), EXPOSED, "{name}: {}", past["missing"]);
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
        edit.reads(
            name,
            "with pytest.raises(ValueError, match=\"negative\"):\n    pick(-1)",
            wanted,
        )?;
    }
    Ok(())
}

#[test]
fn the_asked_value_satisfies_the_whole_condition() -> Result<(), String> {
    let excluded = Edit {
        guard: "if count < 0 and count != -1:\n    return 0",
        ..PLAIN
    };
    excluded.reads("not -1", "assert pick(3) == 6", weak("count == -2"))?;
    let unread = Edit {
        guard: "if count > 10 and count % 2 == 0:\n    return 0",
        ..PLAIN
    };
    unread.reads(
        "a part not read",
        "assert pick(3) == 6",
        weak("count > 10 and count % 2 == 0"),
    )?;
    // Without a strong assertion the ask comes from the guard alone, and
    // `pick(0)` is 0 with and without it.
    let alike = Edit {
        guard: "if count < 1:\n    return 0",
        ..PLAIN
    };
    alike.reads("no strong assertion", "assert pick(3)", weak("count == -1"))
}

#[test]
fn a_value_the_result_never_uses_earns_no_credit() -> Result<(), String> {
    for (name, setup, guard, rest) in [
        (
            "printed",
            "level = 1",
            "if count < 0:\n    level = 2",
            "print(level)\nreturn count * 2",
        ),
        (
            "bound again",
            "level = 1",
            "if count < 0:\n    level = 2",
            "level = count * 2\nreturn level",
        ),
    ] {
        let edit = Edit {
            setup,
            guard,
            rest,
            ..PLAIN
        };
        edit.reads(name, "assert pick(-1) == -2", weak(""))?;
    }
    // `max` gives what the guard gives.
    let clamp = Edit {
        rest: "return max(count, 0)",
        ..PLAIN
    };
    clamp.reads("the same clamp", "assert pick(-1) == 0", weak(""))
}

/// The stored value is bound again before anything reads it, in each way a
/// function binds.
#[test]
fn a_value_bound_again_in_any_way_earns_no_credit() -> Result<(), String> {
    for (parameters, setup, guard, rest) in [
        (
            "count, box=BOX",
            "",
            "if count < 0:\n    box.low = 1",
            "box.low = 2\nreturn box.low",
        ),
        (
            "count",
            "table = {}",
            "if count < 0:\n    table[\"n\"] = 1",
            "table['n'] = 2\nreturn table[\"n\"]",
        ),
        (
            "count",
            "table = {'a': 2}",
            "if count < 0:\n    table[\"n\"] = 1",
            "return table['a']",
        ),
        (
            "count",
            "low = 0",
            "if count < 0:\n    low = 1",
            "low, high = 2, 0\nreturn low + high",
        ),
        (
            "count",
            "low = 0",
            "if count < 0:\n    low = 1",
            "low: int = 2\nreturn low",
        ),
        (
            "count",
            "low = 0",
            "if count < 0:\n    low = 1",
            "if count < 9:\n    low = 2\nelse:\n    low = 3\nreturn low",
        ),
        (
            "count",
            "low = 0",
            "if count < 0:\n    low = 1",
            "with LOCK:\n    low = 2\nreturn low",
        ),
        (
            "count",
            "low = 0",
            "if count < 0:\n    low = 1",
            "extra = low + 1\nprint(extra)\nreturn 2",
        ),
    ] {
        let edit = Edit {
            parameters,
            setup,
            guard,
            rest,
        };
        edit.reads(rest, "assert pick(-1) == 2", weak(""))?;
    }
    // What is computed from the value carries it on.
    for rest in [
        "size = low + 1\nreturn size",
        "out = []\nout.append(low + 1)\nreturn out[0]",
        "for _ in range(1):\n    count = low + 1\nreturn count",
        "if low:\n    return 2\nreturn 1",
    ] {
        let edit = Edit {
            setup: "low = 0",
            guard: "if count < 0:\n    low = 1",
            rest,
            ..PLAIN
        };
        edit.reads(rest, "assert pick(-1) == 2", EXPOSED)?;
    }
    Ok(())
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

/// Each continuation reads the name `low` without using the value the guard
/// gave it.
#[test]
fn a_mention_that_does_not_use_the_value_earns_no_credit() -> Result<(), String> {
    for rest in [
        "try:\n    return 2\nexcept TypeError:\n    print(low)\n    raise",
        "try:\n    count += 1\nfinally:\n    print(low)\nreturn 2",
        "try:\n    count += 1\nfinally:\n    low = 2\nreturn low",
        "try:\n    count += 1\nexcept TypeError:\n    raise\nelse:\n    low = 2\nreturn low",
        "def show():\n    print(low)\n\nshow()\nreturn 2",
        "return sum(low for low in [1, 1])",
        "return sorted([2, 3], key=lambda low: low)[0]",
        "if (low := 2) > 1:\n    return low\nreturn 2",
    ] {
        let edit = Edit {
            setup: "low = 0",
            guard: "if count < 0:\n    low = 1",
            rest,
            ..PLAIN
        };
        edit.reads(rest, "assert pick(-1) == 2", weak(""))?;
    }
    let other_key = Edit {
        setup: "table = {'a': 2}",
        guard: "if count < 0:\n    table['n'] = 1",
        rest: "return table.get('a')",
        ..PLAIN
    };
    other_key.reads("another key", "assert pick(-1) == 2", weak(""))?;
    let logger = Edit {
        parameters: "count, log=logger",
        guard: "if count < 0:\n    log.warning('negative')",
        rest: "return scale(count, log)",
        ..PLAIN
    };
    logger.reads("a logger", "assert pick(-1) == -2", weak(""))
}

/// A part of a value the function returns is the value.
#[test]
fn a_changed_part_of_the_result_shows() -> Result<(), String> {
    for (setup, guard, rest, wanted) in [
        (
            "low = 0\ntable = [2, 2]",
            "if count < 0:\n    low = 1",
            "table[low] += 1\nreturn table",
            "[2, 3]",
        ),
        (
            "table = {'a': {}}",
            "if count < 0:\n    table['a']['b'] = 1",
            "return table",
            "{'a': {'b': 1}}",
        ),
        (
            "table = {'a': []}",
            "if count < 0:\n    table['a'].append(1)",
            "return table",
            "{'a': [1]}",
        ),
        (
            "low = 0\nsize = 1",
            "if count < 0:\n    low = 1",
            "try:\n    return low\nfinally:\n    print(size)",
            "1",
        ),
    ] {
        let edit = Edit {
            setup,
            guard,
            rest,
            ..PLAIN
        };
        let found = edit.finding(&format!("assert pick(-3) == {wanted}"))?;
        assert_eq!(read(&found).0, "exposed", "{rest}: {}", found["missing"]);
    }
    let old = "class Box:\n    def __init__(self):\n        self.items = []\n\n    def pick(self, count):\n        return self.items\n\n\npick = Box().pick\n";
    let new = "class Box:\n    def __init__(self):\n        self.items = []\n\n    def pick(self, count):\n        if count < 0:\n            self.items.append(count)\n        return self.items\n\n\npick = Box().pick\n";
    let found = finding(
        old,
        new,
        "from guard import Box\nbox = Box()\nassert box.pick(-1) == [-1]",
    )?;
    assert_eq!(read(&found), EXPOSED, "{}", found["missing"]);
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
        assert_ne!(
            read(&found).1,
            "count == -1",
            "{setup}: {}",
            found["missing"]
        );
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
    let bound = Edit {
        setup: "size = 0",
        guard: "if count < 0:\n    size = 1",
        rest: "try:\n    size = 2\n    check(count)\nexcept ValueError:\n    pass\nreturn size",
        ..PLAIN
    };
    bound.reads("bound first", "assert pick(-1) == 2", weak(""))
}
