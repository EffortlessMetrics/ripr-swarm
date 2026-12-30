//! #17881 item 4: a guard in the test body that nothing in the test sets is
//! read like a conditional skip, and a branch on something the test supplies
//! keeps the test's credit.

use super::body_guard::{GUARDED_ASSERTIONS, GUARDED_EXIT, body_guard};
use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

const OWNER_NEW: &str = "def is_adult(age):\n    return age > 18\n";
const OLD_LINE: &str = "    return age >= 18";
const NEW_LINE: &str = "    return age > 18";
const HEADER: &str =
    "import os\nimport sys\nimport unittest\nimport pytest\nfrom src.ages import is_adult\n\n\n";

fn class_with_tests(test_source: &str) -> Result<ExposureClass, String> {
    let owners = extract_owners(Path::new("src/ages.py"), OWNER_NEW);
    let tests = extract_tests(Path::new("tests/test_ages.py"), test_source);
    classify_change_with_old(
        Path::new("src/ages.py"),
        2,
        NEW_LINE,
        Some(OLD_LINE),
        &owners,
        &tests,
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "expected a finding".to_string())
}

/// The guard of the one test `def test_threshold(<params>):` with `body`.
fn guard_of(params: &str, body: &str) -> Result<Option<(&'static str, String)>, String> {
    let source = format!("{HEADER}def test_threshold({params}):\n{body}\n");
    let tests = extract_tests(Path::new("tests/test_ages.py"), &source);
    let test = tests.first().ok_or("expected one test")?;
    Ok(body_guard(test).map(|guard| (guard.control, guard.condition)))
}

fn function(body: &str) -> String {
    format!("{HEADER}def test_threshold():\n{body}\n")
}

