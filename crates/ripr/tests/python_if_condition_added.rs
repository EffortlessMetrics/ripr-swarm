//! Public-API cases for an added `if` header that no related test input makes
//! true (#21599).
//!
//! Each refusal has a control: the same edit with an input that makes the
//! condition true, or with a body that is not all new code, keeps its class.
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
            "ripr-python-added-condition-{}-{}",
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

/// One hunk between the common head and tail of the two sources.
fn diff(old: &str, new: &str) -> String {
    let (old, new): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let removed = &old[head..old.len() - tail];
    let added = &new[head..new.len() - tail];
    let body: String = removed
        .iter()
        .map(|line| format!("-{line}\n"))
        .chain(added.iter().map(|line| format!("+{line}\n")))
        .collect();
    let start = |count: usize| if count == 0 { head } else { head + 1 };
    format!(
        "diff --git a/size.py b/size.py\n--- a/size.py\n+++ b/size.py\n@@ -{},{} +{},{} @@\n{body}",
        start(removed.len()),
        removed.len(),
        start(added.len()),
        added.len()
    )
}

/// The findings for the edit `old` -> `new` of `size.py` under one test body.
fn findings(old: &str, new: &str, test: &str) -> Result<Vec<Value>, String> {
    let scratch = Scratch::create()?;
    scratch.write("size.py", new)?;
    scratch.write("tests/__init__.py", "")?;
    scratch.write("tests/test_size.py", &format!("import pytest\n{test}"))?;
    scratch.write("change.diff", &diff(old, new))?;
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
    json["findings"]
        .as_array()
        .cloned()
        .ok_or_else(|| "missing findings".to_string())
}

/// The finding on the changed line holding `text`.
fn finding(old: &str, new: &str, text: &str, test: &str) -> Result<Value, String> {
    let line = new
        .lines()
        .position(|line| line.contains(text))
        .map(|at| at + 1)
        .ok_or("the new source must hold the changed line")?;
    findings(old, new, test)?
        .into_iter()
        .find(|finding| finding["probe"]["line"].as_u64() == Some(line as u64))
        .ok_or_else(|| format!("no finding on line {line}"))
}

fn test_of(lines: &[&str]) -> String {
    let body: String = lines.iter().map(|line| format!("    {line}\n")).collect();
    format!("from size import f\n\n\ndef test_f():\n{body}")
}

fn class_of(old: &str, new: &str, text: &str, test: &[&str]) -> Result<Value, String> {
    finding(old, new, text, &test_of(test))
}

/// The header must not read `exposed`, and must name the condition as the
/// missing input.
fn refused(old: &str, new: &str, test: &[&str], condition: &str) -> Result<(), String> {
    let finding = class_of(old, new, "if ", test)?;
    let named = finding["missing_discriminators"]
        .to_string()
        .contains(condition)
        || finding["missing"].to_string().contains(condition);
    if finding["classification"] != "weakly_exposed" || !named {
        return Err(format!(
            "expected a refusal naming `{condition}`: {finding}"
        ));
    }
    Ok(())
}

fn credited(old: &str, new: &str, test: &[&str]) -> Result<(), String> {
    let finding = class_of(old, new, "if ", test)?;
    if finding["classification"] != "exposed" {
        return Err(format!("expected exposed for {test:?}: {finding}"));
    }
    Ok(())
}

const OLD: &str = "def f(values, limit=0):\n    return sum(values)\n";
const NEW: &str =
    "def f(values, limit=0):\n    if limit > 2:\n        return -1\n    return sum(values)\n";

