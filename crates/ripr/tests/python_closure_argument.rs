//! #18096: a changed literal argument of a call to a short-circuiting local
//! closure is not `exposed` when every strong related call settles the
//! closure's guard before the argument is read.
//!
//! The owner defines `permitted(name)` as `user is None or user.has_perm(...)`.
//! Controls: a test whose `user` object distinguishes the two names, a pure
//! closure whose result is asserted exactly, and a closure whose guard reads
//! its own argument all stay `exposed`.

#![cfg(feature = "lang-python")]

use std::path::{Path, PathBuf};
use std::process::Command;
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

const EVENTS: &str = "def get_objects(user=None):\n    events = []\n\n    def permitted(model_name):\n        return user is None or user.has_perm(f\"core.view_{model_name}\")\n\n    if permitted(\"medication\"):\n        events.append(\"medication\")\n    if permitted(\"note\"):\n        events.append(\"note\")\n    return events\n";

const NO_USER_TEST: &str = "from shop.timeline import get_objects\n\n\ndef test_all_events_without_user():\n    assert get_objects() == [\"medication\", \"note\"]\n";

const USER_OBJECT_TEST: &str = "from shop.timeline import get_objects\n\n\nclass Viewer:\n    def has_perm(self, permission):\n        return permission == \"core.view_note\"\n\n\ndef test_all_events_without_user():\n    assert get_objects() == [\"medication\", \"note\"]\n\n\ndef test_viewer_sees_notes_only():\n    assert get_objects(Viewer()) == [\"note\"]\n";

const PURE: &str =
    "def label():\n    def fmt(x):\n        return x.upper()\n\n    return fmt(\"a\")\n";

const PURE_TEST: &str =
    "from shop.timeline import label\n\n\ndef test_label():\n    assert label() == \"A\"\n";

/// The guard reads the closure's own argument, so no call settles it.
const OWN_ARGUMENT: &str = "def get_objects(user=None):\n    events = []\n\n    def permitted(model_name):\n        return model_name is None or user.has_perm(model_name)\n\n    if permitted(\"medication\"):\n        events.append(\"medication\")\n    return events\n";

/// `user` is rebound before the closure runs, so the default says nothing.
const REBOUND: &str = "def get_objects(user=None):\n    events = []\n\n    def permitted(model_name):\n        return user is None or user.has_perm(f\"core.view_{model_name}\")\n\n    user = \"admin\"\n    if permitted(\"medication\"):\n        events.append(\"medication\")\n    return events\n";

fn write(root: &Path, relative: &str, text: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("mkdir {relative}: {error}"))?;
    }
    std::fs::write(&path, text).map_err(|error| format!("write {relative}: {error}"))
}

/// Classification of the one finding after editing `from` to `to` in `source`.
fn classify(
    label: &str,
    source: &str,
    tests: &str,
    from: &str,
    to: &str,
) -> Result<String, String> {
    classify_if_any(label, source, tests, from, to)?
        .ok_or_else(|| format!("expected one finding for {label}"))
}

fn classify_if_any(
    label: &str,
    source: &str,
    tests: &str,
    from: &str,
    to: &str,
) -> Result<Option<String>, String> {
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "ripr-18096-{label}-{}-{counter}",
        std::process::id()
    ));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|error| format!("clear temp: {error}"))?;
    }
    let _guard = TempRoot(dir.clone());
    let root = dir.join("repo");
    write(
        &root,
        "pyproject.toml",
        "[project]\nname = \"shop\"\nversion = \"0.1.0\"\n\n[tool.pytest.ini_options]\ntestpaths = [\"tests\"]\n",
    )?;
    write(&root, "shop/__init__.py", "")?;
    write(&root, "shop/timeline.py", source)?;
    write(&root, "tests/test_timeline.py", tests)?;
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
    if !source.contains(from) {
        return Err(format!("source lacks `{from}`"));
    }
    write(&root, "shop/timeline.py", &source.replacen(from, to, 1))?;
    fixture_git_ok(&root, &["commit", "-q", "-am", "edit"])?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&root)
        .args(["check", "--base", "HEAD~1", "--format", "json"])
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|error| format!("json: {error}\n{text}"))?;
    let findings = value["findings"]
        .as_array()
        .ok_or_else(|| format!("no findings array:\n{text}"))?;
    if findings.is_empty() {
        return Ok(None);
    }
    let [finding] = findings.as_slice() else {
        return Err(format!("expected one finding:\n{text}"));
    };
    finding["classification"]
        .as_str()
        .map(|class| Some(class.to_string()))
        .ok_or_else(|| format!("no classification:\n{text}"))
}

