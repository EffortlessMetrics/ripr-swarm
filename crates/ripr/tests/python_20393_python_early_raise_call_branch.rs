//! #20393: a changed `if`/`elif` condition is credited only when some strong
//! related call gives the old and the new condition different truth values.
//! The sighting: `pytest.raises(RuntimeError, match=...)` pins a raise from a
//! call above the changed line, the test passes `None`, and
//! `if delay is not None:` to `if delay is not None and delay != 7:` skips
//! the branch before and after, yet the edit read `exposed` because the
//! branch holds a call. Each case names its real pytest outcome before and
//! after the edit; every one was run by hand under pytest with the same
//! sources (the module file named `sched.py` beside a `pytest.ini`). The
//! `weakly_exposed` cases pass both ways. An `exposed` case either has a
//! test that passes before and no longer passes after, or is a shape the
//! rule does not read and so keeps the class it had (said in its comment).

#![cfg(feature = "lang-python")]

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

impl Repo {
    /// `old` as `src/m.py` and `test` committed, then `new` committed on top.
    fn create(old: &str, new: &str, test: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-python-20393-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        if root.exists() {
            return Err(format!("scratch path already exists: {}", root.display()));
        }
        let repo = Self(root);
        repo.write(".gitignore", "__pycache__/\n")?;
        repo.write("ripr.toml", "[languages]\nenabled = [\"python\"]\n")?;
        repo.write(
            "pyproject.toml",
            "[tool.pytest.ini_options]\npythonpath = [\"src\"]\n",
        )?;
        repo.write("src/m.py", old)?;
        repo.write("tests/test_m.py", test)?;
        let root = &repo.0;
        fixture_git_ok(root, &["init", "-q", "-b", "main"])?;
        fixture_git_ok(root, &["config", "core.autocrlf", "false"])?;
        fixture_git_ok(root, &["config", "commit.gpgsign", "false"])?;
        fixture_git_ok(root, &["config", "user.name", "fixture"])?;
        fixture_git_ok(root, &["config", "user.email", "fixture@example.invalid"])?;
        fixture_git_ok(root, &["add", "-A"])?;
        fixture_git_ok(root, &["commit", "-q", "-m", "base"])?;
        repo.write("src/m.py", new)?;
        fixture_git_ok(root, &["commit", "-q", "-am", "change"])?;
        Ok(repo)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| error.to_string())
    }

    /// The one finding on `src/m.py:line`.
    fn finding(&self, line: u64) -> Result<serde_json::Value, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .args(["check", "--base", "HEAD~1", "--format", "json"])
            .output()
            .map_err(|error| error.to_string())?;
        let report = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let value: serde_json::Value =
            serde_json::from_slice(&output.stdout).map_err(|error| format!("{error}: {report}"))?;
        let matching: Vec<&serde_json::Value> = value
            .get("findings")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter(|finding| {
                finding
                    .pointer("/probe/line")
                    .and_then(serde_json::Value::as_u64)
                    == Some(line)
            })
            .collect();
        match matching.as_slice() {
            [finding] => Ok((*finding).clone()),
            _ => Err(format!("expected one finding at line {line}: {report}")),
        }
    }
}

/// The reason the whole-condition reading gives.
const SAME_TRUTH: &str = "the same truth value";

/// The same finding in the words of a rule that is asked first: the operand
/// the edit touches is never evaluated, or both comparisons agree.
const EARLIER_RULES: [&str; 2] = ["is never evaluated", "the same answer"];