#[test]
fn an_added_condition_no_input_makes_true_is_not_credited() -> Result<(), String> {
    refused(OLD, NEW, &["assert f([1, 2, 3], 2) == 6"], "limit > 2")?;
    // The default leaves it false too.
    refused(OLD, NEW, &["assert f([1, 2, 3]) == 6"], "limit > 2")?;
    // A conjunction is false when one readable operand is.
    let and = NEW.replace("limit > 2", "limit > 2 and len(values) > limit");
    refused(OLD, &and, &["assert f([1, 2, 3]) == 6"], "limit > 2")?;
    // A keyword-only parameter added with the condition.
    let old = "def f(values):\n    return sum(values)\n";
    let new = "def f(values, *, limit=None):\n    if limit is not None:\n        raise ValueError('limit')\n    return sum(values)\n";
    refused(old, new, &["assert f([1, 2, 3]) == 6"], "limit is not None")
}

#[test]
fn an_input_that_makes_the_added_condition_true_keeps_credit() -> Result<(), String> {
    credited(
        OLD,
        NEW,
        &[
            "assert f([1, 2, 3], 2) == 6",
            "assert f([1, 2, 3], 3) == -1",
        ],
    )
}

/// A body of moved old code stops running for the observed inputs, and an
/// `else` arm starts running for them, so a test can notice either.
#[test]
fn an_added_condition_around_old_code_or_with_an_else_arm_keeps_the_verdict() -> Result<(), String>
{
    let old = "def f(values, limit=0):\n    values = values[:2]\n    return sum(values)\n";
    let new = "def f(values, limit=0):\n    if limit > 2:\n        values = values[:2]\n    return sum(values)\n";
    credited(old, new, &["assert f([1, 2, 3], 2) == 6"])?;
    let new = "def f(values, limit=0):\n    if limit > 2:\n        return -1\n    else:\n        values = values[:2]\n    return sum(values)\n";
    credited(OLD, new, &["assert f([1, 2, 3], 2) == 3"])
}

/// An owner that calls itself can pass an input no test spells.
#[test]
fn an_added_condition_in_a_recursive_owner_keeps_the_verdict() -> Result<(), String> {
    let old = "def f(values, limit=0):\n    if not values:\n        return 0\n    return values[0] + f(values[1:], 3)\n";
    let new = "def f(values, limit=0):\n    if limit > 2:\n        return 99\n    if not values:\n        return 0\n    return values[0] + f(values[1:], 3)\n";
    credited(old, new, &["assert f([1, 2]) == 100"])
}

fn header_class(old: &str, new: &str, test: &str) -> Result<String, String> {
    let finding = finding(old, new, "if ", test)?;
    Ok(finding["classification"].as_str().unwrap_or("").to_string())
}

const DIRECT: &str = "from size import f\n\n\ndef test_f():\n    assert f([1, 2, 3], 2) == 6\n";

