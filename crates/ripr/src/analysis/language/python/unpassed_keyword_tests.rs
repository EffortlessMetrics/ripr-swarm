#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Pins for guards on a keyword of `**kwargs` that no code passes (#23186;
//! RIPR-SPEC-0260, "Understood guard forms").

use super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::owners_tests::{extract_owners, extract_tests};
use super::unpassed_keyword::mark_unpassed_keywords;
use super::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const PLAIN: &str = "def test_a():\n    assert f(3) == 3\n";
const GUARD: &str = "if 'k' in kwargs:\n        x = x + 2\n    return x";

/// The class of the line holding `x + 2` in `def f(x, **kwargs)` with `body`,
/// when `test` follows the imports of the one test file.
fn class_of(body: &str, test: &str, more: &str) -> Result<ExposureClass, String> {
    let source = format!("def f(x, **kwargs):\n    {body}\n{more}");
    let (index, line) = source
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("x + 2"))
        .ok_or("the changed line stands in the source")?;
    let test = format!("import pytest\nfrom lib import f\n\n\n{test}");
    let sources: HashMap<PathBuf, String> = HashMap::from([
        (PathBuf::from("lib.py"), source.clone()),
        (PathBuf::from("tests/test_lib.py"), test.clone()),
    ]);
    let mut owners = extract_owners(Path::new("lib.py"), &source);
    mark_unpassed_keywords(&mut owners, std::iter::once(Path::new("lib.py")), &sources);
    classify_change_with_context(
        Path::new("lib.py"),
        index + 1,
        line,
        Some(&line.replace("x + 2", "x + 1")),
        &owners,
        &extract_tests(Path::new("tests/test_lib.py"), &test),
        PythonNoBehaviorContext::default(),
        Some(&source),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

#[test]
fn a_line_behind_a_keyword_no_code_passes_earns_no_credit() -> Result<(), String> {
    for body in [
        GUARD,
        "if x > 1 and 'k' in kwargs:\n        x = x + 2\n    return x",
        "if 'k' not in kwargs:\n        return x\n    return x + 2",
        "if not 'k' not in kwargs:\n        x = x + 2\n    return x",
        "if kwargs.get('k'):\n        x = x + 2\n    return x",
        "if kwargs.get('k', 0) == 5:\n        x = x + 2\n    return x",
        "if kwargs.get('k', 'a') != 'a':\n        x = x + 2\n    return x",
        "k = kwargs.get('k', None)\n    if k is None:\n        return x\n    else:\n        return x + 2",
        "k = kwargs.pop('k', MISSING)\n    if k is not MISSING:\n        x = x + 2\n    return x",
        // The function only reads `kwargs`, or stores another key.
        "k = kwargs.pop('k', None)\n    if kwargs:\n        raise TypeError\n    if k:\n        x = x + 2\n    return x",
        "kwargs['q'] = dict(**kwargs)\n    if 'k' in kwargs:\n        x = x + 2\n    return x",
    ] {
        assert_eq!(
            class_of(body, PLAIN, "")?,
            ExposureClass::WeaklyExposed,
            "{body}"
        );
    }
    // Another keyword, `key=` of a builtin that sorts, and a function handed
    // to code that passes no such keyword.
    for test in [
        "def run(fn):\n    return fn(3)\n\n\ndef test_a():\n    assert run(f) == 3\n",
        "def test_a():\n    assert f(3, q=1) == 3\n",
        "def test_a():\n    assert f(3) == 3\n    assert sorted([f(3)], k=1) == [3]\n",
    ] {
        assert_eq!(
            class_of(GUARD, test, "")?,
            ExposureClass::WeaklyExposed,
            "{test}"
        );
    }
    Ok(())
}

/// werkzeug's `sansio/request.py` passes `cls=` to the `parse_cookie` of
/// `sansio/http.py`, not to that of `http.py`.
#[test]
fn a_same_named_function_of_another_module_passes_nothing() -> Result<(), String> {
    let source = format!("def f(x, **kwargs):\n    {GUARD}\n");
    for (user, passed) in [
        (
            "from .other import f\n\n\ndef g(x, more):\n    return f(x, **more)\n",
            false,
        ),
        (
            "from .lib import f\n\n\ndef g(x, more):\n    return f(x, **more)\n",
            true,
        ),
        (
            "from . import other\n\n\ndef g(x, more):\n    return other.f(x, **more)\n",
            true,
        ),
        (
            "from .hands import f\n\n\ndef g(x, more):\n    return f(x, **more)\n",
            true,
        ),
    ] {
        let sources: HashMap<PathBuf, String> = [
            ("pkg/lib.py", source.as_str()),
            ("pkg/other.py", "def f(x, k=None):\n    return x\n"),
            ("pkg/hands.py", "from .lib import f\n"),
            ("pkg/user.py", user),
        ]
        .into_iter()
        .map(|(file, text)| (PathBuf::from(file), text.to_string()))
        .collect();
        let mut owners = extract_owners(Path::new("pkg/lib.py"), &source);
        mark_unpassed_keywords(
            &mut owners,
            std::iter::once(Path::new("pkg/lib.py")),
            &sources,
        );
        let owner = owners
            .iter()
            .find(|owner| owner.name == "f")
            .ok_or("the function is an owner")?;
        assert_eq!(
            owner.term_facts.unpassed_keywords().is_empty(),
            passed,
            "{user}"
        );
    }
    Ok(())
}

#[test]
fn a_keyword_some_code_may_pass_keeps_the_credit() -> Result<(), String> {
    for (test, more) in [
        ("def test_b():\n    assert f(3, k=1) == 5\n", ""),
        ("def test_b():\n    assert f(3, k=1) > 4\n", ""),
        (
            "g = partial(f, k=1)\n\n\ndef test_b():\n    assert g(3) == 5\n",
            "",
        ),
        (
            "def run(x):\n    return f(x, k=1)\n\n\ndef test_b():\n    assert run(3) == 5\n",
            "",
        ),
        ("def test_b():\n    h = f\n    assert h(3, k=1) == 5\n", ""),
        ("def test_b():\n    assert f(3, **{'k': 1}) == 5\n", ""),
        ("def test_b(more):\n    assert f(3, **more) == 5\n", ""),
        (
            "@pytest.mark.parametrize('func', [f])\ndef test_b(func):\n    assert func(3, k=1) == 5\n",
            "",
        ),
        // The keyword is handed on through a function of the module.
        (
            "import lib\n\n\ndef test_b():\n    assert lib.g(3, k=1) == 5\n",
            "\n\ndef g(x, **more):\n    return f(x, **more)\n",
        ),
        (
            "import lib\n\n\ndef test_b():\n    assert lib.TABLE['f'](3, k=1) == 5\n",
            "\n\nTABLE = {'f': f}\n",
        ),
        (
            "import lib\n\n\ndef test_b():\n    assert lib.g(3) == 5\n",
            "\n\ndef g(x, **more):\n    more.update(MORE)\n    return f(x, **more)\n",
        ),
        // The function is handed to other code, which passes the keyword.
        (
            "def run(fn):\n    return fn(3, k=1)\n\n\ndef test_b():\n    assert run(f) == 5\n",
            "",
        ),
        (
            "import lib\n\n\ndef test_b():\n    assert lib.run(f) == 5\n",
            "\n\ndef run(fn):\n    return fn(3, k=1)\n",
        ),
        (
            "class TestB:\n    def setup_method(self):\n        self.fn = f\n\n    def test_b(self):\n        assert self.fn(3, k=1) == 5\n",
            "",
        ),
        (
            "TABLE = {}\nTABLE['a'] = f\n\n\ndef test_b():\n    assert TABLE['a'](3, k=1) == 5\n",
            "",
        ),
        (
            "TABLE = []\nTABLE.append(f)\n\n\ndef test_b():\n    assert TABLE[0](3, k=1) == 5\n",
            "",
        ),
        (
            "@pytest.fixture(name='g')\ndef made():\n    return f\n\n\ndef test_b(g):\n    assert g(3, k=1) == 5\n",
            "",
        ),
        // A wrapper adds it.
        (
            "def keep(fn):\n    def inner(*a, **more):\n        more['k'] = 1\n        return fn(*a, **more)\n    return inner\n\n\ndef test_b():\n    assert keep(f)(3) == 5\n",
            "",
        ),
        // A decorated forwarder.
        (
            "import lib\n\n\ndef test_b():\n    assert lib.TABLE[0](3, k=1) == 5\n",
            "\n\n@add\ndef g(x, **more):\n    return f(x, **more)\n",
        ),
    ] {
        let test = format!("{PLAIN}\n\n{test}");
        assert_eq!(
            class_of(GUARD, &test, more)?,
            ExposureClass::Exposed,
            "{test}{more}"
        );
    }
    Ok(())
}

#[test]
fn kwargs_the_function_fills_or_a_value_it_may_change_keeps_the_credit() -> Result<(), String> {
    for body in [
        "kwargs['k'] = 1\n    if 'k' in kwargs:\n        x = x + 2\n    return x",
        "kwargs.setdefault('k', 1)\n    if 'k' in kwargs:\n        x = x + 2\n    return x",
        "kwargs.update(MORE)\n    if 'k' in kwargs:\n        x = x + 2\n    return x",
        "kwargs |= MORE\n    if 'k' in kwargs:\n        x = x + 2\n    return x",
        "fill(kwargs)\n    if 'k' in kwargs:\n        x = x + 2\n    return x",
        "more = kwargs\n    if 'k' in kwargs:\n        x = x + 2\n    return x",
        "kwargs = MORE\n    if 'k' in kwargs:\n        x = x + 2\n    return x",
        "if x > 2 or 'k' in kwargs:\n        x = x + 2\n    return x",
        "if kwargs.get('k') is None:\n        x = x + 2\n    return x",
        "if kwargs.get('k', True):\n        x = x + 2\n    return x",
        "k = kwargs.get('k', OTHER)\n    if k is not None:\n        x = x + 2\n    return x",
        "k = kwargs.get('k')\n    if x > 2:\n        k = 1\n    if k:\n        x = x + 2\n    return x",
        // The function passes it when it calls itself.
        "if x > 3:\n        return f(3, k=1)\n    if 'k' in kwargs:\n        x = x + 2\n    return x",
        "if x > 3:\n        return f(3, **MORE)\n    if 'k' in kwargs:\n        x = x + 2\n    return x",
        "k = kwargs.get('k')\n    for k in [1]:\n        pass\n    if k:\n        x = x + 2\n    return x",
    ] {
        assert_eq!(
            class_of(body, "def test_a():\n    assert f(3) == 5\n", "")?,
            ExposureClass::Exposed,
            "{body}"
        );
    }
    Ok(())
}