/// Replaces the one `old_header` in `old` with `new_header` and reads the
/// finding on that line. The fixture must read as intended: a strong related
/// test is present, so the class comes from the credit gate, and a
/// `weakly_exposed` class says why no input tells the two conditions apart
/// while `exposed` does not.
fn reads_as(
    old: &str,
    (old_header, new_header): (&str, &str),
    test: &str,
    classification: &str,
) -> Result<(), String> {
    if old.matches(old_header).count() != 1 {
        return Err(format!("precondition, one `{old_header}` in the owner"));
    }
    let new = old.replacen(old_header, new_header, 1);
    let line = new
        .lines()
        .position(|text| text.trim() == new_header)
        .ok_or_else(|| format!("precondition, `{new_header}` is one line"))?;
    let repo = Repo::create(old, &new, test)?;
    let finding = repo.finding(line as u64 + 1)?;
    let strong = finding
        .get("related_tests")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|rows| {
            rows.iter().any(|row| {
                row.get("oracle_strength")
                    .and_then(serde_json::Value::as_str)
                    == Some("strong")
            })
        });
    if !strong {
        return Err(format!("precondition, a strong related test: {finding}"));
    }
    if finding
        .get("classification")
        .and_then(serde_json::Value::as_str)
        != Some(classification)
    {
        return Err(format!("expected {classification}: {finding}"));
    }
    let says_why = finding
        .get("missing")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|rows| {
            rows.iter()
                .filter_map(serde_json::Value::as_str)
                .any(|text| {
                    text.contains(SAME_TRUTH)
                        || EARLIER_RULES.iter().any(|reason| text.contains(reason))
                })
        });
    if says_why != (classification == "weakly_exposed") {
        return Err(format!(
            "the reason goes with weakly_exposed only: {finding}"
        ));
    }
    Ok(())
}

const OWNER_1: &str = r#"def _require_ready(state):
    if not state:
        raise RuntimeError("not ready")


def _validate(delay):
    if delay in (3, 7):
        raise ValueError("bad delay")
    return delay


def schedule(delay, state=None):
    _require_ready(state)
    if delay is not None:
        return str(_validate(delay) * 1000)
    return None
"#;

const OWNER_2: &str = r#"def _require_ready(state):
    if not state:
        raise RuntimeError("not ready")


def _validate(delay):
    if delay in (3, 7):
        raise ValueError("bad delay")
    return delay


def schedule(delay, state=None):
    _require_ready(state)
    if delay is not None:
        return str(delay * 1000)
    return None
"#;

const OWNER_3: &str = r#"def _require_ready(state):
    if not state:
        raise RuntimeError("not ready")


def _validate(delay):
    if delay in (3, 7):
        raise ValueError("bad delay")
    return delay


def schedule(delay, state=None):
    _require_ready(state)
    if state == 99:
        return 'x'
    elif delay is not None:
        return str(_validate(delay) * 1000)
    return None
"#;

const OWNER_4: &str = r#"def _require_ready(state):
    if not state:
        raise RuntimeError("not ready")


def _validate(delay):
    if delay in (3, 7):
        raise ValueError("bad delay")
    return delay


def schedule(delay, state=None):
    _require_ready(state)
    if state != 99:
        if delay is not None:
            return str(_validate(delay) * 1000)
    return None
"#;

const OWNER_5: &str = r#"def _require_ready(state):
    if not state:
        raise RuntimeError("not ready")


def _validate(delay):
    if delay in (3, 7):
        raise ValueError("bad delay")
    return delay


def schedule(delay, state=None):
    _require_ready(state)
    if not delay:
        return 'none'
    return str(_validate(delay) * 1000)
"#;

const OWNER_6: &str = r#"def _require_ready(state):
    if not state:
        raise RuntimeError("not ready")


def _validate(delay):
    if delay in (3, 7):
        raise ValueError("bad delay")
    return delay


def schedule(delay, state=None):
    _require_ready(state)
    if delay is not None:
        return str(delay * 1000)
    return 'no'
"#;

const TEST_1: &str = r#"import pytest
from m import schedule


def test_not_ready():
    with pytest.raises(RuntimeError, match='not ready'):
        schedule(None)
"#;

const TEST_2: &str = r#"import pytest
from m import schedule


def test_bad():
    with pytest.raises(ValueError, match='bad delay'):
        schedule(7, 1)
"#;

const EDIT_1: (&str, &str) = (
    r#"if delay is not None:"#,
    r#"if delay is not None and delay != 7:"#,
);

const EDIT_2: (&str, &str) = (
    r#"elif delay is not None:"#,
    r#"elif delay is not None and delay != 7:"#,
);

