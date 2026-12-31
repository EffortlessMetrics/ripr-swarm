//! #22006: a changed Python `raise` that no test checks gets a guided repair
//! that adds a new test beside a related one.
//!
//! The start is offered only when the named check would close the finding: it
//! fails on the code before the edit, passes on the code after it, and no test
//! checks the raise yet. Each refused case below breaks one of those.

#![cfg(feature = "lang-python")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

struct TempRoot(PathBuf);

impl Drop for TempRoot {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

const TESTS: &str =
    "from shop.core import area\n\n\ndef test_area():\n    assert area(2, 3) == 6\n";
const OLD: &str = "raise ValueError(\"width is below zero\")";
const NEW: &str = "raise TypeError(\"width is below zero\")";

/// `area` with one guard clause that runs `statement`.
fn guarded(statement: &str) -> String {
    format!("def area(w, h):\n    if w < 0:\n        {statement}\n    return w * h\n")
}

struct Case<'a> {
    base: String,
    head: String,
    tests: &'a str,
    /// Files both commits hold.
    extra: &'a [(&'a str, &'a str)],
}

impl Default for Case<'_> {
    fn default() -> Self {
        Self {
            base: guarded(OLD),
            head: guarded(NEW),
            tests: TESTS,
            extra: &[],
        }
    }
}

fn write(root: &Path, relative: &str, text: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("mkdir {relative}: {error}"))?;
    }
    std::fs::write(&path, text).map_err(|error| format!("write {relative}: {error}"))
}

fn repository(case: &Case<'_>) -> Result<(TempRoot, PathBuf), String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-22006-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let guard = TempRoot(dir.clone());
    let root = dir.join("repo");
    write(
        &root,
        "pyproject.toml",
        "[project]\nname = \"shop\"\nversion = \"0.1.0\"\n\n[tool.pytest.ini_options]\ntestpaths = [\"tests\"]\n",
    )?;
    write(&root, "shop/__init__.py", "")?;
    write(&root, "shop/core.py", &case.base)?;
    write(&root, "tests/test_core.py", case.tests)?;
    for (file, text) in case.extra {
        write(&root, file, text)?;
    }
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    for (key, value) in [
        ("core.autocrlf", "false"),
        ("commit.gpgsign", "false"),
        ("user.name", "fixture"),
        ("user.email", "fixture@example.invalid"),
    ] {
        fixture_git_ok(&root, &["config", key, value])?;
    }
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    write(&root, "shop/core.py", &case.head)?;
    fixture_git_ok(&root, &["commit", "-q", "-am", "edit"])?;
    Ok((guard, root))
}

fn ripr(root: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))
}

fn combined(output: &Output) -> String {
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    text
}