const DEAD_BODIES: [(&str, &str, &str); 18] = [
    (
        "    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "    if \"RUN_SLOW\" not in os.environ:\n        pytest.skip(\"slow\")\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "\"RUN_SLOW\" not in os.environ",
    ),
    (
        "    if sys.platform != \"plan9\":\n        raise unittest.SkipTest(\"plan9 only\")\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "sys.platform != \"plan9\"",
    ),
    (
        "    if os.name == \"posix\":\n        return\n    else:\n        assert is_adult(18) is True",
        GUARDED_EXIT,
        "os.name == \"posix\"",
    ),
    (
        "    if sys.platform == \"plan9\":\n        assert is_adult(18) is True\n        assert is_adult(17) is False",
        GUARDED_ASSERTIONS,
        "sys.platform == \"plan9\"",
    ),
    // `if(` and `if<tab>` are the same keyword (review on #18189).
    (
        "    if(sys.platform == \"plan9\"):\n        assert is_adult(18) is True",
        GUARDED_ASSERTIONS,
        "sys.platform == \"plan9\"",
    ),
    (
        "    if\tsys.platform == \"plan9\":\n        assert is_adult(18) is True",
        GUARDED_ASSERTIONS,
        "sys.platform == \"plan9\"",
    ),
    // A logged skip is still a skip: a bare call before the exit is not an
    // assertion of the branch (review on #18189).
    (
        "    if not os.environ.get(\"RUN_SLOW\"):\n        print(\"skipping\")\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    // A bare-name call before the exit is not read as an assertion, even
    // spelled `assert_*`: a no-op `assertion_note` and a checking
    // `assert_adult` look the same to the body scan, so both stay guards and
    // the reading fails closed (review on #18189).
    (
        "    if sys.platform == \"plan9\":\n        assertion_note(\"skip\")\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "sys.platform == \"plan9\"",
    ),
    (
        "    if sys.platform == \"plan9\":\n        assert_adult(18)\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "sys.platform == \"plan9\"",
    ),
    // An attribute call spelled `assert*` on an unknown receiver is no more
    // an established assertion than the bare name, and an assertion a
    // handler can swallow is not certain to fail the test (review on #18189).
    (
        "    if sys.platform == \"plan9\":\n        notes.assertion_note(\"skip\")\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "sys.platform == \"plan9\"",
    ),
    (
        "    if sys.platform == \"plan9\":\n        try:\n            assert is_adult(18) is True\n        except AssertionError:\n            pass\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "sys.platform == \"plan9\"",
    ),
    // The `elif` that exits is the witness, an assertion after the exit is
    // unreachable, and `global` in a comment binds nothing (review on
    // #18189).
    (
        "    if sys.platform == \"win32\":\n        pass\n    elif not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "    if sys.platform == \"plan9\":\n        return\n        assert is_adult(18) is True\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "sys.platform == \"plan9\"",
    ),
    (
        "    # no global state here\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    // A branch that asserts and leaves, with nothing after it, asserts only
    // under the guard.
    (
        "    if sys.platform == \"plan9\":\n        assert is_adult(18) is True\n        return",
        GUARDED_ASSERTIONS,
        "sys.platform == \"plan9\"",
    ),
    (
        "    if HAVE_EXTRA:\n        assert is_adult(18) is True",
        GUARDED_ASSERTIONS,
        "HAVE_EXTRA",
    ),
    (
        "    if sys.version_info >= (3, 99):\n        assert is_adult(18) is True",
        GUARDED_ASSERTIONS,
        "sys.version_info >= (3, 99)",
    ),
];

#[test]
fn a_guard_the_test_does_not_set_is_read_with_its_condition() -> Result<(), String> {
    for (body, control, condition) in DEAD_BODIES {
        assert_eq!(
            guard_of("", body)?,
            Some((control, condition.to_string())),
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn a_guarded_test_alone_does_not_credit_the_edit() -> Result<(), String> {
    for (body, _, _) in DEAD_BODIES {
        assert_eq!(
            class_with_tests(&function(body))?,
            ExposureClass::StaticUnknown,
            "{body}"
        );
    }
    // The unittest form of the audit repro.
    let method = format!(
        "{HEADER}class AgeTests(unittest.TestCase):\n    def test_threshold(self):\n        if not os.environ.get(\"RUN_SLOW\"):\n            return\n        self.assertTrue(is_adult(18))\n        self.assertFalse(is_adult(17))\n"
    );
    assert_eq!(class_with_tests(&method)?, ExposureClass::StaticUnknown);
    Ok(())
}

#[test]
fn an_unguarded_sibling_test_keeps_its_own_credit() -> Result<(), String> {
    let source = format!(
        "{}\n\ndef test_plain():\n    assert is_adult(18) is True\n",
        function(DEAD_BODIES[0].0)
    );
    assert_eq!(class_with_tests(&source)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_branch_on_what_the_test_supplies_is_not_a_guard() -> Result<(), String> {
    for (params, body) in [
        // A parametrize argument or fixture.
        (
            "age, expected",
            "    if expected is None:\n        assert is_adult(age) is False\n        return\n    assert is_adult(age) is expected",
        ),
        ("flag", "    if flag:\n        assert is_adult(18) is True"),
        // A local the test computes, also through a loop or `with` target.
        (
            "",
            "    result = is_adult(18)\n    if result is not None:\n        assert result is True",
        ),
        (
            "",
            "    for age in [18]:\n        if age:\n            assert is_adult(age) is True",
        ),
        // `self` and what hangs off it.
        (
            "self",
            "    if self.enabled:\n        self.assertTrue(is_adult(18))",
        ),
        // A literal names nothing.
        ("", "    if True:\n        assert is_adult(18) is True"),
        // One branch always asserts.
        (
            "",
            "    if sys.platform == \"plan9\":\n        assert is_adult(18) is True\n    else:\n        assert is_adult(18) is True",
        ),
        // A floor every supported interpreter is past.
        (
            "",
            "    if sys.version_info >= (3, 8):\n        assert is_adult(18) is True",
        ),
        (
            "",
            "    if sys.version_info > (3, 6):\n        assert is_adult(18) is True",
        ),
        // An assertion outside the guard, before or beside it.
        (
            "",
            "    assert is_adult(18) is True\n    if sys.platform == \"plan9\":\n        assert is_adult(17) is False",
        ),
        (
            "",
            "    assert is_adult(18) is True\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(17) is False",
        ),
        (
            "",
            "    with pytest.raises(TypeError):\n        is_adult(None)\n    if sys.platform == \"plan9\":\n        assert is_adult(17) is False",
        ),
        // A helper that may assert runs before the guard.
        (
            "",
            "    check_ages()\n    if sys.platform == \"plan9\":\n        assert is_adult(17) is False",
        ),
        // Binding forms the name scan does not read.
        (
            "",
            "    if (mode := os.environ.get(\"MODE\")):\n        assert is_adult(18) is True",
        ),
        // `global` with any spacing, read from the AST (review on #18189).
        (
            "",
            "    global\tRUN_SLOW\n    if not RUN_SLOW:\n        return\n    assert is_adult(18) is True",
        ),
        // No assertion at all behind the guard.
        (
            "",
            "    if sys.platform == \"plan9\":\n        return\n    is_adult",
        ),
    ] {
        assert_eq!(guard_of(params, body)?, None, "{params}: {body}");
    }
    Ok(())
}

/// Review on #18189: an exit behind a condition on a test input, and a name
/// the test sets through a call, are the test's own; a real guard next to
/// them stays a guard.
#[test]
fn an_elif_exit_or_a_call_set_name_is_the_tests_own() -> Result<(), String> {
    for (params, body) in [
        (
            "expected",
            "    if sys.platform == \"win32\":\n        pass\n    elif expected is None:\n        return\n    assert is_adult(18) is expected",
        ),
        (
            "monkeypatch",
            "    monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        ),
        (
            "mp",
            "    mp.setattr(sys, \"platform\", \"plan9\")\n    if sys.platform == \"plan9\":\n        assert is_adult(18) is True",
        ),
        (
            "monkeypatch",
            "    monkeypatch.setattr(\"sys.platform\", \"plan9\")\n    if sys.platform == \"plan9\":\n        assert is_adult(18) is True",
        ),
        (
            "monkeypatch",
            "    class Config:\n        flag = False\n    config = Config()\n    monkeypatch.setattr(config, \"flag\", True)\n    if config.flag:\n        assert is_adult(18) is True",
        ),
        (
            "",
            "    os.environ.update(RUN_SLOW=\"1\")\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        ),
        (
            "",
            "    with mock.patch.dict(os.environ, {\"RUN_SLOW\": \"1\"}):\n        if os.environ.get(\"RUN_SLOW\"):\n            assert is_adult(18) is True",
        ),
        // A condition that calls the code under test is not an outside fact.
        (
            "",
            "    if is_adult(18):\n        assert is_adult(19) is True",
        ),
        (
            "",
            "    with mock.patch(\"sys.platform\", \"plan9\"):\n        if sys.platform == \"plan9\":\n            assert is_adult(18) is True",
        ),
    ] {
        assert_eq!(guard_of(params, body)?, None, "{params}: {body}");
    }
    for (params, body, condition) in [
        // The exit sits behind an outside condition alone.
        (
            "expected",
            "    if sys.platform == \"plan9\":\n        return\n    elif expected is None:\n        pass\n    assert is_adult(18) is expected",
            "sys.platform == \"plan9\"",
        ),
        // Reading a name does not set it.
        (
            "",
            "    name = str(sys.platform)\n    if sys.platform == \"plan9\":\n        return\n    assert is_adult(18) is True",
            "sys.platform == \"plan9\"",
        ),
        // Setting an unrelated name leaves the guard.
        (
            "monkeypatch",
            "    monkeypatch.setattr(math, \"pi\", 3)\n    if sys.platform == \"plan9\":\n        return\n    assert is_adult(18) is True",
            "sys.platform == \"plan9\"",
        ),
    ] {
        assert_eq!(
            guard_of(params, body)?,
            Some((GUARDED_EXIT, condition.to_string())),
            "{params}: {body}"
        );
    }
    Ok(())
}

#[test]
fn honest_conditional_shapes_keep_their_credit() -> Result<(), String> {
    for body in [
        "    result = is_adult(18)\n    if result is not None:\n        assert result is True",
        "    if sys.version_info >= (3, 8):\n        assert is_adult(18) is True",
        "    if sys.platform == \"plan9\":\n        assert is_adult(18) is True\n    else:\n        assert is_adult(18) is True",
        "    assert is_adult(18) is True\n    if sys.platform == \"plan9\":\n        assert is_adult(17) is False",
        // The branch asserts before it leaves, so the code after it is its
        // implicit `else` and an assertion runs either way (review on #18189).
        "    if sys.platform == \"plan9\":\n        assert is_adult(18) is True\n        return\n    assert is_adult(18) is True",
        // A certain assertion nested in `try`/`finally`, a `with` body or a
        // `*.testing` call counts as the branch's own (review on #18189).
        "    if sys.platform == \"plan9\":\n        try:\n            assert is_adult(18) is True\n        finally:\n            pass\n        return\n    assert is_adult(18) is True",
        "    if sys.platform == \"plan9\":\n        with open(__file__):\n            assert is_adult(18) is True\n        return\n    assert is_adult(18) is True",
        "    if sys.platform == \"plan9\":\n        np.testing.assert_equal(is_adult(18), True)\n        return\n    assert is_adult(18) is True",
        "    if sys.platform == \"plan9\":\n        self_check = is_adult(18)\n        assert self_check is True\n        return\n    elif os.name == \"nt\":\n        assert is_adult(18) is True\n        return\n    assert is_adult(18) is True",
    ] {
        assert_eq!(
            class_with_tests(&function(body))?,
            ExposureClass::Exposed,
            "{body}"
        );
    }
    Ok(())
}

/// A module the test sets through `monkeypatch.setenv` is the test's own
/// under its import alias too, and an alias edit alone refreshes the answer
/// (review on #18189).
#[test]
fn a_set_module_is_the_tests_own_under_its_alias() -> Result<(), String> {
    let source = "import os as operating_system\nfrom src.ages import is_adult\n\n\ndef test_threshold(monkeypatch):\n    monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    if operating_system.environ.get(\"RUN_SLOW\"):\n        assert is_adult(18) is True\n";
    let tests = extract_tests(Path::new("tests/test_ages.py"), source);
    let test = tests.first().ok_or("expected one test")?;
    assert_eq!(body_guard(test).map(|guard| guard.control), None);
    // Same file, line and body, but `operating_system` now names another
    // module: nothing sets it, and the memo must not return the answer above
    // (review on #18189).
    let unbound = source.replacen(
        "import os as operating_system",
        "import json as operating_system",
        1,
    );
    let tests = extract_tests(Path::new("tests/test_ages.py"), &unbound);
    let test = tests.first().ok_or("expected one test")?;
    assert_eq!(
        body_guard(test).map(|guard| guard.control),
        Some(GUARDED_ASSERTIONS)
    );
    Ok(())
}

/// A deep chain of nested guards is read in time linear in its depth: the
/// assertion-presence scans no longer read guards, so each level is scanned a
/// bounded number of times (review on #18189). Before, every level rescanned
/// the rest of the chain about 2.6 times over, so this depth took hours.
#[test]
fn a_deep_guard_chain_is_read_without_rescanning() -> Result<(), String> {
    let depth = 40;
    let mut body = String::new();
    for level in 0..depth {
        body.push_str(&" ".repeat(4 * (level + 1)));
        body.push_str(&format!("if FLAG_{level}:\n"));
    }
    body.push_str(&" ".repeat(4 * (depth + 1)));
    body.push_str("assert is_adult(18) is True");
    assert_eq!(
        guard_of("", &body)?,
        Some((GUARDED_ASSERTIONS, "FLAG_0".to_string()))
    );
    Ok(())
}

fn function_with(params: &str, body: &str) -> String {
    format!("{HEADER}def test_threshold({params}):\n{body}\n")
}

/// #19466: shapes the #18189 reading let through. Each is a guard nothing
/// in the test sets before it runs, so the test alone does not credit the
/// edit.
const MISSED_GUARDS: [(&str, &str, &str, &str); 53] = [
    // 1. A write after the guard does not set what the guard reads.
    (
        "monkeypatch",
        "    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    // ... nor one in an arm that may not run, nor a patch undone at the end
    // of its `with` block, nor an attribute write after the guard.
    (
        "monkeypatch",
        "    if sys.platform == \"win32\":\n        monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "",
        "    with mock.patch.dict(os.environ, {\"RUN_SLOW\": \"1\"}):\n        pass\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "",
        "    if sys.platform == \"plan9\":\n        return\n    sys.platform = \"plan9\"\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "sys.platform == \"plan9\"",
    ),
    // 2. Setting one environment key does not set another, nor the rest of
    // `os`.
    (
        "monkeypatch",
        "    monkeypatch.setenv(\"OTHER_FLAG\", \"1\")\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "monkeypatch",
        "    monkeypatch.delenv(\"OTHER_FLAG\", raising=False)\n    if \"RUN_SLOW\" not in os.environ:\n        pytest.skip(\"slow\")\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "\"RUN_SLOW\" not in os.environ",
    ),
    (
        "monkeypatch",
        "    monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    if os.name == \"nt\":\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "os.name == \"nt\"",
    ),
    (
        "",
        "    os.environ[\"OTHER_FLAG\"] = \"1\"\n    if not os.getenv(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.getenv(\"RUN_SLOW\")",
    ),
    // 3. An assertion a context manager may swallow is not certain to fail
    // the test: `contextlib.suppress` swallows it, and an unknown one may.
    (
        "",
        "    if sys.platform == \"plan9\":\n        with contextlib.suppress(AssertionError):\n            assert is_adult(18) is True\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "sys.platform == \"plan9\"",
    ),
    (
        "",
        "    if sys.platform == \"plan9\":\n        with tolerant():\n            assert is_adult(18) is True\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "sys.platform == \"plan9\"",
    ),
    (
        "",
        "    with contextlib.suppress(AssertionError):\n        assert is_adult(18) is True\n    if sys.platform == \"plan9\":\n        assert is_adult(17) is False",
        GUARDED_ASSERTIONS,
        "sys.platform == \"plan9\"",
    ),
    // 4. An assertion under another outside condition does not make its arm
    // assert on every path.
    (
        "",
        "    if sys.platform == \"plan9\":\n        if os.name == \"nt\":\n            assert is_adult(18) is True\n    else:\n        assert is_adult(18) is True",
        GUARDED_ASSERTIONS,
        "sys.platform == \"plan9\"",
    ),
    // Review round 1: an exit nested in an arm stops the arm's assertions,
    // a write to one key of `os.environ` sets only that key, and a `try`
    // whose handler swallows the failure holds no unguarded assertion.
    (
        "",
        "    if os.environ.get(\"A\"):\n        if os.environ.get(\"B\"):\n            return\n        assert is_adult(18) is True\n    else:\n        assert is_adult(18) is True",
        GUARDED_ASSERTIONS,
        "os.environ.get(\"A\")",
    ),
    (
        "",
        "    os.environ.pop(\"OTHER_FLAG\", None)\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "",
        "    os.environ.update({\"OTHER_FLAG\": \"1\"})\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "",
        "    os.environ.setdefault(\"OTHER_FLAG\", \"1\")\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "monkeypatch",
        "    monkeypatch.setitem(os.environ, \"OTHER_FLAG\", \"1\")\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "",
        "    with mock.patch.dict(os.environ, {\"OTHER_FLAG\": \"1\"}):\n        if os.environ.get(\"RUN_SLOW\"):\n            assert is_adult(18) is True",
        GUARDED_ASSERTIONS,
        "os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "",
        "    try:\n        assert is_adult(18) is True\n    except AssertionError:\n        pass\n    if sys.platform == \"plan9\":\n        assert is_adult(17) is False",
        GUARDED_ASSERTIONS,
        "sys.platform == \"plan9\"",
    ),
    // Review round 3: a helper call before a nested exit is not a certain
    // assertion, so the arm may leave without checking anything.
    (
        "mode",
        "    if os.environ.get(\"CI\"):\n        if mode:\n            cleanup()\n            return\n        assert is_adult(18) is True\n    else:\n        assert is_adult(18) is True",
        GUARDED_ASSERTIONS,
        "os.environ.get(\"CI\")",
    ),
    // Publication review: an assertion that a block inside the guard
    // swallows is still one the guard can keep from running.
    (
        "",
        "    if os.environ.get(\"RUN_SLOW\"):\n        with contextlib.suppress(AssertionError):\n            assert is_adult(18) is True",
        GUARDED_ASSERTIONS,
        "os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "",
        "    if os.environ.get(\"RUN_SLOW\"):\n        try:\n            assert is_adult(18) is True\n        except AssertionError as error:\n            tools.fail(str(error))",
        GUARDED_ASSERTIONS,
        "os.environ.get(\"RUN_SLOW\")",
    ),
    // ... a write that only runs when the key is there does not fill it in,
    // nor does one under a condition on another key.
    (
        "monkeypatch",
        "    if \"RUN_SLOW\" in os.environ:\n        monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "monkeypatch",
        "    if \"CI\" not in os.environ:\n        monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    // Second publication review: a failure call that may never run checks
    // nothing, a default stands for a set key, `clear=False` empties nothing,
    // and a handler that prints swallows.
    (
        "",
        "    if os.environ.get(\"RUN_SLOW\"):\n        assert is_adult(18) is True\n    else:\n        try:\n            import json\n        except ImportError:\n            pytest.fail(\"json\")",
        GUARDED_ASSERTIONS,
        "os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "",
        "    if os.environ.get(\"RUN_SLOW\"):\n        assert is_adult(18) is True\n    else:\n        for name in []:\n            pytest.fail(name)",
        GUARDED_ASSERTIONS,
        "os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "monkeypatch",
        "    if not os.environ.get(\"RUN_SLOW\", \"1\"):\n        monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "",
        "    with mock.patch.dict(os.environ, {\"OTHER_FLAG\": \"1\"}, clear=False):\n        if os.environ.get(\"RUN_SLOW\"):\n            assert is_adult(18) is True",
        GUARDED_ASSERTIONS,
        "os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "",
        "    try:\n        assert is_adult(18) is True\n    except AssertionError as error:\n        print(error)\n    if sys.platform == \"plan9\":\n        assert is_adult(17) is False",
        GUARDED_ASSERTIONS,
        "sys.platform == \"plan9\"",
    ),
    // Third publication review: `pytest.fail` in a `try` body that may leave
    // before it, and `expanduser`, which reads the home directory's key only.
    (
        "",
        "    if os.environ.get(\"RUN_SLOW\"):\n        assert is_adult(18) is True\n    else:\n        try:\n            import json\n            pytest.fail(\"json\")\n        except ImportError:\n            pass",
        GUARDED_ASSERTIONS,
        "os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "monkeypatch",
        "    monkeypatch.setenv(\"OTHER_FLAG\", \"1\")\n    if not os.path.expanduser(\"~\"):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.path.expanduser(\"~\")",
    ),
    // Closing review: `except BaseException` does catch `pytest.fail`, and a
    // hand-written raises that calls nothing checks nothing.
    (
        "",
        "    try:\n        is_adult(None)\n        pytest.fail(\"no raise\")\n    except BaseException:\n        pass\n    if sys.platform == \"plan9\":\n        assert is_adult(17) is False",
        GUARDED_ASSERTIONS,
        "sys.platform == \"plan9\"",
    ),
    (
        "",
        "    try:\n        import json\n    except Exception:\n        pass\n    else:\n        pytest.fail(\"json\")\n    if sys.platform == \"plan9\":\n        assert is_adult(17) is False",
        GUARDED_ASSERTIONS,
        "sys.platform == \"plan9\"",
    ),
    // ... and one after a `return` never runs.
    (
        "",
        "    try:\n        is_adult(None)\n        return\n        pytest.fail(\"no raise\")\n    except Exception:\n        pass\n    if sys.platform == \"plan9\":\n        assert is_adult(17) is False",
        GUARDED_ASSERTIONS,
        "sys.platform == \"plan9\"",
    ),
    // Exact-head review: a raised skip fails nothing, and an unknown context
    // manager may swallow `pytest.fail`.
    (
        "",
        "    try:\n        is_adult(None)\n    except Exception:\n        pass\n    else:\n        raise pytest.skip.Exception(\"no raise\")\n    if sys.platform == \"plan9\":\n        assert is_adult(18) is True",
        GUARDED_ASSERTIONS,
        "sys.platform == \"plan9\"",
    ),
    (
        "",
        "    if sys.platform == \"plan9\":\n        assert is_adult(18) is True\n    else:\n        with tolerant():\n            pytest.fail(\"plan9 only\")",
        GUARDED_ASSERTIONS,
        "sys.platform == \"plan9\"",
    ),
    // #21368: false-`exposed` shapes the reader used to credit.
    (
        "",
        "    sys.argv = []\n    if sys.platform == \"plan9\":\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "sys.platform == \"plan9\"",
    ),
    (
        "",
        "    for _ in range(1):\n        if not os.environ.get(\"RUN_SLOW\"):\n            return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "",
        "    with mock.patch.dict(os.environ, {}):\n        if not os.environ.get(\"RUN_SLOW\"):\n            return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "",
        "    try:\n        if not os.environ.get(\"RUN_SLOW\"):\n            return\n    except Exception:\n        pass\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "monkeypatch",
        "    KEY = \"RUN_SLOW\"\n    monkeypatch.setenv(\"OTHER_FLAG\", \"1\")\n    if not os.environ.get(KEY):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(KEY)",
    ),
    (
        "monkeypatch",
        "    monkeypatch.setenv(\"OTHER_FLAG\", \"1\")\n    if \"RUN_SLOW\" not in os.environ.keys():\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "\"RUN_SLOW\" not in os.environ.keys()",
    ),
    (
        "monkeypatch",
        "    monkeypatch.setenv(\"OTHER_FLAG\", \"1\")\n    if os.path.expandvars(\"$RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "os.path.expandvars(\"$RUN_SLOW\")",
    ),
    (
        "",
        "    if not os.environ.get(\"RUN_SLOW\"):\n        raise pytest.skip.Exception(\"slow\")\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "monkeypatch",
        "    monkeypatch.setenv(\"OTHER_FLAG\", \"1\")\n    if not os.path.exists(\"/opt/data\"):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.path.exists(\"/opt/data\")",
    ),
    (
        "monkeypatch",
        "    monkeypatch.setenv(\"A\", \"1\")\n    if not (os.environ.get(\"A\") and os.environ.get(\"B\")):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not (os.environ.get(\"A\") and os.environ.get(\"B\"))",
    ),
    (
        "monkeypatch",
        "    monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    monkeypatch.undo()\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "monkeypatch",
        "    with monkeypatch.context() as patch:\n        patch.setenv(\"RUN_SLOW\", \"1\")\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "monkeypatch",
        "    if not os.environ.get(\"RUN_SLOW\"):\n        monkeypatch.delenv(\"RUN_SLOW\", raising=False)\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "",
        "    with mock.patch.dict(os.environ, {\"OTHER_FLAG\": \"1\"}, clear=True):\n        pass\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "monkeypatch",
        "    name = \"OTHER_FLAG\"\n    monkeypatch.setitem(os.environ, name, \"1\")\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "monkeypatch",
        "    KEY = \"RUN_SLOW\"\n    KEY = os.environ.get(\"OTHER_FLAG\")\n    monkeypatch.setenv(KEY, \"1\")\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
    (
        "monkeypatch",
        "    with monkeypatch.context() as outer:\n        with monkeypatch.context() as inner:\n            outer.setenv(\"RUN_SLOW\", \"1\")\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        GUARDED_EXIT,
        "not os.environ.get(\"RUN_SLOW\")",
    ),
];

#[test]
fn a_guard_the_test_sets_too_late_or_elsewhere_stays_a_guard() -> Result<(), String> {
    for (params, body, control, condition) in MISSED_GUARDS {
        assert_eq!(
            guard_of(params, body)?,
            Some((control, condition.to_string())),
            "{params}: {body}"
        );
        assert_eq!(
            class_with_tests(&function_with(params, body))?,
            ExposureClass::StaticUnknown,
            "{params}: {body}"
        );
    }
    Ok(())
}

/// The key a test sets is its own however the file imports `os`.
#[test]
fn an_environment_key_is_read_through_every_import_of_os() -> Result<(), String> {
    for (import, environ) in [
        ("import os.path", "os.environ"),
        ("import os as system", "system.environ"),
        ("from os import environ", "environ"),
        ("from os import environ as env", "env"),
        ("from tools import os", "os.environ"),
    ] {
        for (key, expected) in [
            ("RUN_SLOW", ExposureClass::Exposed),
            ("OTHER_FLAG", ExposureClass::StaticUnknown),
        ] {
            // Only a name known to be `os.environ` tells one key from another.
            let known = import != "import os.path" && import != "from tools import os";
            if !known && key == "OTHER_FLAG" {
                continue;
            }
            let source = format!(
                "{import}\nfrom src.ages import is_adult\n\n\ndef test_threshold(monkeypatch):\n    monkeypatch.setenv(\"{key}\", \"1\")\n    if not {environ}.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True\n"
            );
            assert_eq!(class_with_tests(&source)?, expected, "{source}");
        }
    }
    Ok(())
}

/// Setting a key does not set what `os.path.exists` or `os.name` read through
/// a name of their own, while `expanduser` may read the key.
#[test]
fn a_part_of_os_is_not_set_by_an_environment_key() -> Result<(), String> {
    for (import, condition, expected) in [
        (
            "from os import path",
            "not path.exists(\"/opt/data\")",
            ExposureClass::StaticUnknown,
        ),
        (
            "import os.path as osp",
            "not osp.exists(\"/opt/data\")",
            ExposureClass::StaticUnknown,
        ),
        (
            "from os import name",
            "name == \"nt\"",
            ExposureClass::StaticUnknown,
        ),
        (
            "from os import path",
            "path.expanduser(\"~\") != \"/tmp\"",
            ExposureClass::Exposed,
        ),
    ] {
        let source = format!(
            "{import}\nfrom src.ages import is_adult\n\n\ndef test_threshold(monkeypatch):\n    monkeypatch.setenv(\"HOME\", \"/tmp\")\n    if {condition}:\n        return\n    assert is_adult(18) is True\n"
        );
        assert_eq!(class_with_tests(&source)?, expected, "{source}");
    }
    Ok(())
}

/// The counting scan reads each block once, however deep swallowing blocks
/// nest (closing review: a rescan per level doubled the time at each one).
#[test]
fn deep_swallowing_blocks_are_read_without_rescanning() -> Result<(), String> {
    let mut body = String::new();
    for depth in 0..40 {
        body.push_str(&format!("{}try:\n", "    ".repeat(depth + 1)));
    }
    body.push_str(&format!("{}is_adult(None)\n", "    ".repeat(41)));
    for depth in (0..40).rev() {
        let indent = "    ".repeat(depth + 1);
        body.push_str(&format!("{indent}except Exception:\n{indent}    pass\n"));
    }
    body.push_str("    if sys.platform == \"plan9\":\n        assert is_adult(18) is True");
    assert_eq!(
        guard_of("", &body)?,
        Some((GUARDED_ASSERTIONS, "sys.platform == \"plan9\"".to_string()))
    );
    Ok(())
}

/// The honest twins of [`MISSED_GUARDS`]: what the test sets before the
/// guard, on every path, is its own; a context manager known to let a
/// failure through keeps its block's assertion certain; an arm whose nested
/// branch asserts on every path still asserts.
#[test]
fn what_the_test_sets_first_or_asserts_on_every_path_keeps_credit() -> Result<(), String> {
    for (params, body) in [
        (
            "monkeypatch",
            "    monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    for _ in range(2):\n        if os.environ.get(\"RUN_SLOW\"):\n            assert is_adult(18) is True",
        ),
        (
            "monkeypatch",
            "    monkeypatch.delenv(\"RUN_SLOW\", raising=False)\n    if \"RUN_SLOW\" not in os.environ:\n        assert is_adult(18) is True",
        ),
        (
            "monkeypatch",
            "    monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    if os.environ[\"RUN_SLOW\"] == \"1\":\n        assert is_adult(18) is True",
        ),
        (
            "monkeypatch",
            "    name = \"RUN_\" + \"SLOW\"\n    monkeypatch.setenv(name, \"1\")\n    if not os.getenv(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        ),
        (
            "",
            "    os.environ[\"RUN_SLOW\"] = \"1\"\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        ),
        (
            "",
            "    sys.platform = \"plan9\"\n    if sys.platform == \"plan9\":\n        assert is_adult(18) is True",
        ),
        (
            "",
            "    if sys.platform == \"plan9\":\n        with warnings.catch_warnings():\n            assert is_adult(18) is True\n        return\n    assert is_adult(18) is True",
        ),
        (
            "self",
            "    if sys.platform == \"plan9\":\n        with self.subTest(age=18):\n            assert is_adult(18) is True\n        return\n    assert is_adult(18) is True",
        ),
        (
            "expected",
            "    if sys.platform == \"plan9\":\n        if expected:\n            assert is_adult(18) is True\n        else:\n            assert is_adult(18) is False\n    else:\n        assert is_adult(18) is True",
        ),
        (
            "",
            "    if sys.platform == \"plan9\":\n        if os.name == \"nt\":\n            assert is_adult(18) is True\n        else:\n            assert is_adult(18) is True\n    else:\n        assert is_adult(18) is True",
        ),
        // Review round 1: a key the reader cannot name is the test's own
        // once it set any key; a loop, `try` body or both arms set what they
        // write; an arm's own write holds for its nested `if`; a raise of
        // `AssertionError` or `pytest.fail` asserts.
        (
            "monkeypatch",
            "    monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    if not os.environ.get(\"RUN_\" + \"SLOW\"):\n        return\n    assert is_adult(18) is True",
        ),
        (
            "monkeypatch",
            "    for key, value in {\"RUN_SLOW\": \"1\"}.items():\n        monkeypatch.setenv(key, value)\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        ),
        (
            "monkeypatch",
            "    try:\n        monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    except Exception:\n        pass\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        ),
        (
            "monkeypatch",
            "    if sys.version_info >= (3, 12):\n        monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    else:\n        monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        ),
        (
            "monkeypatch",
            "    if os.environ.get(\"A\"):\n        monkeypatch.setenv(\"B\", \"1\")\n        if os.environ.get(\"B\"):\n            assert is_adult(18) is True\n    else:\n        assert is_adult(18) is True",
        ),
        (
            "",
            "    if sys.platform == \"plan9\":\n        assert is_adult(18) is True\n    else:\n        raise AssertionError(\"plan9 only\")",
        ),
        (
            "",
            "    if sys.platform == \"plan9\":\n        assert is_adult(18) is True\n    else:\n        pytest.fail(\"plan9 only\")",
        ),
        // Review round 2: an arm that leaves keeps the other arm's writes;
        // pytest's own context managers let a failure through; a handler
        // that fails the test again, and `suppress` of another exception,
        // swallow nothing; a nested `if` that asserts before it returns
        // does not stop its arm.
        (
            "monkeypatch, flag",
            "    if flag:\n        monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    else:\n        pytest.skip(\"no\")\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        ),
        (
            "caplog",
            "    if os.name == \"nt\":\n        with caplog.at_level(10):\n            assert is_adult(18) is True\n        return\n    assert is_adult(19) is True",
        ),
        (
            "",
            "    try:\n        assert is_adult(18) is True\n    except AssertionError:\n        pytest.fail(\"no\")\n    if os.name == \"nt\":\n        assert is_adult(19) is True",
        ),
        (
            "",
            "    with contextlib.suppress(ValueError):\n        assert is_adult(18) is True\n    if os.name == \"nt\":\n        assert is_adult(19) is True",
        ),
        (
            "",
            "    if os.name == \"nt\":\n        if sys.maxsize > 2**32:\n            assert is_adult(18) is True\n            return\n        assert is_adult(19) is True\n    else:\n        assert is_adult(20) is True",
        ),
        // Review round 3: an arm that leaves through a nested `if` or
        // `pytest.fail` keeps the other arm's writes.
        (
            "monkeypatch, first, second",
            "    if first:\n        monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    elif second:\n        pytest.skip(\"no\")\n    else:\n        pytest.fail(\"no\")\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        ),
        // Publication review: the mapping's own parameter name is not a key;
        // a missing key is filled in; an arm a test input chooses runs for
        // one of the rows; `os.path` reads the environment too; pytest's own
        // patch block and `pytest.raises` keep an arm's assertion certain;
        // a handler that keeps the error may still fail the test.
        (
            "",
            "    with mock.patch.dict(os.environ, values={\"RUN_SLOW\": \"1\"}):\n        if os.environ.get(\"RUN_SLOW\"):\n            assert is_adult(18) is True",
        ),
        (
            "",
            "    if \"RUN_SLOW\" not in os.environ:\n        os.environ[\"RUN_SLOW\"] = \"1\"\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        ),
        (
            "monkeypatch",
            "    if not os.environ.get(\"RUN_SLOW\"):\n        monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    if os.getenv(\"RUN_SLOW\"):\n        assert is_adult(18) is True",
        ),
        (
            "monkeypatch",
            "    if os.getenv(\"RUN_SLOW\") is not None:\n        pass\n    else:\n        monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    if os.getenv(\"RUN_SLOW\"):\n        assert is_adult(18) is True",
        ),
        (
            "monkeypatch, slow",
            "    if slow:\n        monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        ),
        (
            "monkeypatch",
            "    monkeypatch.setenv(\"HOME\", \"/tmp\")\n    if os.path.expanduser(\"~\") != \"/tmp\":\n        return\n    assert is_adult(18) is True",
        ),
        (
            "monkeypatch",
            "    if sys.platform == \"win32\":\n        with monkeypatch.context() as patch:\n            patch.setenv(\"A\", \"1\")\n            assert is_adult(18) is True\n        return\n    assert is_adult(18) is True",
        ),
        (
            "",
            "    if sys.platform == \"win32\":\n        if sys.maxsize > 2**32:\n            with pytest.raises(TypeError):\n                is_adult(None)\n            return\n        assert is_adult(18) is True\n    else:\n        assert is_adult(18) is True",
        ),
        (
            "",
            "    failed = None\n    try:\n        assert is_adult(18) is True\n    except AssertionError as error:\n        failed = error\n    if sys.platform == \"win32\":\n        assert is_adult(17) is False\n    if failed:\n        raise failed",
        ),
        // Second publication review: only the first handler that catches the
        // failure decides; a key removed when present or set when it is not
        // the value asked for is the test's own; what a nested block of an
        // arm sets holds for the arm's next `if`.
        (
            "",
            "    try:\n        assert is_adult(18) is True\n    except AssertionError:\n        raise\n    except Exception:\n        pass\n    if sys.platform == \"plan9\":\n        assert is_adult(17) is False",
        ),
        (
            "",
            "    if \"RUN_SLOW\" in os.environ:\n        del os.environ[\"RUN_SLOW\"]\n    if not os.environ.get(\"RUN_SLOW\"):\n        assert is_adult(18) is True",
        ),
        (
            "monkeypatch",
            "    if os.environ.get(\"RUN_SLOW\") != \"1\":\n        monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    if os.environ.get(\"RUN_SLOW\"):\n        assert is_adult(18) is True",
        ),
        (
            "monkeypatch",
            "    if os.environ.get(\"RUN_SLOW\", \"\") == \"\":\n        monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        ),
        (
            "",
            "    if sys.platform == \"plan9\":\n        assert is_adult(18) is True\n    else:\n        with mock.patch.dict(os.environ, {\"RUN_SLOW\": \"1\"}):\n            if os.environ.get(\"RUN_SLOW\"):\n                assert is_adult(18) is True",
        ),
        (
            "monkeypatch",
            "    if sys.platform == \"plan9\":\n        assert is_adult(18) is True\n    else:\n        if \"RUN_SLOW\" not in os.environ:\n            monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n        if os.environ.get(\"RUN_SLOW\"):\n            assert is_adult(18) is True",
        ),
        // Third publication review: every spelling of a removal, and a default
        // that is falsy or differs from the value asked for.
        (
            "",
            "    saved = None\n    if \"RUN_SLOW\" in os.environ:\n        saved = os.environ.pop(\"RUN_SLOW\")\n    if os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        ),
        (
            "monkeypatch",
            "    if \"RUN_SLOW\" in os.environ:\n        monkeypatch.delitem(os.environ, \"RUN_SLOW\")\n    if os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        ),
        (
            "monkeypatch",
            "    if \"RUN_SLOW\" in os.environ:\n        monkeypatch.delenv(name=\"RUN_SLOW\")\n    if os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        ),
        (
            "monkeypatch",
            "    if not os.environ.get(\"RUN_SLOW\", False):\n        monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        ),
        (
            "monkeypatch",
            "    if os.environ.get(\"RUN_SLOW\", \"0\") != \"1\":\n        monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        ),
        (
            "monkeypatch",
            "    if os.getenv(\"RUN_SLOW\", \"0\") == \"0\":\n        monkeypatch.setenv(\"RUN_SLOW\", \"1\")\n    if not os.environ.get(\"RUN_SLOW\"):\n        return\n    assert is_adult(18) is True",
        ),
        // Closing review: `except Exception` does not catch `pytest.fail`, and
        // no handler watches the `else`, so a hand-written `pytest.raises`
        // still checks.
        (
            "",
            "    try:\n        is_adult(None)\n    except Exception:\n        pass\n    else:\n        pytest.fail(\"no raise\")\n    if sys.platform == \"plan9\":\n        assert is_adult(18) is True",
        ),
        (
            "",
            "    try:\n        is_adult(None)\n        pytest.fail(\"no raise\")\n    except Exception:\n        pass\n    if sys.platform == \"plan9\":\n        assert is_adult(18) is True",
        ),
        (
            "",
            "    with contextlib.suppress(Exception):\n        is_adult(None)\n        pytest.fail(\"no raise\")\n    if sys.platform == \"plan9\":\n        assert is_adult(18) is True",
        ),
        (
            "",
            "    if sys.platform == \"plan9\":\n        assert is_adult(18) is True\n    try:\n        is_adult(None)\n    except Exception:\n        return\n    pytest.fail(\"no raise\")",
        ),
        (
            "",
            "    try:\n        is_adult(None)\n    except Exception:\n        pass\n    else:\n        raise RuntimeError(\"no raise\")\n    if sys.platform == \"plan9\":\n        assert is_adult(18) is True",
        ),
    ] {
        assert_eq!(guard_of(params, body)?, None, "{params}: {body}");
        // `self` and `expected` need a class or a parametrize mark to read
        // at all; their guard reading is what this pins.
        if matches!(params, "" | "monkeypatch" | "caplog") {
            assert_eq!(
                class_with_tests(&function_with(params, body))?,
                ExposureClass::Exposed,
                "{params}: {body}"
            );
        }
    }
    Ok(())
}