#[test]
fn closure_argument_never_read_under_no_user_calls_is_weakly_exposed() -> Result<(), String> {
    let class = classify(
        "none",
        EVENTS,
        NO_USER_TEST,
        "permitted(\"medication\")",
        "permitted(\"note\")",
    )?;
    assert_eq!(class, "weakly_exposed");
    Ok(())
}

#[test]
fn user_object_that_tells_the_names_apart_stays_exposed() -> Result<(), String> {
    let class = classify(
        "viewer",
        EVENTS,
        USER_OBJECT_TEST,
        "permitted(\"medication\")",
        "permitted(\"note\")",
    )?;
    assert_eq!(class, "exposed");
    Ok(())
}

#[test]
fn pure_closure_with_an_exact_result_stays_exposed() -> Result<(), String> {
    let class = classify("pure", PURE, PURE_TEST, "fmt(\"a\")", "fmt(\"b\")")?;
    assert_eq!(class, "exposed");
    Ok(())
}

#[test]
fn guard_over_the_closures_own_argument_stays_exposed() -> Result<(), String> {
    let tests = "from shop.timeline import get_objects\n\n\ndef test_events():\n    assert get_objects() == [\"medication\"]\n";
    let class = classify(
        "own",
        OWN_ARGUMENT,
        tests,
        "permitted(\"medication\")",
        "permitted(\"note\")",
    )?;
    assert_ne!(class, "weakly_exposed");
    Ok(())
}

#[test]
fn rebound_guard_variable_is_not_read_from_the_default() -> Result<(), String> {
    let tests = "from shop.timeline import get_objects\n\n\ndef test_events():\n    assert get_objects() == []\n";
    let class = classify(
        "rebound",
        REBOUND,
        tests,
        "permitted(\"medication\")",
        "permitted(\"note\")",
    )?;
    assert_ne!(class, "weakly_exposed");
    Ok(())
}

/// An unreachable element contributes no behavior. A call in the iterable,
/// filter or fallback still runs and must keep its finding.
#[test]
fn skipped_comprehension_element_is_not_an_observed_edit() -> Result<(), String> {
    let tests =
        "from shop.timeline import lookup\n\ndef test_lookup():\n    assert lookup() == 'before'\n";
    for (label, expression, skipped) in [
        (
            "false",
            "[f('before') for f in (str,) if False] or 'before'",
            true,
        ),
        ("empty", "{f('before') for f in ()} or 'before'", true),
        ("dict", "{0: f('before') for f in []} or 'before'", true),
        (
            "key",
            "{f('before'): 0 for f in (str,) if False} or 'before'",
            true,
        ),
        ("live", "[f('before') for f in (str,) if True][0]", false),
        (
            "iterable",
            "[item for item in f('before') if False] or seen[0]",
            false,
        ),
        (
            "filter",
            "[item for item in (str,) if f('before') if False] or seen[0]",
            false,
        ),
        ("sibling", "[item for item in ()] or f('before')", false),
    ] {
        let prefix = if skipped {
            "def lookup(flag=None):\n    def f(x):\n        return flag is None or x\n"
        } else {
            "def lookup():\n    seen = []\n    def f(x):\n        seen.append(x)\n        return x\n"
        };
        let source = format!("{prefix}    return {expression}\n");
        let result = classify_if_any(label, &source, tests, "f('before')", "f('change')")?;
        assert_eq!(result.is_none(), skipped, "{label}");
    }
    // Token positions on the two sides need not agree. The extra space
    // moves the call, but it remains in the unreachable element.
    let spaced = "def lookup():\n    return [ f('before') for f in ()] or 'before'\n";
    for (label, from, to) in [
        ("tighten", "[ f('before')", "[f('change')"),
        ("widen", "[ f('before')", "[   f('change')"),
    ] {
        assert_eq!(
            classify_if_any(label, spaced, tests, from, to)?,
            None,
            "{label}"
        );
    }
    Ok(())
}