/// An input can arrive by a way no call row holds: the reading stands down.
#[test]
fn an_owner_named_outside_a_read_call_keeps_the_verdict() -> Result<(), String> {
    // An ordering comparison has a reader of its own (`inserted_guard.rs`).
    let new = NEW.replace("limit > 2", "limit == 3");
    let new = new.as_str();
    let cases = [
        // A helper and a fixture in the test file.
        "\n\ndef helper(n):\n    return f([1], n)\n\n\ndef test_helper():\n    assert helper(3) == -1\n",
        "\n\n@pytest.fixture\ndef made():\n    return f([1], 3)\n\n\ndef test_made(made):\n    assert made == -1\n",
        // An alias, `partial`, `map` and `getattr` inside a test.
        "\n\ndef test_alias():\n    h = f\n    assert h([1], 3) == -1\n",
        "\n\ndef test_partial():\n    import functools\n    g = functools.partial(f, limit=3)\n    assert g([1]) == -1\n",
        "\n\ndef test_map():\n    assert list(map(f, [[1]], [3])) == [-1]\n",
        "\n\ndef test_getattr():\n    import size\n    assert getattr(size, \"f\")([1], 3) == -1\n",
        // A second test whose check is not an exact one.
        "\n\ndef test_weak():\n    assert f([1], 3) < 0\n",
        "\n\ndef test_local():\n    r = f([1], 3)\n    assert r < 0\n",
    ];
    for case in cases {
        let class = header_class(OLD, new, &format!("{DIRECT}{case}"))?;
        if class != "exposed" {
            return Err(format!("expected the old verdict with {case:?}: {class}"));
        }
    }
    // A renamed import hides the use from a search for the owner's name.
    let class = header_class(
        OLD,
        new,
        "from size import f\nfrom size import f as g\n\n\ndef go():\n    return g([1], 3)\n\n\ndef test_f():\n    assert f([1, 2, 3], 2) == 6\n\n\ndef test_go():\n    assert go() == -1\n",
    )?;
    if class != "exposed" {
        return Err(format!("a renamed import passes its own input: {class}"));
    }
    // A rename whose `as` a line break splits from its name.
    for import in [
        "from size import (f as\n    g)",
        "from size import (f\n    as g)",
        "from size import f \\\n    as g",
    ] {
        let class = header_class(
            OLD,
            new,
            &format!(
                "from size import f\n{import}\n\n\ndef go():\n    return g([1], 3)\n\n\ndef test_f():\n    assert f([1, 2, 3], 2) == 6\n\n\ndef test_go():\n    assert go() == -1\n"
            ),
        )?;
        if class != "exposed" {
            return Err(format!(
                "a split rename passes its own input ({import:?}): {class}"
            ));
        }
    }
    // The added body changes the function for every input: a `yield` makes
    // it a generator, a bound name shadows the builtin the old code reads.
    for body in [
        "        yield -1\n",
        "        sum = limit\n",
        "        import math\n",
        "        kept = sum = limit\n",
        "        kept = 1; sum = limit\n",
        "        sum >>= limit\n",
        "        sum: int\n",
        "        print(limit)\n    # a note at the header's indent\n        sum = limit\n",
    ] {
        let new =
            format!("def f(values, limit=0):\n    if limit == 3:\n{body}    return sum(values)\n");
        let class = header_class(OLD, &new, DIRECT)?;
        if class != "exposed" {
            return Err(format!(
                "the body changes the whole function ({body:?}): {class}"
            ));
        }
    }
    // A comparison, a call keyword and an `else:` bind nothing.
    for body in [
        "        print(limit == 3, end=\"\")\n",
        "        kept = limit <= 3\n",
        "        if limit > 3:\n            print(limit)\n        else:\n            print(values)\n",
    ] {
        let new =
            format!("def f(values, limit=0):\n    if limit == 3:\n{body}    return sum(values)\n");
        let class = header_class(OLD, &new, DIRECT)?;
        if class == "exposed" {
            return Err(format!("no input makes the condition true ({body:?})"));
        }
    }
    // Prose in a docstring is no import statement.
    let class = header_class(
        OLD,
        new,
        "import size\nfrom size import f\n\n\ndef call(n):\n    \"\"\"Call it.\n\n    import it lazily (see\n    \"\"\"\n    return size.f([1], n)\n\n\ndef test_f():\n    assert f([1, 2, 3], 2) == 6\n\n\ndef test_call():\n    assert call(3) == -1\n",
    )?;
    if class != "exposed" {
        return Err(format!(
            "a helper under a docstring passes its own input: {class}"
        ));
    }
    // A method a base class calls: `json.dumps(o, cls=Enc)` runs `default`.
    let old = "import json\n\n\nclass Enc(json.JSONEncoder):\n    def default(self, o):\n        return str(o)\n\n\ndef dumps(o):\n    return json.dumps(o, cls=Enc)\n";
    let new = "import json\n\n\nclass Enc(json.JSONEncoder):\n    def default(self, o):\n        if isinstance(o, set):\n            return sorted(o)\n        return str(o)\n\n\ndef dumps(o):\n    return json.dumps(o, cls=Enc)\n";
    let class = header_class(
        old,
        new,
        "from size import Enc, dumps\n\n\ndef test_a():\n    assert Enc().default(1) == \"1\"\n\n\ndef test_b():\n    assert dumps({1}) == \"[1]\"\n",
    )?;
    if class != "exposed" {
        return Err(format!(
            "a base class calls the method with its own input: {class}"
        ));
    }
    // Another function of the module that calls the owner.
    let caller = "\n\ndef g(values):\n    return f(values, 3)\n";
    let class = header_class(
        &format!("{OLD}{caller}"),
        &format!("{}{caller}", NEW.replace("limit > 2", "limit == 3")),
        "from size import f, g\n\n\ndef test_f():\n    assert f([1, 2, 3], 2) == 6\n\n\ndef test_g():\n    assert g([1]) == -1\n",
    )?;
    if class != "exposed" {
        return Err(format!(
            "a caller in the module passes its own input: {class}"
        ));
    }
    Ok(())
}