const EDIT_3: (&str, &str) = (r#"if not delay:"#, r#"if not delay or delay == 7:"#);

/// The pinned raise comes from the helper call above the changed line; `None` skips the branch before and after.
/// pytest: 1 passed before, 1 passed after.
#[test]
fn a_raises_pin_on_an_earlier_raise_with_a_skipped_branch_is_not_credited() -> Result<(), String> {
    reads_as(OWNER_1, EDIT_1, TEST_1, "weakly_exposed")
}

/// The #20393 sighting: `asyncio.get_running_loop()` raises above the changed line.
/// pytest: 1 passed before, 1 passed after.
#[test]
fn the_async_timeout_sighting_is_not_credited() -> Result<(), String> {
    reads_as(
        r#"import asyncio


def schedule(delay):
    loop = asyncio.get_running_loop()
    if delay is not None:
        return loop.time() * 0 + delay * 1000
    return None
"#,
        EDIT_1,
        r#"import pytest
from m import schedule


def test_no_loop():
    with pytest.raises(RuntimeError, match='no running event loop'):
        schedule(None)
"#,
        "weakly_exposed",
    )
}

/// Control: `schedule(7, 1)` enters the branch only before the edit.
/// pytest: 2 passed before, 1 failed, 1 passed after.
#[test]
fn an_exact_value_call_that_changes_arm_keeps_exposed() -> Result<(), String> {
    reads_as(
        OWNER_2,
        EDIT_1,
        r#"import pytest
from m import schedule


def test_not_ready():
    with pytest.raises(RuntimeError, match='not ready'):
        schedule(None)


def test_seven():
    assert schedule(7, 1) == '7000'
"#,
        "exposed",
    )
}

/// The branch calls a raiser; 7 enters it only before the edit, so the pinned raise disappears.
/// pytest: 1 passed before, 1 failed after.
#[test]
fn a_raises_pin_whose_input_changes_arm_keeps_exposed() -> Result<(), String> {
    reads_as(OWNER_1, EDIT_1, TEST_2, "exposed")
}

/// 3 enters the branch before and after, so the raise from the branch is unchanged.
/// pytest: 1 passed before, 1 passed after.
#[test]
fn a_raises_pin_whose_input_enters_the_branch_both_ways_is_not_credited() -> Result<(), String> {
    reads_as(
        OWNER_1,
        EDIT_1,
        r#"import pytest
from m import schedule


def test_bad():
    with pytest.raises(ValueError, match='bad delay'):
        schedule(3, 1)
"#,
        "weakly_exposed",
    )
}

/// The argument is a call result: no row, today's class stays.
/// pytest: 1 passed before, 1 failed after.
#[test]
fn an_input_the_reader_cannot_bind_keeps_its_class() -> Result<(), String> {
    reads_as(
        OWNER_1,
        EDIT_1,
        r#"import pytest
from m import schedule


def make():
    return 7


def test_bad():
    d = make()
    with pytest.raises(ValueError, match='bad delay'):
        schedule(d, 1)
"#,
        "exposed",
    )
}

/// unittest form of the first case.
/// pytest: 1 passed before, 1 passed after.
#[test]
fn an_assert_raises_regex_on_an_earlier_raise_is_not_credited() -> Result<(), String> {
    reads_as(
        OWNER_1,
        EDIT_1,
        r#"import unittest
from m import schedule


class T(unittest.TestCase):
    def test_not_ready(self):
        with self.assertRaisesRegex(RuntimeError, 'not ready'):
            schedule(None)
"#,
        "weakly_exposed",
    )
}

/// unittest form of the arm-changing raise.
/// pytest: 1 passed before, 1 failed after.
#[test]
fn an_assert_raises_regex_whose_input_changes_arm_keeps_exposed() -> Result<(), String> {
    reads_as(
        OWNER_1,
        EDIT_1,
        r#"import unittest
from m import schedule


class T(unittest.TestCase):
    def test_bad(self):
        with self.assertRaisesRegex(ValueError, 'bad delay'):
            schedule(7, 1)
"#,
        "exposed",
    )
}

/// The changed header is an `elif`.
/// pytest: 1 passed before, 1 passed after.
#[test]
fn an_elif_header_with_a_skipped_branch_is_not_credited() -> Result<(), String> {
    reads_as(OWNER_3, EDIT_2, TEST_1, "weakly_exposed")
}

/// The changed header is an `elif` and 7 changes arm.
/// pytest: 1 passed before, 1 failed after.
#[test]
fn an_elif_header_whose_input_changes_arm_keeps_exposed() -> Result<(), String> {
    reads_as(OWNER_3, EDIT_2, TEST_2, "exposed")
}

/// The changed header is nested in another `if`.
/// pytest: 1 passed before, 1 passed after.
#[test]
fn a_nested_header_with_a_skipped_branch_is_not_credited() -> Result<(), String> {
    reads_as(OWNER_4, EDIT_1, TEST_1, "weakly_exposed")
}

/// Nested header, 7 changes arm.
/// pytest: 1 passed before, 1 failed after.
#[test]
fn a_nested_header_whose_input_changes_arm_keeps_exposed() -> Result<(), String> {
    reads_as(OWNER_4, EDIT_1, TEST_2, "exposed")
}

/// `not delay` gains `or delay == 7`; `None` takes the branch both ways.
/// pytest: 1 passed before, 1 passed after.
#[test]
fn a_not_test_with_an_added_alternative_the_input_misses_is_not_credited() -> Result<(), String> {
    reads_as(OWNER_5, EDIT_3, TEST_1, "weakly_exposed")
}

/// 7 takes the branch only after the edit.
/// pytest: 1 passed before, 1 failed after.
#[test]
fn a_not_test_with_an_added_alternative_the_input_takes_keeps_exposed() -> Result<(), String> {
    reads_as(OWNER_5, EDIT_3, TEST_2, "exposed")
}

/// `or delay == 7` is removed; `None` takes the branch both ways.
/// pytest: 1 passed before, 1 passed after.
#[test]
fn a_removed_alternative_the_input_never_took_is_not_credited() -> Result<(), String> {
    reads_as(
        r#"def _require_ready(state):
    if not state:
        raise RuntimeError("not ready")


def _validate(delay):
    if delay in (3, 7):
        raise ValueError("bad delay")
    return delay


def schedule(delay, state=None):
    _require_ready(state)
    if delay is None or delay == 7:
        return 'none'
    return str(_validate(delay) * 1000)
"#,
        (r#"if delay is None or delay == 7:"#, r#"if delay is None:"#),
        TEST_1,
        "weakly_exposed",
    )
}

/// The test passes no argument; the default `None` is the input.
/// pytest: 1 passed before, 1 passed after.
#[test]
fn a_default_that_skips_the_branch_both_ways_is_not_credited() -> Result<(), String> {
    reads_as(
        r#"def _require_ready(state):
    if not state:
        raise RuntimeError("not ready")


def _validate(delay):
    if delay in (3, 7):
        raise ValueError("bad delay")
    return delay


def schedule(delay=None, state=None):
    _require_ready(state)
    if delay is not None:
        return str(_validate(delay) * 1000)
    return None
"#,
        EDIT_1,
        r#"import pytest
from m import schedule


def test_not_ready():
    with pytest.raises(RuntimeError, match='not ready'):
        schedule()
"#,
        "weakly_exposed",
    )
}

/// The default 7 is the input and changes arm.
/// pytest: 1 passed before, 1 failed after.
#[test]
fn a_default_that_changes_arm_keeps_exposed() -> Result<(), String> {
    reads_as(
        r#"def _require_ready(state):
    if not state:
        raise RuntimeError("not ready")


def _validate(delay):
    if delay in (3, 7):
        raise ValueError("bad delay")
    return delay


def schedule(delay=7, state=1):
    _require_ready(state)
    if delay is not None:
        return str(_validate(delay) * 1000)
    return None
"#,
        EDIT_1,
        r#"import pytest
from m import schedule


def test_bad():
    with pytest.raises(ValueError, match='bad delay'):
        schedule()
"#,
        "exposed",
    )
}

/// Keyword arguments in another order.
/// pytest: 1 passed before, 1 passed after.
#[test]
fn keyword_arguments_that_skip_the_branch_both_ways_are_not_credited() -> Result<(), String> {
    reads_as(
        OWNER_1,
        EDIT_1,
        r#"import pytest
from m import schedule


def test_not_ready():
    with pytest.raises(RuntimeError, match='not ready'):
        schedule(state=None, delay=None)
"#,
        "weakly_exposed",
    )
}

/// Keyword arguments, 7 changes arm.
/// pytest: 1 passed before, 1 failed after.
#[test]
fn keyword_arguments_that_change_arm_keep_exposed() -> Result<(), String> {
    reads_as(
        OWNER_1,
        EDIT_1,
        r#"import pytest
from m import schedule


def test_bad():
    with pytest.raises(ValueError, match='bad delay'):
        schedule(state=1, delay=7)
"#,
        "exposed",
    )
}

/// Exact-value rows `None` and 5: neither changes arm.
/// pytest: 2 passed before, 2 passed after.
#[test]
fn parametrize_rows_that_all_keep_their_arm_are_not_credited() -> Result<(), String> {
    reads_as(
        OWNER_2,
        EDIT_1,
        r#"import pytest
from m import schedule


@pytest.mark.parametrize('d, want', [(None, None), (5, '5000')])
def test_rows(d, want):
    assert schedule(d, 1) == want
"#,
        "weakly_exposed",
    )
}

/// The row 7 changes arm.
/// pytest: 2 passed before, 1 failed, 1 passed after.
#[test]
fn a_parametrize_row_that_changes_arm_keeps_exposed() -> Result<(), String> {
    reads_as(
        OWNER_2,
        EDIT_1,
        r#"import pytest
from m import schedule


@pytest.mark.parametrize('d, want', [(None, None), (7, '7000')])
def test_rows(d, want):
    assert schedule(d, 1) == want
"#,
        "exposed",
    )
}

/// Two calls in one test; the second changes arm.
/// pytest: 1 passed before, 1 failed after.
#[test]
fn one_call_of_two_that_changes_arm_keeps_exposed() -> Result<(), String> {
    reads_as(
        OWNER_2,
        EDIT_1,
        r#"import pytest
from m import schedule


def test_two():
    assert schedule(None, 1) is None
    assert schedule(7, 1) == '7000'
"#,
        "exposed",
    )
}

/// 5 enters the branch before and after.
/// pytest: 1 passed before, 1 passed after.
#[test]
fn an_exact_value_call_that_keeps_its_arm_is_not_credited() -> Result<(), String> {
    reads_as(
        OWNER_6,
        EDIT_1,
        r#"import pytest
from m import schedule


def test_five():
    assert schedule(5, 1) == '5000'
"#,
        "weakly_exposed",
    )
}

/// Only a truthiness check passes 7 (`'7000'` and `'no'` are both truthy); the
/// exact check passes 5. Such a check notices other edits, and its answer is
/// not read, so this rule withholds nothing.
/// pytest: 2 passed before, 2 passed after.
#[test]
fn a_weak_call_that_changes_arm_leaves_the_class_alone() -> Result<(), String> {
    reads_as(
        OWNER_6,
        EDIT_1,
        r#"import pytest
from m import schedule


def test_seven_smoke():
    assert schedule(7, 1)


def test_five():
    assert schedule(5, 1) == '5000'
"#,
        "exposed",
    )
}

/// `n <= 1` to `n == 1`: the exact checks of 1 and 2 pass on both sides, and
/// each weaker test passes before the edit and fails after it.
#[test]
fn a_weaker_check_that_notices_the_edit_keeps_exposed() -> Result<(), String> {
    for weaker in [
        "    assert name(0) != \"many\"\n",
        "    assert \"one\" in name(0)\n",
        "    with pytest.raises(TypeError):\n        name(\"x\")\n",
    ] {
        let test = format!(
            "import pytest\nfrom m import name\n\n\ndef test_exact():\n    assert name(1) == \"one\"\n    assert name(2) == \"many\"\n\n\ndef test_weaker():\n{weaker}"
        );
        reads_as(
            NAME,
            ("if n is None or n <= 1:", "if n is None or n == 1:"),
            &test,
            "exposed",
        )
        .map_err(|error| format!("{weaker}: {error}"))?;
    }
    // Without the weaker test nothing tells the two conditions apart.
    reads_as(
        NAME,
        ("if n is None or n <= 1:", "if n is None or n == 1:"),
        "from m import name\n\n\ndef test_exact():\n    assert name(1) == \"one\"\n    assert name(2) == \"many\"\n",
        "weakly_exposed",
    )
}

const NAME: &str = r#"def name(n):
    if n is None or n <= 1:
        return "one"
    return "many"
"#;

/// `if delay:` to `if delay is not None:`; 0 changes arm.
/// pytest: 1 passed before, 1 failed after.
#[test]
fn truthiness_to_identity_with_a_zero_input_keeps_exposed() -> Result<(), String> {
    reads_as(
        r#"def _require_ready(state):
    if not state:
        raise RuntimeError("not ready")


def _validate(delay):
    if delay in (3, 7):
        raise ValueError("bad delay")
    return delay


def schedule(delay, state=None):
    _require_ready(state)
    if delay:
        return str(delay * 1000)
    return 'no'
"#,
        (r#"if delay:"#, r#"if delay is not None:"#),
        r#"import pytest
from m import schedule


def test_zero():
    assert schedule(0, 1) == 'no'
"#,
        "exposed",
    )
}

/// Not read: the rule reads plain functions only, so a method keeps today's class (a known residual; pytest passes both ways).
/// pytest: 1 passed before, 1 passed after.
#[test]
fn a_method_owner_keeps_its_class() -> Result<(), String> {
    reads_as(
        r#"def _require_ready(state):
    if not state:
        raise RuntimeError("not ready")


def _validate(delay):
    if delay in (3, 7):
        raise ValueError("bad delay")
    return delay


class S:
    def schedule(self, delay, state=None):
        _require_ready(state)
        if delay is not None:
            return str(_validate(delay) * 1000)
        return None
"#,
        EDIT_1,
        r#"import pytest
from m import S


def test_not_ready():
    with pytest.raises(RuntimeError, match='not ready'):
        S().schedule(None)
"#,
        "exposed",
    )
}

/// The body rebinds `delay` before the header, so the call-site literal is not the value tested.
/// pytest: 1 passed before, 1 failed after.
#[test]
fn a_rebound_parameter_keeps_its_class() -> Result<(), String> {
    reads_as(
        r#"def _require_ready(state):
    if not state:
        raise RuntimeError("not ready")


def _validate(delay):
    if delay in (3, 7):
        raise ValueError("bad delay")
    return delay


def schedule(delay, state=None):
    _require_ready(state)
    delay = 7 if delay is None else delay
    if delay is not None:
        return str(_validate(delay) * 1000)
    return None
"#,
        EDIT_1,
        r#"import pytest
from m import schedule


def test_bad():
    with pytest.raises(ValueError, match='bad delay'):
        schedule(None, 1)
"#,
        "exposed",
    )
}

/// `**{...}` binds no row.
/// pytest: 1 passed before, 1 failed after.
#[test]
fn a_splat_call_keeps_its_class() -> Result<(), String> {
    reads_as(
        OWNER_1,
        EDIT_1,
        r#"import pytest
from m import schedule


def test_bad():
    with pytest.raises(ValueError, match='bad delay'):
        schedule(**{'delay': 7, 'state': 1})
"#,
        "exposed",
    )
}

/// The owner calls itself with 7; the test's literal is not every input.
/// pytest: 1 passed before, 1 failed after.
#[test]
fn a_recursive_owner_keeps_its_class() -> Result<(), String> {
    reads_as(
        r#"def _require_ready(state):
    if not state:
        raise RuntimeError("not ready")


def _validate(delay):
    if delay in (3, 7):
        raise ValueError("bad delay")
    return delay


def schedule(delay, state=None):
    _require_ready(state)
    if delay == 1:
        return schedule(7, state)
    if delay is not None:
        return str(delay * 1000)
    return None
"#,
        EDIT_1,
        r#"import pytest
from m import schedule


def test_one():
    assert schedule(1, 1) == '7000'
"#,
        "exposed",
    )
}

/// Read since #23015: the lambda's own `delay` does not rebind the parameter, so `None` skips the branch both ways.
/// pytest: 1 passed before, 1 passed after.
#[test]
fn an_owner_with_a_nested_scope_is_not_credited() -> Result<(), String> {
    reads_as(
        r#"def _require_ready(state):
    if not state:
        raise RuntimeError("not ready")


def _validate(delay):
    if delay in (3, 7):
        raise ValueError("bad delay")
    return delay


def schedule(delay, state=None):
    _require_ready(state)
    pick = lambda delay: 7
    if delay is not None:
        return str(pick(delay) * 1000)
    return None
"#,
        EDIT_1,
        TEST_1,
        "weakly_exposed",
    )
}

/// Not read: after the edit `None != 7` is evaluated, which the literal reader leaves unknown (pytest passes both ways).
/// pytest: 1 passed before, 1 passed after.
#[test]
fn a_test_python_evaluates_and_the_rule_cannot_read_keeps_its_class() -> Result<(), String> {
    reads_as(
        r#"def _require_ready(state):
    if not state:
        raise RuntimeError("not ready")


def _validate(delay):
    if delay in (3, 7):
        raise ValueError("bad delay")
    return delay


def schedule(delay, state=None):
    _require_ready(state)
    if delay is None or delay != 7:
        return 'a'
    return 'b'
"#,
        (r#"if delay is None or delay != 7:"#, r#"if delay != 7:"#),
        r#"import pytest
from m import schedule


def test_none():
    assert schedule(None, 1) == 'a'
"#,
        "exposed",
    )
}

/// `run` calls the owner with 7; the direct test passes 5.
/// pytest: 2 passed before, 1 failed, 1 passed after.
#[test]
fn a_module_caller_that_passes_the_arm_changing_input_keeps_exposed() -> Result<(), String> {
    reads_as(
        r#"def _require_ready(state):
    if not state:
        raise RuntimeError("not ready")


def _validate(delay):
    if delay in (3, 7):
        raise ValueError("bad delay")
    return delay


def schedule(delay, state=None):
    _require_ready(state)
    if delay is not None:
        return str(delay * 1000)
    return 'no'


def run(state):
    return schedule(7, state)
"#,
        EDIT_1,
        r#"import pytest
from m import run, schedule


def test_run():
    assert run(1) == '7000'


def test_five():
    assert schedule(5, 1) == '5000'
"#,
        "exposed",
    )
}

/// `setup_method` calls the owner with 7.
/// pytest: 2 passed before, 1 failed, 1 passed after.
#[test]
fn a_setup_method_call_that_changes_arm_keeps_exposed() -> Result<(), String> {
    reads_as(
        OWNER_6,
        EDIT_1,
        r#"import pytest
from m import schedule


class TestS:
    def setup_method(self):
        self.got = schedule(7, 1)

    def test_got(self):
        assert self.got == '7000'

    def test_five(self):
        assert schedule(5, 1) == '5000'
"#,
        "exposed",
    )
}

/// A fixture calls the owner with 7.
/// pytest: 2 passed before, 1 failed, 1 passed after.
#[test]
fn a_fixture_call_that_changes_arm_keeps_exposed() -> Result<(), String> {
    reads_as(
        OWNER_6,
        EDIT_1,
        r#"import pytest
from m import schedule


@pytest.fixture
def got():
    return schedule(7, 1)


def test_got(got):
    assert got == '7000'


def test_five():
    assert schedule(5, 1) == '5000'
"#,
        "exposed",
    )
}

/// A test helper calls the owner with 7.
/// pytest: 2 passed before, 1 failed, 1 passed after.
#[test]
fn a_test_helper_call_that_changes_arm_keeps_exposed() -> Result<(), String> {
    reads_as(
        OWNER_6,
        EDIT_1,
        r#"import pytest
from m import schedule


def check(want):
    assert schedule(7, 1) == want


def test_helper():
    check('7000')


def test_five():
    assert schedule(5, 1) == '5000'
"#,
        "exposed",
    )
}

/// The argument is a loop variable over `None` and 7.
/// pytest: 1 passed before, 1 failed after.
#[test]
fn a_test_loop_over_inputs_with_an_arm_changing_one_keeps_exposed() -> Result<(), String> {
    reads_as(
        OWNER_6,
        EDIT_1,
        r#"import pytest
from m import schedule


def test_loop():
    for d, want in ((None, 'no'), (7, '7000')):
        assert schedule(d, 1) == want
"#,
        "exposed",
    )
}