/// A comprehension target or lambda parameter can supply the callable even
/// when an outer closure of that name would ignore its argument (#19111).
#[test]
fn expression_local_callee_keeps_the_observed_argument() -> Result<(), String> {
    // Compare the full result so the independent list-element alignment
    // gate does not decide the verdict for a subscripted comprehension.
    let tests = "from shop.timeline import lookup\n\ndef test_lookup():\n    assert [lookup()] == ['before']\n";
    for (label, expression) in [
        ("list", "[permitted('before') for permitted in (str,)][0]"),
        ("set", "{permitted('before') for permitted in (str,)}.pop()"),
        (
            "dict",
            "{0: permitted('before') for permitted in (str,)}[0]",
        ),
        (
            "generator",
            "next(permitted('before') for permitted in (str,))",
        ),
        (
            "destructured",
            "[permitted('before') for permitted, _ in [(str, 0)]][0]",
        ),
        (
            "outer",
            "[[permitted('before') for _ in (0,)] for permitted in (str,)][0][0]",
        ),
        (
            "multiline",
            "[\n        permitted('before')\n        for permitted in (str,)\n    ][0]",
        ),
        (
            "lambda",
            "(lambda permitted:\n        permitted('before')\n    )(str)",
        ),
    ] {
        let source = format!(
            "def lookup(flag=None):\n    def permitted(x):\n        return flag is None or x\n    return {expression}\n"
        );
        assert_eq!(
            classify(label, &source, tests, "'before'", "'changed'")?,
            "exposed",
            "{label}"
        );
    }
    Ok(())
}

/// The first iterable runs outside the comprehension scope. A separate
/// expression on the same physical line also keeps the real closure.
#[test]
fn outer_closure_still_ignores_the_argument_outside_the_shadow() -> Result<(), String> {
    let tests =
        "from shop.timeline import lookup\n\ndef test_lookup():\n    assert [lookup()] == [True]\n";
    for (label, expression) in [
        (
            "iterable",
            "[permitted for permitted in (permitted('before'),)][0]",
        ),
        (
            "sibling",
            "([permitted for permitted in (str,)], permitted('before'))[1]",
        ),
    ] {
        let source = format!(
            "def lookup(flag=None):\n    def permitted(x):\n        return flag is None or x\n    return {expression}\n"
        );
        assert_eq!(
            classify(label, &source, tests, "'before'", "'changed'")?,
            "weakly_exposed",
            "{label}"
        );
    }
    Ok(())
}

const INDEXED: &str = "def lookup(flag=None):\n    def permitted(x):\n        return flag is None or x\n    return [permitted('before') for permitted in (str,)][0]\n";
const PINNED: &str =
    "from shop.timeline import lookup\n\ndef test_lookup():\n    assert lookup() == 'before'\n";