/// The findings on the changed `raise`, and the gap id the check starts.
fn check(root: &Path) -> Result<(serde_json::Value, String), String> {
    let json = ripr(
        root,
        &[
            "check", "--root", ".", "--base", "HEAD~1", "--format", "json",
        ],
    )?;
    let report: serde_json::Value = serde_json::from_slice(&json.stdout)
        .map_err(|error| format!("check JSON: {error}\n{}", combined(&json)))?;
    let finding = report["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|finding| finding["probe"]["family"] == "error_path")
        .cloned()
        .ok_or_else(|| format!("no finding on the raise:\n{report:#}"))?;
    let human = ripr(root, &["check", "--root", ".", "--base", "HEAD~1"])?;
    Ok((finding, combined(&human)))
}

/// The before phase of the repair for `finding`.
fn start(root: &Path, finding: &serde_json::Value) -> Result<Output, String> {
    let gap = finding["canonical_gap_id"]
        .as_str()
        .ok_or_else(|| format!("finding has no gap id:\n{finding:#}"))?;
    ripr(
        root,
        &[
            "agent", "repair", "--gap-id", gap, "--base", "HEAD~1", "--root", ".", "--phase",
            "before",
        ],
    )
}

/// The start is offered, and following it closes the finding.
fn closes(label: &str, case: &Case<'_>, test: &str) -> Result<(), String> {
    let (_guard, root) = repository(case)?;
    let (finding, human) = check(&root)?;
    let card = &finding["python_repair_card"];
    let wants = |name: &str, found: &serde_json::Value, wanted: &str| {
        if found.as_str() == Some(wanted) {
            return Ok(());
        }
        Err(format!(
            "{label}: {name} is {found}, not `{wanted}`:\n{finding:#}"
        ))
    };
    wants("class", &finding["classification"], "weakly_exposed")?;
    wants("repair_action", &card["repair_action"], "add_new_test")?;
    // The new test has no node yet, so the command runs its file.
    wants(
        "verify command",
        &card["verify"]["command"],
        "python -m pytest tests/test_core.py",
    )?;
    if !card["suggested_location"]["pytest_node_id"].is_null() {
        return Err(format!("{label}: the card still names a node:\n{card:#}"));
    }
    if !human.contains("Add a new test beside: test_") {
        return Err(format!(
            "{label}: check does not ask for a new test:\n{human}"
        ));
    }
    let assertion = card["suggested_assertion"]
        .as_str()
        .and_then(|text| text.strip_suffix(" ..."))
        .ok_or_else(|| format!("{label}: no assertion shape:\n{card:#}"))?;
    let before = start(&root, &finding)?;
    if !before.status.success() {
        return Err(format!("{label}: before phase:\n{}", combined(&before)));
    }
    let asks = "in tests/test_core.py; leave production code and existing tests unchanged";
    if !combined(&before).contains("  add one new test beside `test_")
        || !combined(&before).contains(asks)
    {
        return Err(format!(
            "{label}: the start does not ask for a new test:\n{}",
            combined(&before)
        ));
    }
    write(
        &root,
        "tests/test_core.py",
        &format!(
            "import pytest\n{}\n\n{}",
            case.tests,
            test.replace("ASSERTION", assertion)
        ),
    )?;
    fixture_git_ok(&root, &["commit", "-q", "-am", "new test"])?;
    let after = ripr(&root, &["continue", "--root", "."])?;
    let after_text = combined(&after);
    if !after.status.success()
        || !after_text.contains("closed: weakly_exposed -> exposed")
        || after_text.contains("written for `")
    {
        return Err(format!("{label}: the repair did not close:\n{after_text}"));
    }
    Ok(())
}

/// The finding stays, and no surface starts a repair for it.
fn refuses(label: &str, case: &Case<'_>) -> Result<(), String> {
    let (_guard, root) = repository(case)?;
    let (finding, human) = check(&root)?;
    let gap = finding["canonical_gap_id"].as_str().unwrap_or("no gap id");
    if finding["python_repair_card"]["repair_action"] == "add_new_test"
        || human.contains(&format!("--gap-id {gap}"))
        || human.contains(&format!("--gap-id '{gap}'"))
    {
        return Err(format!("{label}: a repair is offered:\n{human}"));
    }
    if finding["canonical_gap_id"].is_string() && start(&root, &finding)?.status.success() {
        return Err(format!("{label}: the before phase starts"));
    }
    Ok(())
}

/// As [`refuses`], for code whose dead raise may get no finding at all.
fn refuses_or_silent(label: &str, case: &Case<'_>) -> Result<(), String> {
    let (_guard, root) = repository(case)?;
    let json = ripr(
        &root,
        &[
            "check", "--root", ".", "--base", "HEAD~1", "--format", "json",
        ],
    )?;
    let text = combined(&json);
    if !text.contains("\"findings\"") || text.contains("\"add_new_test\"") {
        return Err(format!("{label}: a repair is offered:\n{text}"));
    }
    Ok(())
}

const NEW_TEST: &str = "def test_area_below_zero():\n    ASSERTION\n        area(-1, 2)\n";

#[test]
fn a_changed_raise_no_test_checks_closes_with_the_new_test() -> Result<(), String> {
    closes("another type", &Case::default(), NEW_TEST)?;
    closes(
        "another message",
        &Case {
            head: guarded("raise ValueError(\"width must not be negative\")"),
            ..Case::default()
        },
        NEW_TEST,
    )?;
    closes(
        "single quotes",
        &Case {
            head: guarded("raise ValueError('width must not be negative')"),
            ..Case::default()
        },
        NEW_TEST,
    )
}

/// The style of humanize's `clamp`: a local holds the message, and the edit
/// changes the class and the text.
#[test]
fn a_message_held_in_a_local_closes_with_the_new_test() -> Result<(), String> {
    let ending = |statements: &str| {
        format!(
            "def area(w, h):\n    if str(h).isdigit():\n        return w * h\n    {statements}\n"
        )
    };
    closes(
        "a local on the line before the raise",
        &Case {
            base: ending(
                "msg = (\n        \"Invalid width. It must be \"\n        \"zero or more.\"\n    )\n    raise ValueError(msg)",
            ),
            head: ending("msg = \"width is below zero\"\n    raise TypeError(msg)"),
            ..Case::default()
        },
        "def test_area_without_a_height():\n    ASSERTION\n        area(2, None)\n",
    )
}

/// A condition reads the local too, so the edit sends another input to the
/// raise: one that met Python's own error before.
#[test]
fn no_start_when_a_condition_reads_the_changed_local() -> Result<(), String> {
    let checked = "    if h == \"bad\" and msg == \"strict\":\n        msg = \"width is below zero\"\n        raise CLASS(msg)\n    return w * h\n";
    let literal = checked.replace("(msg)", "(\"width is below zero\", msg)");
    let set = "    msg = \"MODE\"\n";
    let after_a_raise =
        format!("    if w == \"neg\":\n        raise LookupError(\"negative\")\n{set}");
    let in_a_loop = "    msg = \"\"\n    for item in [h, h]:\n        if msg == \"strict\":\n            msg = \"width is below zero\"\n            raise CLASS(msg)\n        msg = \"MODE\"\n    return w * h\n";
    let caught = "    try:\n        if h == \"bad\":\n            msg = \"MODE\"\n            raise LookupError(msg)\n    except LookupError:\n        if msg == \"strict\":\n            msg = \"width is below zero\"\n            raise CLASS(msg)\n    return w * h\n";
    for (label, body) in [
        ("set at the start", format!("{set}{checked}")),
        ("the raise shows a literal", format!("{set}{literal}")),
        (
            "set after another raise",
            format!("{after_a_raise}{checked}"),
        ),
        ("set in a loop", in_a_loop.to_string()),
        ("shown by a raise that is caught", caught.to_string()),
        (
            "the text of a raise that is caught",
            caught
                .replace(
                    "            msg = \"MODE\"\n            raise LookupError(msg)",
                    "            raise LookupError(\"MODE\")",
                )
                .replace("except LookupError:", "except LookupError as error:")
                .replace("if msg ==", "if str(error) =="),
        ),
    ] {
        let with = |mode: &str, class: &str| {
            format!("def area(w, h):\n{body}")
                .replace("MODE", mode)
                .replace("CLASS", class)
        };
        refuses(
            label,
            &Case {
                base: with("loose", "ValueError"),
                head: with("strict", "TypeError"),
                ..Case::default()
            },
        )?;
    }
    let start = "def area(w, h):\n    msg = \"strict\"\n";
    for (label, before, after) in [
        (
            "a removed text after another changed raise",
            "    if w == \"neg\":\n        raise LookupError(\"negative\")\n    msg = \"loose\"\n",
            "    if w == \"neg\":\n        raise LookupError(\"below\")\n",
        ),
        (
            "a removed text above a raise on one line with its test",
            "    msg = \"loose\"\n    if w == \"neg\": raise LookupError(\"negative\")\n",
            "    if w == \"neg\": raise LookupError(\"negative\")\n",
        ),
    ] {
        refuses(
            label,
            &Case {
                base: format!("{start}{before}{checked}").replace("CLASS", "ValueError"),
                head: format!("{start}{after}{checked}").replace("CLASS", "TypeError"),
                ..Case::default()
            },
        )?;
    }
    let guarded_twice = |raised: &str| {
        format!(
            "def area(w, h):\n    if h != 3:\n        if h == \"x\":\n            w = 1\n{raised}\n    return w * h\n"
        )
    };
    refuses(
        "the raise moved out of its test",
        &Case {
            base: guarded_twice("            raise ValueError(\"width is below zero\")"),
            head: guarded_twice("        raise TypeError(\"width is below zero\")"),
            ..Case::default()
        },
    )?;
    refuses(
        "a removed text after another raise",
        &Case {
            base: format!("def area(w, h):\n    msg = \"strict\"\n{after_a_raise}{checked}")
                .replace("MODE", "loose")
                .replace("CLASS", "ValueError"),
            head: format!("def area(w, h):\n    msg = \"strict\"\n{after_a_raise}{checked}")
                .replace(set, "")
                .replace("CLASS", "TypeError"),
            ..Case::default()
        },
    )
}

/// The message is the raise's own text, whatever a comment beside it says.
#[test]
fn a_text_beside_a_value_and_a_comment_closes_with_the_new_test() -> Result<(), String> {
    closes(
        "a text beside a value and a comment",
        &Case {
            head: guarded("raise TypeError(f\"width is negative\", w)  # was \"below zero\""),
            ..Case::default()
        },
        NEW_TEST,
    )
}

/// A project class that adds nothing shows its message like a builtin.
#[test]
fn a_project_exception_closes_with_the_new_test() -> Result<(), String> {
    let class = "class SizeError(Exception):\n    \"\"\"A size that cannot be.\"\"\"\n\n\n";
    closes(
        "project exception",
        &Case {
            base: format!("{class}{}", guarded(OLD)),
            head: format!(
                "{class}{}",
                guarded("raise SizeError(\"width is below zero\")")
            ),
            tests: "from shop.core import SizeError, area\n\n\ndef test_area():\n    assert area(2, 3) == 6\n",
            ..Case::default()
        },
        NEW_TEST,
    )
}

/// The named check would pass on the old code too, or could not pass on the
/// new code.
#[test]
fn no_start_when_the_named_check_cannot_tell_the_versions_apart() -> Result<(), String> {
    let with = |prefix: &str, old: &str, new: &str| Case {
        base: format!("{prefix}{}", guarded(old)),
        head: format!("{prefix}{}", guarded(new)),
        ..Case::default()
    };
    refuses(
        "the new class covers the old one",
        &with(
            "",
            "raise KeyError(\"width is below zero\")",
            "raise LookupError(\"width is below zero\")",
        ),
    )?;
    refuses(
        "the new class is an alias of the old one",
        &with(
            "SizeError = ValueError\n\n\n",
            OLD,
            "raise SizeError(\"width is below zero\")",
        ),
    )?;
    refuses(
        "the message was built from a constant",
        &with(
            "TEXT = \"width is below zero\"\n\n\n",
            "raise ValueError(TEXT)",
            OLD,
        ),
    )?;
    refuses(
        "the message was split over two literals",
        &with("", "raise ValueError(\"width \" + \"is below zero\")", OLD),
    )?;
    refuses(
        "the old message holds the new one",
        &with(
            "",
            "raise ValueError(\"the width is below zero here\")",
            OLD,
        ),
    )?;
    refuses(
        "the class rewrites its message",
        &with(
            "class SizeError(Exception):\n    def __str__(self):\n        return \"size\"\n\n\n",
            OLD,
            "raise SizeError(\"width is below zero\")",
        ),
    )?;
    refuses(
        "the message starts with two dots",
        &with("", OLD, "raise TypeError(\"..width is below zero\")"),
    )?;
    refuses(
        "the message holds a pattern",
        &with("", OLD, "raise ValueError(\"width (w) is below zero\")"),
    )?;
    for (old, new) in [
        ("width is below", "width.is below"),
        ("width is below ", "width is below."),
        ("width'is below", "width.is below"),
    ] {
        refuses(
            &format!("`{new}` as a pattern matches `{old}`"),
            &with(
                "",
                &format!("raise ValueError(\"{old}\")"),
                &format!("raise ValueError(\"{new}\")"),
            ),
        )?;
    }
    for new in [
        "raise TypeError()  # was \"width is negative\"",
        "raise TypeError(w)  # was \"width is negative\"",
        "raise TypeError(\"width is %d\" % w)",
        "raise TypeError(str(\"width is negative\").upper())",
    ] {
        refuses(&format!("`{new}` shows another text"), &with("", OLD, new))?;
    }
    refuses(
        "a second raise shows the same message",
        &Case {
            base: guarded(OLD).replace(
                "    return",
                "    if h < 0:\n        raise TypeError(\"width is below zero\")\n    return",
            ),
            head: guarded(NEW).replace(
                "    return",
                "    if h < 0:\n        raise TypeError(\"width is below zero\")\n    return",
            ),
            ..Case::default()
        },
    )?;
    for (label, new, second) in [
        (
            "an f-string",
            NEW,
            "TypeError(\"width is \" f\"below zero\")",
        ),
        (
            "two lines with a comment",
            NEW,
            "TypeError(\n            \"width is \"  # keep\n            \"below zero\"\n        )",
        ),
        ("an escape", NEW, "TypeError(\"width\\x20is below zero\")"),
        ("a sum", NEW, "TypeError(\"width is \" + \"below zero\")"),
        (
            "a sum that starts with a value",
            NEW,
            "TypeError(\"box \" + str(h) + \": width is \" + \"below zero\")",
        ),
        (
            "an escape that a dot matches",
            "raise TypeError(\"width.is below zero\")",
            "TypeError(\"width\\x20is below zero\")",
        ),
    ] {
        let two = |first: &str| {
            guarded(first).replace(
                "    return",
                &format!("    if h < 0:\n        raise {second}\n    return"),
            )
        };
        refuses(
            &format!("a second raise shows the message through {label}"),
            &Case {
                base: two(OLD),
                head: two(new),
                ..Case::default()
            },
        )?;
    }
    refuses(
        "the check moved here from a helper",
        &Case {
            base: format!(
                "def check(w):\n    if w < 0:\n        {OLD}\n\n\ndef area(w, h):\n    check(w)\n    return w * h\n"
            ),
            head: format!(
                "def check(w):\n    if w < 0:\n        {OLD}\n\n\n{}",
                guarded(OLD)
            ),
            ..Case::default()
        },
    )
}

/// The raise does not end the call.
#[test]
fn no_start_when_the_raise_does_not_leave_the_function() -> Result<(), String> {
    let caught = |statement: &str| {
        format!(
            "def area(w, h):\n    try:\n        if w < 0:\n            {statement}\n    except Exception:\n        return 0\n    return w * h\n"
        )
    };
    refuses(
        "caught in the function",
        &Case {
            base: caught(OLD),
            head: caught(NEW),
            ..Case::default()
        },
    )?;
    let decorated = |statement: &str| {
        format!(
            "import functools\n\n\ndef quiet(call):\n    @functools.wraps(call)\n    def run(*args):\n        try:\n            return call(*args)\n        except Exception:\n            return None\n    return run\n\n\n@quiet\n{}",
            guarded(statement)
        )
    };
    refuses(
        "caught by a decorator",
        &Case {
            base: decorated(OLD),
            head: decorated(NEW),
            ..Case::default()
        },
    )
}

/// Some test may check the raise already, in a form ripr does not credit.
#[test]
fn no_start_when_a_test_may_already_check_the_raise() -> Result<(), String> {
    let tests = |more: &str| format!("import pytest\n{TESTS}\n\n{more}");
    for (label, more) in [
        (
            "try and except",
            "def test_bad():\n    try:\n        area(-1, 2)\n    except TypeError:\n        return\n    assert False\n",
        ),
        (
            "a helper that expects the raise",
            "def bad(call):\n    with pytest.raises(TypeError):\n        call()\n\n\ndef test_bad():\n    bad(lambda: area(-1, 2))\n",
        ),
        (
            "a helper that makes the call",
            "def call():\n    return area(-1, 2)\n\n\ndef test_bad():\n    with pytest.raises(TypeError):\n        call()\n",
        ),
        (
            "a table that names the function",
            "BAD = [(area, -1, 2)]\n\n\ndef test_bad():\n    for run, w, h in BAD:\n        with pytest.raises(TypeError):\n            run(w, h)\n",
        ),
        (
            "another test of the message",
            "def test_text():\n    assert \"width is below zero\"\n",
        ),
    ] {
        let tests = tests(more);
        refuses(
            label,
            &Case {
                tests: &tests,
                ..Case::default()
            },
        )?;
    }
    refuses(
        "a test of a caller",
        &Case {
            extra: &[
                (
                    "shop/plan.py",
                    "from shop.core import area\n\n\ndef plan(w):\n    return area(w, 1)\n",
                ),
                (
                    "tests/test_plan.py",
                    "import pytest\nfrom shop.plan import plan\n\n\ndef test_plan():\n    with pytest.raises(TypeError):\n        plan(-1)\n",
                ),
            ],
            ..Case::default()
        },
    )?;
    refuses(
        "a caller that handles the old type",
        &Case {
            extra: &[
                (
                    "shop/plan.py",
                    "from shop.core import area as size\n\n\ndef plan(w):\n    try:\n        return size(w, 1)\n    except ValueError:\n        return 0\n",
                ),
                (
                    "tests/test_plan.py",
                    "from shop.plan import plan\n\n\ndef test_plan():\n    assert plan(-1) == 0\n",
                ),
            ],
            ..Case::default()
        },
    )
}

/// The old raise showed the same type and message without holding it on its
/// own line, or another raise did.
#[test]
fn no_start_when_the_old_code_may_show_the_same_error() -> Result<(), String> {
    let below = "raise ValueError(\"width is below zero\")";
    for (label, prefix, old, new) in [
        (
            "the old class builds the message",
            "class Low(ValueError):\n    def __init__(self):\n        super().__init__(\"width is \" + \"below zero\")\n\n\n",
            "raise Low()",
            below,
        ),
        (
            "the old class adds to the message",
            "class Low(ValueError):\n    def __init__(self, what):\n        super().__init__(what + \" below zero\")\n\n\n",
            "raise Low(\"width is\")",
            below,
        ),
        (
            "the old raise is a stored instance",
            "LOW = ValueError(\"width is below zero\")\n\n\n",
            "raise LOW",
            below,
        ),
        (
            "the old message is joined and holds an escape",
            "",
            "raise ValueError(\"width is\" + \"\\x20below zero\")",
            below,
        ),
        (
            "a method sets the text of the class",
            "class Low(Exception):\n    pass\n\n\nLow.__str__ = lambda self: \"low\"\n\n\n",
            OLD,
            "raise Low(\"width is below zero\")",
        ),
    ] {
        refuses(
            label,
            &Case {
                base: format!("{prefix}{}", guarded(old)),
                head: format!("{prefix}{}", guarded(new)),
                ..Case::default()
            },
        )?;
    }
    // The guard moves to the input for which a helper raised the same error.
    let helped = |guard: &str, raise: &str| {
        format!(
            "from shop.mul import mul\n\n\ndef area(w, h):\n    if {guard}:\n        {raise}\n    return mul(w, h)\n"
        )
    };
    refuses(
        "a helper raises the same error",
        &Case {
            base: helped("w < 0", OLD),
            head: helped("h < 0", NEW),
            extra: &[(
                "shop/mul.py",
                "def mul(w, h):\n    if h < 0:\n        raise TypeError(\"width is below zero\")\n    return w * h\n",
            )],
            ..Case::default()
        },
    )
}

/// No call can reach the raise, or the function under test is another one.
#[test]
fn no_start_when_no_call_reaches_the_raise() -> Result<(), String> {
    for (label, before, after) in [
        (
            "both branches return",
            "def area(w, h):\n    if w < 0:\n        return 0\n    else:\n        return w * h\n    ",
            "\n",
        ),
        (
            "every case returns",
            "def area(w, h):\n    match (w):\n        case 0:\n            return 0\n        case _:\n            return w * h\n    ",
            "\n",
        ),
        (
            "an endless loop",
            "def area(w, h):\n    while True:\n        if w > 0:\n            return w * h\n        w += 1\n    ",
            "\n",
        ),
        (
            "a try that returns",
            "def area(w, h):\n    try:\n        return w * h\n    except TypeError:\n        return 0\n    ",
            "\n",
        ),
        (
            "an exit",
            "import sys\n\n\ndef area(w, h):\n    if w < 0:\n        sys.exit(2)\n        ",
            "\n    return w * h\n",
        ),
        (
            "a constant test",
            "def area(w, h):\n    if False:\n        ",
            "\n    return w * h\n",
        ),
        (
            "a test that already left",
            "def area(w, h):\n    if w < 0:\n        return 0\n    if w < 0:\n        ",
            "\n    return w * h\n",
        ),
        (
            "a compiled twin",
            "def area(w, h):\n    if w < 0:\n        ",
            "\n    return w * h\n\n\ntry:\n    from shop.fast import area\nexcept ImportError:\n    pass\n",
        ),
        (
            "a later definition",
            "def area(w, h):\n    if w < 0:\n        ",
            "\n    return w * h\n\n\ndef area(w, h):\n    return w * h\n",
        ),
        (
            "a parameter named like the class",
            "def area(w, h, TypeError=RuntimeError):\n    if w < 0:\n        ",
            "\n    return w * h\n",
        ),
    ] {
        refuses_or_silent(
            label,
            &Case {
                base: format!("{before}{OLD}{after}"),
                head: format!("{before}{NEW}{after}"),
                ..Case::default()
            },
        )?;
    }
    Ok(())
}

/// The function is reached without its name standing beside the check.
#[test]
fn no_start_when_the_function_is_reached_another_way() -> Result<(), String> {
    let import = "import pytest\nfrom shop.core import area\n\n\n";
    let first = "def test_area():\n    assert area(2, 3) == 6\n\n\n";
    let rejects =
        "def rejects(call, *args):\n    with pytest.raises(TypeError):\n        call(*args)\n\n\n";
    let production: [(&str, &str, &str); 5] = [
        (
            "a constructor",
            "class Plan:\n    def __init__(self, w):\n        self.size = area(w, 1)\n",
            "def test_plan():\n    with pytest.raises(TypeError):\n        Plan(-1)\n",
        ),
        (
            "an operator",
            "class Plan:\n    def __init__(self, w):\n        self.w = w\n\n    def __mul__(self, h):\n        return area(self.w, h)\n",
            "def test_plan():\n    with pytest.raises(TypeError):\n        Plan(-1) * 2\n",
        ),
        (
            "a registered handler",
            "ROUTES = {}\n\n\ndef route(path):\n    def keep(call):\n        ROUTES[path] = call\n        return call\n    return keep\n\n\ndef Plan(path, w):\n    try:\n        return 200, ROUTES[path](w)\n    except TypeError:\n        return 422, None\n\n\n@route(\"/size\")\ndef show(w):\n    return area(w, 1)\n",
            "def test_plan():\n    assert Plan(\"/size\", -1)[0] == 422\n",
        ),
        (
            "a stored function",
            "class Plan:\n    def setup(self):\n        self.op = area\n        return self\n",
            "def test_plan():\n    with pytest.raises(TypeError):\n        Plan().setup().op(-1, 2)\n",
        ),
        (
            "a framework method",
            "class Base:\n    def run(self, w):\n        with pytest_free(TypeError):\n            self.step(w)\n        return None\n\n\nclass Plan(Base):\n    def step(self, w):\n        return area(w, 1)\n",
            "def test_plan():\n    assert Plan().run(-1) is None\n",
        ),
    ];
    for (label, module, test) in production {
        let module = format!("from shop.core import area\n\n\n{module}");
        let test = format!("import pytest\nfrom shop.plan import Plan\n\n\n{test}");
        refuses(
            label,
            &Case {
                extra: &[("shop/plan.py", &module), ("tests/test_plan.py", &test)],
                ..Case::default()
            },
        )?;
    }
    for (label, more) in [
        (
            "a helper given the function",
            format!("{rejects}def test_low():\n    rejects(area, -1, 2)\n"),
        ),
        (
            "a setup method",
            "class TestArea:\n    def setup_method(self):\n        self.call = area\n\n    def test_low(self):\n        with pytest.raises(TypeError):\n            self.call(-1, 2)\n".to_string(),
        ),
        (
            "a name in a list",
            "from shop import core\n\n\n@pytest.mark.parametrize(\"name\", [\n    \"area\",\n])\ndef test_low(name):\n    with pytest.raises(TypeError):\n        getattr(core, name)(-1, 2)\n".to_string(),
        ),
        (
            "every function of the module",
            "from shop import core\n\n\ndef test_low():\n    for name in dir(core):\n        if name[0] != \"_\":\n            with pytest.raises(TypeError):\n                getattr(core, name)(-1, 2)\n".to_string(),
        ),
    ] {
        let tests = format!("{import}{first}{more}");
        refuses(
            label,
            &Case {
                tests: &tests,
                ..Case::default()
            },
        )?;
    }
    let other = "from helpers import rejects\nfrom shop.core import area\n\n\ndef test_low():\n    rejects(area, -1, 2)\n";
    let helper = format!("import pytest\n\n\n{rejects}");
    refuses(
        "a helper in another file",
        &Case {
            extra: &[("tests/helpers.py", &helper), ("tests/test_low.py", other)],
            ..Case::default()
        },
    )
}

/// A plain caller, a benchmark and prose do not stop the start.
#[test]
fn harmless_uses_of_the_function_keep_the_start() -> Result<(), String> {
    let documented = |statement: &str| {
        guarded(statement).replace(
            "    if w",
            "    \"\"\"The area.\n\n    >>> area(2, 3)\n    6\n    \"\"\"\n    if w",
        )
    };
    closes(
        "harmless uses",
        &Case {
            base: documented(OLD),
            head: documented(NEW),
            extra: &[
                (
                    "shop/plan.py",
                    "\"\"\"Plans built on area.\"\"\"\n\nfrom shop.core import area\n\n__all__ = [\n    \"area\",\n    \"plan\",\n]\n\n\ndef plan(w):\n    \"\"\"Call area once.\"\"\"\n    return area(w, 1)  # area is cheap\n",
                ),
                (
                    "tests/test_speed.py",
                    "from shop.core import area\n\n\ndef test_speed(benchmark):\n    benchmark(area, 2, 3)\n",
                ),
                (
                    "tests/test_plan.py",
                    "from shop.plan import plan\n\n\ndef test_plan():\n    assert plan(2) == 2\n",
                ),
            ],
            ..Case::default()
        },
        NEW_TEST,
    )
}

/// An input that reaches the raise now may have met the same error before:
/// Python's own, or one a helper builds.
#[test]
fn no_start_when_the_way_to_the_raise_changed() -> Result<(), String> {
    let version = |statement: &str| {
        format!(
            "import sys\n\n\n{}",
            guarded(statement).replace("w < 0", "sys.version_info < (3, 6)")
        )
    };
    for (label, base, head) in [
        (
            "an added guard",
            "def area(w, h):\n    return w * h\n".to_string(),
            guarded(NEW),
        ),
        (
            "a guard that repeats the error of Python",
            "def area(w, h):\n    return w * h / h\n".to_string(),
            "def area(w, h):\n    if h == 0:\n        raise ZeroDivisionError(\"division by zero\")\n    return w * h / h\n"
                .to_string(),
        ),
        (
            "a changed condition",
            guarded(OLD),
            guarded(NEW).replace("w < 0", "w < 1"),
        ),
        (
            "a changed table of allowed values",
            guarded(OLD).replace("w < 0", "w not in (\n        \"m\",\n        \"in\",\n    )"),
            guarded(NEW).replace("w < 0", "w not in (\n        \"m\",\n    )"),
        ),
        ("a raise for another Python", version(OLD), version(NEW)),
        (
            "a helper that raised the same error before",
            format!(
                "def width(w):\n    if w < 0:\n        raise TypeError(\"width is \" + \"below \" + \"zero\")\n    return w\n\n\n{}",
                guarded(OLD).replace("if w < 0", "if width(w) < 0")
            ),
            format!(
                "def width(w):\n    return w\n\n\n{}",
                guarded(NEW).replace("if w < 0", "if width(w) < 0")
            ),
        ),
        (
            "an alias that becomes a class",
            format!("SizeError = TypeError\n\n\n{}", guarded(NEW)),
            format!(
                "class SizeError(TypeError):\n    pass\n\n\n{}",
                guarded("raise SizeError(\"width is below zero\")")
            ),
        ),
    ] {
        refuses_or_silent(
            label,
            &Case {
                base,
                head,
                ..Case::default()
            },
        )?;
    }
    Ok(())
}

/// A test may check the raise in a way that shows only outside the code that
/// names the function.
#[test]
fn no_start_when_something_else_runs_the_function() -> Result<(), String> {
    let low = "import pytest\nfrom shop.core import area\n\n\ndef test_low():\n    with pytest.raises(TypeError):\n        area(-1, 2)\n";
    let cases: [(&str, &[(&str, &str)]); 13] = [
        (
            "a renamed fixture",
            &[
                (
                    "tests/conftest.py",
                    "import pytest\n\n\n@pytest.fixture(name='rejects')\ndef _rejects():\n    def run(call, *args):\n        with pytest.raises(TypeError):\n            call(*args)\n    return run\n",
                ),
                (
                    "tests/test_low.py",
                    "from shop.core import area\n\n\ndef test_low(rejects):\n    rejects(area, -1, 2)\n",
                ),
            ],
        ),
        (
            "a parametrized runner",
            &[
                (
                    "tests/strict.py",
                    "import pytest\n\n\ndef strict(call, *args):\n    with pytest.raises(TypeError):\n        call(*args)\n",
                ),
                (
                    "tests/test_low.py",
                    "import pytest\nfrom shop.core import area\nfrom strict import strict\n\n\n@pytest.mark.parametrize(\"benchmark\", [strict])\ndef test_low(benchmark):\n    benchmark(area, -1, 2)\n",
                ),
            ],
        ),
        (
            "a dispatcher that adds a prefix",
            &[
                (
                    "shop/cli.py",
                    "from shop import core\n\n\ndef dispatch(name, *args):\n    return getattr(core, \"a\" + name)(*args)\n",
                ),
                (
                    "tests/test_low.py",
                    "import pytest\nfrom shop.cli import dispatch\n\n\ndef test_low():\n    with pytest.raises(TypeError):\n        dispatch(\"rea\", -1, 2)\n",
                ),
            ],
        ),
        (
            "a script without an extension",
            &[
                (
                    "bin/size",
                    "#!/usr/bin/env python3\nimport sys\n\nfrom shop.core import area\n\nprint(area(int(sys.argv[1]), 1))\n",
                ),
                (
                    "tests/test_low.py",
                    "from subprocess import run\n\n\ndef test_low():\n    assert run([\"bin/size\", \"-1\"]).returncode == 1\n",
                ),
            ],
        ),
        (
            "a helper named like a test",
            &[
                (
                    "tests/helpers.py",
                    "from shop.core import area\n\n\ndef test_area_of(w):\n    return area(w, 2)\n",
                ),
                (
                    "tests/test_low.py",
                    "import helpers\nimport pytest\n\n\ndef test_low():\n    with pytest.raises(TypeError):\n        helpers.test_area_of(-1)\n",
                ),
            ],
        ),
        (
            "a dispatcher",
            &[
                (
                    "shop/cli.py",
                    "from shop import core\n\n\ndef dispatch(name, *args):\n    return getattr(core, name)(*args)\n",
                ),
                (
                    "tests/test_low.py",
                    "import pytest\nfrom shop.cli import dispatch\n\n\ndef test_low():\n    with pytest.raises(TypeError):\n        dispatch(\"ar\" + \"ea\", -1, 2)\n",
                ),
            ],
        ),
        (
            "a console script",
            &[(
                "shop/cli.py",
                "import sys\n\nfrom shop.core import area\n\n\ndef size():\n    print(area(int(sys.argv[1]), 1))\n",
            )],
        ),
        (
            "an expected failure from a hook",
            &[
                (
                    "tests/conftest.py",
                    "import pytest\n\n\ndef pytest_collection_modifyitems(items):\n    for item in items:\n        if item.name == \"test_low\":\n            item.add_marker(pytest.mark.xfail(raises=TypeError, strict=True))\n",
                ),
                (
                    "tests/test_low.py",
                    "from shop.core import area\n\n\ndef test_low():\n    area(-1, 2)\n",
                ),
            ],
        ),
        ("a vendored test", &[("tests/vendor/test_low.py", low)]),
        ("a generated test", &[("tests/test_low_generated.py", low)]),
        (
            "a test class with a base",
            &[(
                "tests/test_low.py",
                "from helpers import Checked\nfrom shop.core import area\n\n\nclass TestLow(Checked):\n    def test_low(self):\n        area(-1, 2)\n",
            )],
        ),
        (
            "an import and a use on one line",
            &[(
                "tests/test_low.py",
                "def test_low(rejects):\n    from shop.core import area; rejects(area, -1, 2)\n",
            )],
        ),
        (
            "a use after a string that holds a hash",
            &[(
                "tests/test_low.py",
                "from shop.core import area\n\n\ndef test_low(rejects):\n    note = \"\"\"\n    # one \"\"\"; rejects(area, -1, 2)\n",
            )],
        ),
    ];
    for (label, extra) in cases {
        refuses(
            label,
            &Case {
                extra,
                ..Case::default()
            },
        )?;
    }
    refuses(
        "a package that exports another function",
        &Case {
            tests: "from shop.api import area\n\n\ndef test_area():\n    assert area(2, 3) == 6\n",
            extra: &[
                ("shop/api.py", "from shop.fast import area\n"),
                ("shop/fast.py", "def area(w, h):\n    return w * h\n"),
            ],
            ..Case::default()
        },
    )?;
    refuses(
        "a package that exports the function of another module",
        &Case {
            tests: "from shop.api import area\n\n\ndef test_area():\n    assert area(2, 3) == 6\n",
            extra: &[
                (
                    "shop/api.py",
                    "from shop.core import *\nfrom shop.fast import *\n",
                ),
                ("shop/fast.py", "def area(w, h):\n    return w * h\n"),
            ],
            ..Case::default()
        },
    )
}

/// `csv.writer(value)` calls `value.write`, and no Python file names the call.
#[test]
fn no_start_when_a_library_may_call_the_way_in() -> Result<(), String> {
    let buffer = |statement: &str| {
        format!(
            "class Buffer:\n    def write(self, text):\n        if len(text) > 3:\n            {statement}\n        return len(text)\n"
        )
    };
    let exported = "import csv\n\nimport pytest\nfrom shop.core import Buffer\n\n\ndef test_write():\n    assert Buffer().write(\"abc\") == 3\n\n\ndef test_long():\n    with pytest.raises(TypeError):\n        csv.writer(Buffer()).writerow([\"abcdef\"])\n";
    refuses(
        "the function is a method",
        &Case {
            base: buffer(OLD),
            head: buffer(NEW),
            tests: exported,
            ..Case::default()
        },
    )?;
    let sink = "from shop.core import area\n\n\nclass Sink:\n    def write(self, text):\n        return area(3 - len(text), 1)\n";
    let low = "import csv\n\nimport pytest\nfrom shop.sink import Sink\n\n\ndef test_long():\n    with pytest.raises(TypeError):\n        csv.writer(Sink()).writerow([\"abcdef\"])\n";
    refuses(
        "a method calls the function",
        &Case {
            extra: &[("shop/sink.py", sink), ("tests/test_sink.py", low)],
            ..Case::default()
        },
    )?;
    let fake = "from shop.core import area\n\n\nclass Sink:\n    def write(self, text):\n        return area(3 - len(text), 1)\n";
    let uses_fake = "import csv\n\nimport pytest\nfrom fakes import Sink\n\n\ndef test_long():\n    with pytest.raises(TypeError):\n        csv.writer(Sink()).writerow([\"abcdef\"])\n";
    refuses(
        "a method of a class the tests define calls the function",
        &Case {
            extra: &[("tests/fakes.py", fake), ("tests/test_sink.py", uses_fake)],
            ..Case::default()
        },
    )
}

/// A tool calls a hook by its conventional name, and a template any function
/// of a module it is handed.
#[test]
fn no_start_when_a_tool_may_call_the_way_in() -> Result<(), String> {
    let hook = "from shop.core import area\n\n\ndef includeme(config):\n    config.size = area(config.width, 1)\n";
    let hooked = "import pytest\nfrom loader import include\n\n\ndef test_low():\n    with pytest.raises(TypeError):\n        include(\"shop.routes\", -1)\n";
    refuses(
        "a plugin hook calls the function",
        &Case {
            extra: &[("shop/routes.py", hook), ("tests/test_routes.py", hooked)],
            ..Case::default()
        },
    )?;
    let page = "from shop import core\nfrom shop.engine import template\n\n\ndef page(w):\n    return template(\"size.html\").render(w=w, sizes=core)\n";
    let paged = "import pytest\nfrom shop.page import page\n\n\ndef test_low():\n    with pytest.raises(TypeError):\n        page(-1)\n";
    refuses(
        "a template is handed the module",
        &Case {
            extra: &[("shop/page.py", page), ("tests/test_page.py", paged)],
            ..Case::default()
        },
    )?;
    let direct = "from shop.routes import includeme\n\n\nclass Config:\n    width = 2\n\n\ndef test_includeme():\n    includeme(Config())\n";
    refuses(
        "a plugin hook that a test also calls",
        &Case {
            extra: &[
                ("shop/routes.py", hook),
                ("tests/test_routes.py", hooked),
                ("tests/test_direct.py", direct),
            ],
            ..Case::default()
        },
    )?;
    let helpers = "from shop.core import area\n\n__all__ = [\"area\"]\n";
    let helped = page
        .replace("import core", "import helpers")
        .replace("=core", "=helpers");
    refuses(
        "a template is handed a module that exports the function",
        &Case {
            extra: &[
                ("shop/helpers.py", helpers),
                ("shop/page.py", &helped),
                ("tests/test_page.py", paged),
            ],
            ..Case::default()
        },
    )?;
    let dotted = page
        .replace("from shop import core", "import shop.core")
        .replace("=core", "=shop.core");
    refuses(
        "a template is handed the module by its full name",
        &Case {
            extra: &[("shop/page.py", &dotted), ("tests/test_page.py", paged)],
            ..Case::default()
        },
    )?;
    let hook_owner = |statement: &str| guarded(statement).replace("area(w, h)", "includeme(w, h)");
    refuses(
        "the function is a plugin hook",
        &Case {
            base: hook_owner(OLD),
            head: hook_owner(NEW),
            tests: "from shop.core import includeme\n\n\ndef test_area():\n    assert includeme(2, 3) == 6\n",
            ..Case::default()
        },
    )?;
    let through_module =
        "from shop import core\n\n\ndef test_module():\n    assert core.area(2, 3) == 6\n";
    closes(
        "a test reads the function from the module",
        &Case {
            extra: &[("tests/test_module.py", through_module)],
            ..Case::default()
        },
        NEW_TEST,
    )
}

/// A link inside the checkout is read like its target. One that leads out of
/// it is not opened, so what it holds is unknown.
#[cfg(unix)]
#[test]
fn a_linked_file_is_opened_only_inside_the_checkout() -> Result<(), String> {
    for (name, target, starts) in [
        ("shop/LICENSE", "../pyproject.toml", true),
        ("shop/LICENSE", "../../outside", false),
        ("shop/LICENSE", "/dev/zero", false),
        ("shop/LICENSE", "missing", false),
        ("shop/linked.py", "../../outside", false),
    ] {
        let (_guard, root) = repository(&Case::default())?;
        write(&root, "../outside", "text\n")?;
        std::os::unix::fs::symlink(target, root.join(name))
            .map_err(|error| format!("link {name}: {error}"))?;
        let (finding, _) = check(&root)?;
        let action = &finding["python_repair_card"]["repair_action"];
        if (action == "add_new_test") != starts {
            return Err(format!("{name} -> {target}: the repair is {action}"));
        }
    }
    Ok(())
}

/// What the edit may change beside the raise: comments, blank lines, line ends
/// and a module import.
#[test]
fn an_edit_that_leaves_the_other_code_alone_closes() -> Result<(), String> {
    for (label, base, head) in [
        (
            "comments, blank lines and an import",
            guarded(OLD),
            format!(
                "import math\nfrom os import (\n    path,\n)\n\n{}",
                guarded(NEW).replace("    return", "\n    # Fits.\n    return")
            ),
        ),
        (
            "a local that formats an argument",
            guarded("msg = f\"width is below zero: {w}\"\n        raise ValueError(msg)"),
            guarded("msg = f\"width is below zero: {w}\"\n        raise TypeError(msg)"),
        ),
        (
            "other line ends",
            guarded(OLD).replace('\n', "\r\n"),
            guarded(NEW).replace('\n', "\r\n"),
        ),
        (
            "no line end at the end",
            guarded(OLD).trim_end().to_string(),
            guarded(NEW).trim_end().to_string(),
        ),
        (
            "two raises",
            guarded(OLD).replace(
                "    return",
                "    if h == 7:\n        raise KeyError(\"seven\")\n    return",
            ),
            guarded(NEW).replace(
                "    return",
                "    if h == 7:\n        raise LookupError(\"height is seven\")\n    return",
            ),
        ),
    ] {
        closes(
            label,
            &Case {
                base,
                head,
                ..Case::default()
            },
            NEW_TEST,
        )?;
    }
    Ok(())
}

/// A text, a second statement or a name that the edit changes is code.
#[test]
fn no_start_when_code_beside_the_raise_changed() -> Result<(), String> {
    let table = |row: &str| format!("TABLE = \"\"\"\n{row}one\n\"\"\"\n\n\n");
    let module_name = "msg = \"strict\"\n\n\n";
    let reads = |second: &str| {
        format!(
            "def area(w, h):\n    try:\n        mode = msg\n    except NameError:\n        mode = \"\"\n    if h == 9:\n{second}\n    if w is None and mode == \"\":\n        CHANGED\n    return w * h\n"
        )
    };
    let local = |statements: &str| {
        format!(
            "def area(w, h):\n    if str(h).isdigit():\n        return w * h\n    {statements}\n"
        )
    };
    for (label, base, head) in [
        (
            "a line of a text that looks like a comment",
            format!("{}{}", table(""), guarded(OLD)),
            format!("{}{}", table("#fff\n"), guarded(NEW)),
        ),
        (
            "a line of a text that looks like an import",
            format!("{}{}", table(""), guarded(OLD)),
            format!("{}{}", table("import os\n"), guarded(NEW)),
        ),
        (
            "a statement behind an import",
            guarded(OLD),
            format!("import os; LIMIT = 1\n\n\n{}", guarded(NEW)),
        ),
        (
            "a text for the local that may fail itself",
            local("msg = \"bad width\"\n    raise ValueError(msg)"),
            local("msg = f\"width is below zero: {w.name}\"\n    raise TypeError(msg)"),
        ),
        (
            "an old text for the local that may have failed",
            local("msg = f\"bad width: {w.name}\"\n    raise ValueError(msg)"),
            local("msg = \"width is below zero\"\n    raise TypeError(msg)"),
        ),
        (
            "a statement between the local and the raise",
            local("msg = \"bad width\"; w + h\n    raise ValueError(msg)"),
            local("msg = \"width is below zero\"\n    raise TypeError(msg)"),
        ),
        (
            "a name of the module becomes a local",
            format!(
                "{module_name}{}",
                reads("        raise KeyError(\"nine\")").replace("CHANGED", OLD)
            ),
            format!(
                "{module_name}{}",
                reads("        msg = \"nine\"\n        raise KeyError(msg)")
                    .replace("CHANGED", NEW)
            ),
        ),
    ] {
        refuses(
            label,
            &Case {
                base,
                head,
                ..Case::default()
            },
        )?;
    }
    Ok(())
}

/// Another production file may change its comments, but no code: a line that
/// looks like a comment inside a text is code.
#[test]
fn a_change_in_another_file_starts_only_when_its_code_stays() -> Result<(), String> {
    let table = "TABLE = \"\"\"\none\n\"\"\"\n";
    for (label, head, starts) in [
        ("a comment", format!("# Rows.\n{table}"), true),
        (
            "a text line that looks like a comment",
            table.replace("one", "#fff\none"),
            false,
        ),
        ("another text", table.replace("one", "two"), false),
    ] {
        let (_guard, root) = repository(&Case {
            extra: &[("shop/table.py", table)],
            ..Case::default()
        })?;
        write(&root, "shop/table.py", &head)?;
        fixture_git_ok(&root, &["commit", "-q", "-a", "--amend", "-m", "edit"])?;
        let (finding, _) = check(&root)?;
        let action = &finding["python_repair_card"]["repair_action"];
        if (action == "add_new_test") != starts {
            return Err(format!("{label}: the repair is {action}"));
        }
    }
    Ok(())
}
