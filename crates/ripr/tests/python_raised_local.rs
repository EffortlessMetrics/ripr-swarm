//! Public-API cases for a local that reaches a caller only through a raise
//! (#20284): an assertion on the returned value does not observe its text.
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
            "ripr-python-raised-local-{}-{}",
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

/// The one finding when `OLD` in `source` becomes `NEW`, one line
/// of `limits.py`, and `test` is its only test file.
fn finding(source: &str, test: &str) -> Result<Value, String> {
    finding_for_edit(source, "OLD", "NEW", test)
}

/// [`finding`] for the edit from `old` to `new`.
fn finding_for_edit(source: &str, old: &str, new: &str, test: &str) -> Result<Value, String> {
    let scratch = Scratch::create()?;
    scratch.write("limits.py", &source.replace(old, new))?;
    scratch.write("tests/test_limits.py", test)?;
    let lines = source.lines().count();
    let hunk: String = source
        .lines()
        .map(|line| match line.contains(old) {
            true => format!("-{line}\n+{}\n", line.replace(old, new)),
            false => format!(" {line}\n"),
        })
        .collect();
    scratch.write(
        "change.diff",
        &format!(
            "diff --git a/limits.py b/limits.py\n--- a/limits.py\n+++ b/limits.py\n\
             @@ -1,{lines} +1,{lines} @@\n{hunk}"
        ),
    )?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let output = check_workspace_with_config(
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
    let report: Value = serde_json::from_str(&render_check(&output, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    match report["findings"].as_array().map(Vec::as_slice) {
        Some([finding]) => Ok(finding.clone()),
        other => Err(format!("expected one finding, got {other:?}\n{source}")),
    }
}

fn class_of(source: &str, test: &str) -> Result<String, String> {
    let finding = finding(source, test)?;
    let class = finding["classification"].as_str();
    Ok(class.ok_or("no classification")?.to_string())
}

/// Exact assertions on what `limit` returns. No case raises.
const RETURNS: &str = "import pytest\nfrom limits import limit\n\n\n\
    @pytest.mark.parametrize(\"args, expected\", [([1], 1), ([2], 1)])\n\
    def test_limit(args, expected):\n    assert limit(*args) == expected\n";

#[test]
fn a_value_assertion_does_not_observe_a_message_that_only_a_raise_reads() -> Result<(), String> {
    for (name, source) in [
        (
            "straight into the raise",
            "def limit(size):\n    if size:\n        return 1\n    msg = \"OLD\"\n    raise ValueError(msg)\n",
        ),
        (
            "one line of a longer value",
            "def limit(size):\n    if size:\n        return 1\n    msg = (\n        \"first \"\n        \"OLD\"\n    )\n    raise ValueError(msg)\n",
        ),
        (
            "a formatted value",
            "def limit(size):\n    if not size:\n        msg = f\"OLD {size}\"\n        raise ValueError(msg)\n    return 1\n",
        ),
        (
            "a format call",
            "def limit(size):\n    if not size:\n        msg = \"OLD {}\".format(size)\n        raise ValueError(msg)\n    return 1\n",
        ),
        (
            "inside a handler",
            "def limit(size):\n    try:\n        return size // size\n    except ZeroDivisionError as error:\n        msg = \"OLD\"\n        raise ValueError(msg) from error\n",
        ),
        (
            "two arms that meet at one raise",
            "def limit(size):\n    if not size:\n        if size == 0:\n            msg = \"OLD\"\n        else:\n            msg = \"other\"\n        raise ValueError(msg)\n    return 1\n",
        ),
        (
            "a copy, and a raise on both arms",
            "def limit(size):\n    if size:\n        return 1\n    msg = f\"OLD {size}\"\n    text = msg\n    if size is None:\n        raise ValueError(text)\n    else:\n        raise TypeError(size)\n",
        ),
        (
            "keywords as words of the text",
            "def limit(size):\n    if size:\n        return 1\n    msg = \"OLD global def lambda\"\n    raise ValueError(msg)\n",
        ),
        (
            "its name is also a word of the message",
            "def limit(size):\n    mode = \"OLD\"\n    if not size:\n        raise ValueError(f\"bad mode: {mode[:3]}\")\n    return 1\n",
        ),
        (
            "set before the condition",
            "def limit(size):\n    msg = \"OLD\"\n    if not size:\n        raise ValueError(msg)\n    if size > 9:\n        raise TypeError(msg)\n    return 1\n",
        ),
    ] {
        let finding = finding(source, RETURNS)?;
        assert_eq!(finding["classification"], "weakly_exposed", "{name}");
        let missing = finding["missing"].to_string();
        assert!(
            missing.contains("only in a raised exception"),
            "{name}\n{missing}"
        );
    }
    Ok(())
}

#[test]
fn the_finding_asks_for_an_assertion_on_the_exception() -> Result<(), String> {
    let source = "def limit(size):\n    if size:\n        return 1\n    msg = \"OLD\"\n    raise ValueError(msg)\n";
    let missing = finding(source, RETURNS)?["missing"].to_string();
    assert!(missing.contains("only in a raised exception"), "{missing}");
    assert!(!missing.contains("boundary"), "{missing}");
    Ok(())
}

/// `self.inner.pop(key)` in `pop` is a call on another object, not recursion.
#[test]
fn a_wrapper_that_translates_an_exception_is_not_taken_for_recursion() -> Result<(), String> {
    let source = "class Pool:\n    def __init__(self):\n        self.inner = {1: 1}\n\n    def pop(self, key):\n        try:\n            return self.inner.pop(key)\n        except KeyError:\n            msg = \"OLD\"\n            raise LookupError(msg)\n";
    let test = "from limits import Pool\n\n\ndef test_pop():\n    assert Pool().pop(1) == 1\n";
    assert_eq!(class_of(source, test)?, "weakly_exposed");
    // Every other receiver may be the function itself, which here returns the
    // text it caught: the test passes only on the new text.
    let test =
        "from limits import Pool\n\n\ndef test_pop():\n    assert Pool().pop(1) == \"NEW\"\n";
    for call in [
        "self.pop(key - 1)",
        "Pool.pop(self, key - 1)",
        "type(self).pop(self, key - 1)",
        "self.__class__.pop(self, key - 1)",
    ] {
        let source = format!(
            "class Pool:\n    def pop(self, key):\n        if key:\n            try:\n                return {call}\n            except ValueError as error:\n                return str(error)\n        msg = \"OLD\"\n        raise ValueError(msg)\n"
        );
        assert_eq!(class_of(&source, test)?, "exposed", "{call}");
    }
    Ok(())
}

/// The line's own shape must not add advice that contradicts the exception.
#[test]
fn no_other_kind_of_assertion_is_suggested_beside_the_exception() -> Result<(), String> {
    for (name, value) in [
        ("a format call", "\"OLD {}\".format(size)"),
        ("a method of a text", "\"OLD\".strip()"),
        ("a joined list", "\", \".join([\"OLD\", \"b\"])"),
        ("a comparison", "size == \"OLD\""),
        ("a choice", "\"OLD\" if size is None else \"zero\""),
    ] {
        let source = format!(
            "def limit(size):\n    if not size:\n        msg = {value}\n        raise ValueError(msg)\n    return 1\n"
        );
        let finding = finding(&source, RETURNS)?;
        assert_eq!(finding["classification"], "weakly_exposed", "{name}");
        let missing = finding["missing"].to_string();
        assert!(
            missing.contains("only in a raised exception"),
            "{name}\n{missing}"
        );
        let text = finding.to_string();
        for other in [
            "call-effect assertion",
            "boundary assertion",
            "return-value assertion",
            "fallback value",
        ] {
            assert!(!text.contains(other), "{name}: {other}\n{text}");
        }
    }
    Ok(())
}

#[test]
fn an_exact_message_assertion_still_observes_it() -> Result<(), String> {
    let source = "def limit(size):\n    if size:\n        return 1\n    msg = \"OLD\"\n    raise ValueError(msg)\n";
    for (name, body) in [
        (
            "match",
            "    with pytest.raises(ValueError, match=\"NEW\"):\n        limit(0)\n",
        ),
        (
            "exact text",
            "    with pytest.raises(ValueError) as caught:\n        limit(0)\n    assert str(caught.value) == \"NEW\"\n",
        ),
    ] {
        let raises = format!("def test_message():\n{body}");
        let alone = format!("import pytest\nfrom limits import limit\n\n\n{raises}");
        assert_eq!(class_of(source, &alone)?, "exposed", "{name}");
        let beside = format!("{RETURNS}\n\n{raises}");
        assert_eq!(
            class_of(source, &beside)?,
            "exposed",
            "{name} beside returns"
        );
    }
    Ok(())
}

#[test]
fn a_text_the_function_may_return_or_store_keeps_its_value_assertion() -> Result<(), String> {
    for (name, source) in [
        (
            "read by a return",
            "def limit(size):\n    msg = \"OLD\"\n    if not size:\n        raise ValueError(msg)\n    return 1 if msg else 2\n",
        ),
        (
            "read by a nested function",
            "def limit(size):\n    msg = \"OLD\"\n    def show():\n        return msg\n    if not size:\n        raise ValueError(msg)\n    return 1 if show() else 2\n",
        ),
        (
            "caught by the function itself",
            "def limit(size):\n    try:\n        msg = \"OLD\"\n        raise ValueError(msg)\n    except ValueError as error:\n        return 1 if str(error) else 2\n",
        ),
        (
            "replaced by finally",
            "def limit(size):\n    try:\n        size += 1\n    except TypeError:\n        msg = \"OLD\"\n        raise ValueError(msg)\n    finally:\n        return 1\n",
        ),
        (
            "a return on the way to the raise",
            "def limit(size):\n    msg = f\"OLD {size}\"\n    if size:\n        return 1\n    raise ValueError(msg)\n",
        ),
        (
            "a value that calls something",
            "def limit(size):\n    msg = record(\"OLD\")\n    if not size:\n        raise ValueError(msg)\n    return 1\n",
        ),
        (
            "stored in a module name before the raise",
            "LAST = None\n\n\ndef limit(size):\n    global LAST\n    msg = \"OLD\"\n    LAST = msg\n    if not size:\n        raise ValueError(msg)\n    return 1\n",
        ),
        (
            "stored by the raise itself",
            "SEEN = []\n\n\ndef limit(size):\n    msg = \"OLD\"\n    if not size:\n        raise ValueError(SEEN.append(msg))\n    return 1\n",
        ),
        (
            "a manager that may swallow the raise",
            "def limit(size):\n    with guard():\n        msg = \"OLD\"\n        if not size:\n            raise ValueError(msg)\n    return 1\n",
        ),
        (
            "added to later",
            "def limit(size):\n    msg = \"OLD\"\n    msg += \" more\"\n    if not size:\n        raise ValueError(msg)\n    return 1\n",
        ),
        (
            "read after a brace inside a string of an f-string",
            "def limit(size):\n    msg = \"OLD\"\n    if not size:\n        raise ValueError(msg)\n    return 1 if f\"{'x}' + msg}\" else 2\n",
        ),
        (
            "a name with a combining mark in an f-string",
            "def limit(size):\n    \u{915}\u{94d}\u{937}\u{93f} = \"OLD\"\n    if not size:\n        raise ValueError(\u{915}\u{94d}\u{937}\u{93f})\n    return 1 if f\"{\u{915}\u{94d}\u{937}\u{93f}}\" else 2\n",
        ),
        (
            "read through locals in an f-string",
            "def limit(size):\n    msg = \"OLD\"\n    if not size:\n        raise ValueError(msg)\n    return 1 if f\"{locals()}\" else 2\n",
        ),
        (
            "caught by the function that called itself",
            "def limit(size):\n    if size:\n        try:\n            return limit(size - 1)\n        except ValueError as error:\n            return 1 if str(error) else 2\n    msg = \"OLD\"\n    raise ValueError(msg)\n",
        ),
        (
            "raised through a helper that may store it",
            "def limit(size):\n    msg = \"OLD\"\n    if not size:\n        raise limit.error(msg)\n    return 1\n",
        ),
        (
            "a module name",
            "def limit(size):\n    global msg\n    msg = \"OLD\"\n    if not size:\n        raise ValueError(msg)\n    return 1\n",
        ),
    ] {
        // No row may say that only a raise reads the text. Where both versions
        // run in full (#20310), `RETURNS` gets 1 from each and the finding
        // names the call that tells them apart instead.
        let both_run = [
            "read by a return",
            "a return on the way to the raise",
            "added to later",
            "read after a brace inside a string of an f-string",
            "a name with a combining mark in an f-string",
        ]
        .contains(&name);
        let found = finding(source, RETURNS)?;
        // Its `finally` runs too: no tested call comes past the text.
        let not_run = name == "replaced by finally";
        let expected = if both_run || not_run {
            "weakly_exposed"
        } else {
            "exposed"
        };
        assert_eq!(found["classification"], expected, "{name}");
        let missing = found["missing"].to_string();
        assert_eq!(
            missing.contains("`limit(0)` raises"),
            both_run,
            "{name}\n{missing}"
        );
        assert_eq!(
            missing.contains("no related call runs the changed line"),
            not_run,
            "{name}\n{missing}"
        );
    }
    Ok(())
}

/// Here every path from the changed line raises, and neither input of
/// `RETURNS` reaches it. The finding is weak for that reason alone.
#[test]
fn a_text_something_else_may_keep_is_not_said_to_be_seen_only_in_a_raise() -> Result<(), String> {
    for (name, source) in [
        (
            "a value that calls something",
            "def limit(size):\n    if size:\n        return 1\n    msg = record(\"OLD\")\n    raise ValueError(msg)\n",
        ),
        (
            "stored in a module name before the raise",
            "LAST = None\n\n\ndef limit(size):\n    global LAST\n    if size:\n        return 1\n    msg = \"OLD\"\n    LAST = msg\n    raise ValueError(msg)\n",
        ),
        (
            "stored by the raise itself",
            "SEEN = []\n\n\ndef limit(size):\n    if size:\n        return 1\n    msg = \"OLD\"\n    raise ValueError(SEEN.append(msg))\n",
        ),
        (
            "a manager that may swallow the raise",
            "def limit(size):\n    with guard():\n        if not size:\n            msg = \"OLD\"\n            raise ValueError(msg)\n    return 1\n",
        ),
        (
            "added to later",
            "def limit(size):\n    if size:\n        return 1\n    msg = \"OLD\"\n    msg += \" more\"\n    raise ValueError(msg)\n",
        ),
        (
            "raised through a helper that may store it",
            "def limit(size):\n    if size:\n        return 1\n    msg = \"OLD\"\n    raise limit.error(msg)\n",
        ),
        (
            "a module name",
            "def limit(size):\n    global msg\n    if size:\n        return 1\n    msg = \"OLD\"\n    raise ValueError(msg)\n",
        ),
    ] {
        let missing = finding(source, RETURNS)?["missing"].to_string();
        assert!(!missing.contains("raised exception"), "{name}\n{missing}");
    }
    Ok(())
}

#[test]
fn a_value_that_no_raise_reads_is_not_asked_for_an_exception() -> Result<(), String> {
    let tail = "def limit(size):\n    if size:\n        return 1\n    mode = \"OLD\"\n";
    for (name, source) in [
        (
            "nothing names it",
            "def limit(size):\n    mode = \"OLD\"\n    if size > 9:\n        raise ValueError(size)\n    return 1\n".to_string(),
        ),
        ("nothing on the way", format!("{tail}    raise ValueError(size)\n")),
        ("a word of the text", format!("{tail}    raise ValueError(\"bad mode\")\n")),
        ("a word of an f-string", format!("{tail}    raise ValueError(f\"mode {{size}}\")\n")),
        ("an attribute", format!("{tail}    raise ValueError(size.mode)\n")),
        ("a keyword", format!("{tail}    raise ValueError(mode=size)\n")),
        ("replaced first", format!("{tail}    mode = \"k\"\n    raise ValueError(mode)\n")),
        ("a copy no raise reads", format!("{tail}    other = mode\n    raise ValueError(size)\n")),
    ] {
        let missing = finding(&source, RETURNS)?["missing"].to_string();
        assert!(!missing.contains("raised exception"), "{name}\n{missing}");
    }
    Ok(())
}

fn named_checks(finding: &Value) -> Vec<String> {
    finding["missing_discriminators"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|fact| fact["value"].as_str().map(str::to_string))
        .collect()
}

/// A test that already checks the raised type, so only the message is open.
const TYPE_ONLY: &str = "import pytest\nfrom limits import limit\n\n\n\
    def test_limit():\n    with pytest.raises(ValueError):\n        limit(0)\n";

/// #20586: the missing check names the message when it is not on the `raise`
/// line. Naming only the type repeats what `TYPE_ONLY` already checks.
#[test]
fn a_message_off_the_raise_line_is_named_and_closes_the_row() -> Result<(), String> {
    let owner = |tail: &str| format!("def limit(size):\n    if size:\n        return 1\n{tail}");
    for (name, tail, text) in [
        (
            "a wrapped raise",
            "    raise ValueError(\n        \"OLD size must be positive\"\n    )\n",
            "NEW size must be positive",
        ),
        (
            "a local",
            "    msg = \"OLD size must be positive\"\n    raise ValueError(msg)\n",
            "NEW size must be positive",
        ),
        (
            "the text before a value",
            "    raise ValueError(\n        f\"OLD size must be positive: {size}\"\n    )\n",
            "NEW size must be positive:",
        ),
        (
            "the text after a value the reader cannot name",
            "    raise ValueError(\n        f\"{type(size)} OLD size must be positive\"\n    )\n",
            "NEW size must be positive",
        ),
        (
            "the text before a character a pattern reads differently",
            "    raise ValueError(\n        \"OLD size must be positive (not zero)\"\n    )\n",
            "NEW size must be positive",
        ),
        (
            "a long text, cut at a word end",
            "    raise ValueError(\n        \"OLD size must be positive, or zero for no limit at all here\"\n    )\n",
            "NEW size must be positive, or zero for no limit at",
        ),
        (
            "a long text whose change is past the cut",
            "    raise ValueError(\n        \"size must be positive, or zero for no limit at all when OLD\"\n    )\n",
            "be positive, or zero for no limit at all when NEW",
        ),
        (
            "a changed line inside a triple-quoted text",
            "    raise ValueError(\n        \"\"\"size must\n        be at OLD ten\n        or more\"\"\"\n    )\n",
            "be at NEW ten",
        ),
        (
            "the last line of a triple-quoted text",
            "    raise ValueError(\n        \"\"\"size must\n        be at least OLD items\"\"\"\n    )\n",
            "be at least NEW items",
        ),
        (
            "the changed line of a longer message",
            "    raise ValueError(\n        f\"unchanged leading text: {size} \"\n        \"OLD size must be positive\"\n    )\n",
            "NEW size must be positive",
        ),
    ] {
        let source = owner(tail);
        let open = finding(&source, TYPE_ONLY)?;
        assert_eq!(open["classification"], "weakly_exposed", "{name}");
        assert_eq!(
            named_checks(&open),
            [format!("raises ValueError matching \"{text}\"")],
            "{name}: {open}"
        );
        let followed = TYPE_ONLY.replace(
            "raises(ValueError)",
            &format!("raises(ValueError, match=\"{text}\")"),
        );
        assert_eq!(class_of(&source, &followed)?, "exposed", "{name}");
    }
    Ok(())
}

/// The named text must be the text that changed. When only a character that a
/// pattern reads differently changed, no plain text separates the versions.
#[test]
fn text_the_edit_kept_is_not_named() -> Result<(), String> {
    for (name, tail) in [
        (
            "the change is past the plain text",
            "    raise ValueError(\n        \"size must be positive (OLD)\"\n    )\n",
        ),
        (
            "too short to tell messages apart",
            "    raise ValueError(\n        \"OLD\"\n    )\n",
        ),
        (
            "a local set two statements earlier",
            "    msg = \"OLD size must be positive\"\n    size = 0\n    raise ValueError(msg)\n",
        ),
    ] {
        let source = format!("def limit(size):\n    if size:\n        return 1\n{tail}");
        let open = finding(&source, TYPE_ONLY)?;
        assert_eq!(open["classification"], "weakly_exposed", "{name}");
        assert!(
            named_checks(&open)
                .iter()
                .all(|check| !check.contains("matching")),
            "{name}: {open}"
        );
    }
    Ok(())
}

/// `.` in `match=` finds any character, so a text that differs from the old
/// message only there passes on both versions.
#[test]
fn a_changed_period_is_named_only_when_the_old_message_does_not_match() -> Result<(), String> {
    let source = "def limit(size):\n    if size:\n        return 1\n    msg = \"needs OLD\"\n    raise ValueError(msg)\n";
    for (old, new, named) in [
        ("version 3,11 or later", "version 3.11 or later", false),
        ("at least ten!", "at least ten.", false),
        ("at least ten", "at least ten.", true),
        ("at least ten.", "at least two.", true),
    ] {
        let open = finding_for_edit(&source.replace("OLD", old), old, new, TYPE_ONLY)?;
        assert_eq!(open["classification"], "weakly_exposed", "{new}");
        let expected = format!("raises ValueError matching \"needs {new}\"");
        assert_eq!(
            named_checks(&open).contains(&expected),
            named,
            "{old} -> {new}: {open}"
        );
        if !named {
            assert!(!open.to_string().contains("matching \\\""), "{new}: {open}");
        }
    }
    Ok(())
}