/// An equality against the scalar at index zero sees the changed literal,
/// even though the body starts with a list comprehension (#19111).
#[test]
fn indexed_singleton_result_is_pinned_by_a_scalar_assertion() -> Result<(), String> {
    for (label, factory, old, new) in [
        ("text", "str", "'before'", "'change'"),
        ("number", "int", "10", "20"),
        ("flag", "bool", "True", "False"),
    ] {
        let source = INDEXED
            .replace("'before'", old)
            .replace("(str,)", &format!("({factory},)"));
        let test = PINNED.replace("'before'", old);
        assert_eq!(
            classify(label, &source, &test, old, new)?,
            "exposed",
            "{label}"
        );
    }
    let explicit = PINNED.replace("assert lookup()", "assert lookup(None)");
    assert_eq!(
        classify("explicit", INDEXED, &explicit, "'before'", "'change'")?,
        "exposed"
    );
    Ok(())
}

/// A same-named callable can ignore its argument. Nor does indexing a
/// collection establish that the edited item was selected.
#[test]
fn indexed_return_requires_an_unshadowed_constructor_and_an_observed_result() -> Result<(), String>
{
    let stable = "def stable(value):\n    return 'before'\n\n";
    let prefix = "    return [";
    for (label, source) in [
        ("global", format!("{stable}str = stable\n{INDEXED}")),
        (
            "local",
            format!(
                "{stable}{}",
                INDEXED.replace(prefix, "    str = stable\n    return [")
            ),
        ),
        (
            "nested",
            INDEXED.replace(
                prefix,
                "    def str(value):\n        return 'before'\n    return [",
            ),
        ),
        (
            "parameter",
            format!(
                "{stable}{}",
                INDEXED.replace("flag=None", "flag=None, str=stable")
            ),
        ),
        (
            "multiple",
            format!("{stable}{}", INDEXED.replace("(str,)", "(stable, str)")),
        ),
        (
            "custom",
            format!("{stable}{}", INDEXED.replace("(str,)", "(stable,)")),
        ),
        (
            "unselected",
            INDEXED.replace(
                "[permitted('before') for permitted in (str,)][0]",
                "['before', str('before')][0]",
            ),
        ),
        (
            "early",
            INDEXED.replace(
                prefix,
                "    if flag is None:\n        return 'before'\n    return [",
            ),
        ),
    ] {
        assert_ne!(
            classify(label, &source, PINNED, "('before')", "('change')")?,
            "exposed",
            "{label}"
        );
    }
    let unchanged = PINNED.replace("lookup() == 'before'", "len(lookup()) == 6");
    assert_ne!(
        classify("length", INDEXED, &unchanged, "'before'", "'change'")?,
        "exposed"
    );
    Ok(())
}

/// A function of the owner's module replaces the constructor before the test
/// reads the result, so the literal is not what the owner returns (#19111).
#[test]
fn an_owner_module_that_reaches_the_builtins_keeps_the_weak_reading() -> Result<(), String> {
    let test = "from shop.timeline import install, lookup\n\ndef test_lookup():\n    install()\n    assert lookup() == 'before'\n";
    let apart = "from shop.timeline import install, lookup\n\ndef test_install():\n    install()\n\ndef test_lookup():\n    assert lookup() == 'before'\n";
    for (label, install) in [
        ("subscript", "    __builtins__['str'] = stable\n"),
        (
            "alias",
            "    table = __builtins__\n    table['str'] = stable\n",
        ),
        ("update", "    __builtins__.update(str=stable)\n"),
        ("module", "    import builtins\n    builtins.str = stable\n"),
        ("renamed", "    import builtins as b\n    b.str = stable\n"),
    ] {
        let source = format!(
            "def stable(value):\n    return 'before'\n\ndef install():\n{install}\n{INDEXED}"
        );
        // A call in the asserting test is a statement of its own to doubt; in
        // a test before it, only this rule withholds the credit.
        for (caller, test) in [("same", test), ("apart", apart)] {
            let label = format!("{label}-{caller}");
            assert_ne!(
                classify(&label, &source, test, "('before')", "('change')")?,
                "exposed",
                "{label}"
            );
        }
    }
    let harmless = format!("def install():\n    return None\n\n{INDEXED}");
    assert_eq!(
        classify("harmless", &harmless, apart, "('before')", "('change')")?,
        "exposed"
    );
    Ok(())
}