/// An operand that cannot be read may raise, which the tests notice.
#[test]
fn an_added_condition_with_an_unread_operand_keeps_the_verdict() -> Result<(), String> {
    // Python never evaluates what follows the first false operand.
    let late = NEW.replace("limit > 2", "limit > 2 and values[5]");
    refused(OLD, &late, &["assert f([1, 2, 3]) == 6"], "limit > 2")?;
    let either = NEW.replace("limit > 2", "limit > 2 or limit < 0");
    refused(OLD, &either, &["assert f([1, 2, 3]) == 6"], "limit > 2")?;
    // A wrapped import is an import, not another use.
    let wrapped =
        "from size import (\n    f,\n)\n\n\ndef test_f():\n    assert f([1, 2, 3], 2) == 6\n";
    if header_class(OLD, NEW, wrapped)? != "weakly_exposed" {
        return Err("a wrapped import is no other use of the owner".to_string());
    }
    // An ordering comparison has a reader of its own (`inserted_guard.rs`).
    for condition in [
        "values[0] and limit == 3",
        "1 / limit and values is None",
        "len(limit) == 1 and values is None",
        // A group is answered as a whole, which hides the operand that raises.
        "(values[5] and limit == 3)",
        "limit == 9 or (values[5] and limit == 3)",
    ] {
        let new = NEW.replace("limit > 2", condition);
        credited(OLD, &new, &["assert f([1, 2, 3]) == 6"])?;
    }
    Ok(())
}

/// A statement whose name starts with `else` is no `else` arm.
#[test]
fn a_following_name_that_starts_with_else_is_no_arm() -> Result<(), String> {
    let old = "def f(values, limit=0):\n    elsewhere = sum(values)\n    return elsewhere\n";
    let new = "def f(values, limit=0):\n    if limit > 2:\n        return -1\n    elsewhere = sum(values)\n    return elsewhere\n";
    refused(old, new, &["assert f([1, 2, 3]) == 6"], "limit > 2")
}

/// The header runs for every call; what is missing is an input that makes it true.
#[test]
fn the_header_message_does_not_say_the_line_is_unexecuted() -> Result<(), String> {
    // An ordering comparison may name the missing input instead.
    let new = NEW.replace("limit > 2", "limit == 3");
    let finding = class_of(OLD, &new, "if ", &["assert f([1, 2, 3]) == 6"])?;
    let missing = finding["missing"].to_string();
    if missing.contains("unexecuted") || !missing.contains("satisfies the added condition") {
        return Err(format!("the header line runs: {finding}"));
    }
    Ok(())
}

/// Old code that chose by a conditional expression answered some of the inputs
/// the added condition turns away.
#[test]
fn an_added_condition_that_spells_out_an_old_choice_keeps_the_verdict() -> Result<(), String> {
    let old = "def f(values, limit=0):\n    return -1 if limit == 2 else sum(values)\n";
    let new =
        "def f(values, limit=0):\n    if limit == 3:\n        return -1\n    return sum(values)\n";
    credited(old, new, &["assert f([1, 2, 3], 2) == 6"])
}
