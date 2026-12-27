//! Public-API cases for a test module that binds the imported owner's name
//! again at module level (#21626).
//!
//! Every call of that name runs the substitute, also one the assertion reads
//! through a local, a `pytest.raises` block or captured output. Each refusal
//! has a control that reaches the imported owner and keeps its class.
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
            "ripr-python-module-stand-in-{}-{}",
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

/// The findings for the edit `old` -> `new` of `size.py` under one test body,
/// with a `conftest.py` beside it unless that is empty.
fn findings(old: &str, new: &str, test: &str, conftest: &str) -> Result<Vec<Value>, String> {
    let scratch = Scratch::create()?;
    if !conftest.is_empty() {
        scratch.write("tests/conftest.py", conftest)?;
    }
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
fn finding(old: &str, new: &str, text: &str, test: &str, conftest: &str) -> Result<Value, String> {
    let line = new
        .lines()
        .position(|line| line.contains(text))
        .map(|at| at + 1)
        .ok_or("the new source must hold the changed line")?;
    findings(old, new, test, conftest)?
        .into_iter()
        .find(|finding| finding["probe"]["line"].as_u64() == Some(line as u64))
        .ok_or_else(|| format!("no finding on line {line}"))
}

const FEE: (&str, &str) = (
    "def f(amount):\n    return amount * 2\n",
    "def f(amount):\n    return amount * 3\n",
);
const CHECK: (&str, &str) = (
    "def f(name):\n    if not name:\n        raise KeyError('empty')\n    return name\n",
    "def f(name):\n    if not name:\n        raise KeyError('blank')\n    return name\n",
);
const SAY: (&str, &str) = (
    "def f(name):\n    print('hi ' + name)\n",
    "def f(name):\n    print('hey ' + name)\n",
);
const BOUND: &str = "def test_f():\n    result = f(10)\n    assert result == 30\n";
const RAISED: &str =
    "def test_f():\n    with pytest.raises(KeyError, match='blank'):\n        f('')\n";
const CAPTURED: &str =
    "def test_f(capsys):\n    f('x')\n    assert capsys.readouterr().out == 'hey x\\n'\n";

fn class_of(sources: (&str, &str), text: &str, test: &str) -> Result<String, String> {
    class_beside(sources, text, test, "")
}

fn class_beside(
    sources: (&str, &str),
    text: &str,
    test: &str,
    conftest: &str,
) -> Result<String, String> {
    let finding = finding(sources.0, sources.1, text, test, conftest)?;
    Ok(finding["classification"].as_str().unwrap_or("").to_string())
}

fn cases() -> [(
    (&'static str, &'static str),
    &'static str,
    &'static str,
    &'static str,
); 3] {
    [
        (FEE, "amount * 3", "    return 30\n", BOUND),
        (CHECK, "'blank'", "    raise KeyError('blank')\n", RAISED),
        (SAY, "'hey '", "    print('hey x')\n", CAPTURED),
    ]
}

/// The test module binds the imported name again, so its tests call the
/// substitute and pass on either version (#21626).
#[test]
fn a_module_level_stand_in_takes_calls_the_assertion_reads_indirectly() -> Result<(), String> {
    for (sources, text, stand_in, test) in cases() {
        let module =
            format!("from size import f\n\n\ndef f(*args, **kwargs):\n{stand_in}\n\n{test}");
        let class = class_of(sources, text, &module)?;
        if class != "weakly_exposed" {
            return Err(format!("the test calls a stand-in: {class} for {test:?}"));
        }
    }
    // A module-level assignment replaces the import the same way.
    let module = format!("from size import f\n\nf = lambda amount: 30\n\n\n{BOUND}");
    let class = class_of(FEE, "amount * 3", &module)?;
    if class != "weakly_exposed" {
        return Err(format!("a module-level lambda is a stand-in: {class}"));
    }
    Ok(())
}

#[test]
fn tests_that_reach_the_imported_owner_keep_credit() -> Result<(), String> {
    // No redefinition.
    for (sources, text, _, test) in cases() {
        let class = class_of(sources, text, &format!("from size import f\n\n\n{test}"))?;
        if class != "exposed" {
            return Err(format!("the test calls the owner: {class} for {test:?}"));
        }
    }
    // The owner is imported under another name; the module's own `f` is a
    // different function, defined twice.
    let module = "from size import f as real\n\n\ndef f(*args):\n    return 30\n\n\ndef f(*args):\n    return 30\n\n\ndef test_f():\n    result = real(10)\n    assert result == 30\n";
    let class = class_of(FEE, "amount * 3", module)?;
    if class != "exposed" {
        return Err(format!("`real` is the imported owner: {class}"));
    }
    // Each of these binds the name twice without handing the calls to a
    // substitute: the import comes last, the import is repeated, the second
    // binding uses the import, may not run, or is only declared, the test
    // imports the owner again, or a comment spells the call.
    let two = "\n\n\n";
    let bound_real = "def test_f():\n    result = real(10)\n    assert result == 30\n";
    for module in [
        format!("def f(*args):\n    return 30{two}from size import f{two}{BOUND}"),
        format!("from size import f\nfrom size import f{two}{BOUND}"),
        format!(
            "from size import f\n\n_f = f{two}def f(amount):\n    return _f(amount){two}{BOUND}"
        ),
        format!("from size import f\n\nf = staticmethod(f){two}{BOUND}"),
        format!("from size import f\n\nf = f{two}{BOUND}"),
        format!(
            "import os\nfrom size import f\n\nif os.environ.get('FAKE'):\n    f = lambda amount: 30{two}{BOUND}"
        ),
        format!("from size import f{two}def unused():\n    global f{two}{BOUND}"),
        format!(
            "from size import f{two}def f(*args):\n    return 30{two}def test_f():\n    from size import f\n    result = f(10)\n    assert result == 30\n"
        ),
        format!(
            "from size import f\nfrom size import f as real{two}def f(*args):\n    return 30{two}def test_f():\n    f(1)\n    result = real(10)\n    assert result == 30\n"
        ),
        format!(
            "from size import f\nfrom size import f as real{two}def f(*args):\n    return 30{two}def test_f():\n    # f(10) is replaced\n    result = real(10)\n    assert result == 30\n"
        ),
        format!("from size import f as real{two}{bound_real}"),
        // The replacement runs the owner: through a second import name, a
        // helper, a default captured by another function, or a decorator.
        format!(
            "from size import f as _real\nfrom size import f{two}def f(amount):\n    return _real(amount){two}{BOUND}"
        ),
        format!("from size import f\nfrom size import f as real\n\nf = real{two}{BOUND}"),
        format!(
            "from size import f\nfrom size import f as real{two}def helper(amount):\n    return real(amount){two}def f(amount):\n    return helper(amount){two}{BOUND}"
        ),
        format!(
            "from size import f{two}def helper(amount, g=f):\n    return g(amount){two}def f(amount):\n    return helper(amount){two}{BOUND}"
        ),
        format!(
            "import size\nfrom size import f{two}def use_real(g):\n    return size.f{two}@use_real\ndef f(*args):\n    return 0{two}{BOUND}"
        ),
        // The test binds the name to the owner again, or a setup hook does.
        format!(
            "import size\nfrom size import f{two}def f(*args):\n    return 0{two}def test_f():\n    f, n = size.f, 10\n    result = f(n)\n    assert result == 30\n"
        ),
        format!(
            "import size\nfrom size import f{two}def f(*args):\n    return 0{two}def setup_module(m):\n    m.f = size.f{two}{BOUND}"
        ),
    ] {
        let class = class_of(FEE, "amount * 3", &module)?;
        if class != "exposed" {
            return Err(format!(
                "the test reaches the owner: {class} for {module:?}"
            ));
        }
    }
    // A `#` inside a string hides the call of the name that is not replaced.
    let module = "from size import f\nfrom size import f as real\n\n\ndef f(name):\n    return name\n\n\ndef test_f():\n    f(1)\n    with pytest.raises(KeyError, match='blank'):\n        print(\"#\", real(''))\n";
    let class = class_of(CHECK, "'blank'", module)?;
    if class != "exposed" {
        return Err(format!(
            "`real` behind a `#` in a string is the owner: {class}"
        ));
    }
    // The replacement imports its own way to the owner, or a setup hook
    // binds one through `global`.
    for module in [
        format!(
            "from size import f{two}def f(amount):\n    from size import f as real\n    return real(amount){two}{BOUND}"
        ),
        format!(
            "from size import f{two}def setup_module():\n    global _impl\n    from size import f as _impl{two}def f(amount):\n    return _impl(amount){two}{BOUND}"
        ),
    ] {
        let class = class_of(FEE, "amount * 3", &module)?;
        if class != "exposed" {
            return Err(format!(
                "the replacement runs the owner: {class} for {module:?}"
            ));
        }
    }
    // Another call of the test reaches the owner, and the captured output
    // observes it.
    let greet = "\n\ndef greet(name):\n    f(name)\n";
    let module = "from size import f, greet\n\n\ndef f(name):\n    return name\n\n\ndef test_f(capsys):\n    f('x')\n    greet('x')\n    assert capsys.readouterr().out == 'hey x\\n'\n";
    let sources = (format!("{}{greet}", SAY.0), format!("{}{greet}", SAY.1));
    let class = class_of((&sources.0, &sources.1), "'hey '", module)?;
    if class != "exposed" {
        return Err(format!("`greet` prints through the owner: {class}"));
    }
    // A production object the test reads next to the stand-in call observes
    // the owner with no call spelled; a fixture parameter may too.
    let total = "\n\ndef total(amount):\n    return f(amount)\n\n\nclass Bill:\n    def __init__(self, amount):\n        self.raw = amount\n\n    @property\n    def amount(self):\n        return f(self.raw)\n";
    let sources = (format!("{}{total}", FEE.0), format!("{}{total}", FEE.1));
    for module in [
        "from size import f, total, Bill\n\n\ndef f(*args):\n    return 0\n\n\nBILL = Bill(10)\n\n\ndef test_f():\n    result = f(10)\n    assert result == 0\n    assert BILL.amount == 30\n",
        "from size import f, total, Bill\n\n\ndef f(*args):\n    return 0\n\n\nTABLE = {\"k\": total}\n\n\ndef test_f():\n    result = f(10)\n    assert result == 0\n    assert TABLE[\"k\"](10) == 30\n",
        "from size import f, total, Bill\n\n\ndef f(*args):\n    return 0\n\n\n@pytest.fixture\ndef amount():\n    return total(10)\n\n\ndef test_f(amount):\n    result = f(10)\n    assert result == 0\n    assert amount == 30\n",
    ] {
        let class = class_of((&sources.0, &sources.1), "amount * 3", module)?;
        // A fixture parameter may also read `static_unknown`.
        if class == "weakly_exposed" {
            return Err(format!(
                "the test reads the owner by another route: {class} for {module:?}"
            ));
        }
    }
    // A mock from `unittest.mock` that wraps nothing is a stand-in.
    let module = format!(
        "from unittest.mock import Mock\nfrom size import f\n\nf = Mock(return_value=30){two}{BOUND}"
    );
    let class = class_of(FEE, "amount * 3", &module)?;
    if class != "weakly_exposed" {
        return Err(format!("a plain mock takes the calls: {class}"));
    }
    // A call through the module still reaches the owner.
    let module = "import size\nfrom size import f\n\n\ndef f(*args):\n    return 30\n\n\ndef test_f():\n    result = size.f(10)\n    assert result == 30\n";
    let class = class_of(FEE, "amount * 3", module)?;
    if class != "exposed" {
        return Err(format!("`size.f` is the owner: {class}"));
    }
    Ok(())
}

/// The assertion compares the stand-in with a value the owner gave, or code
/// around the test hands the calls back to the owner. Real pytest fails each
/// of these on the old source.
#[test]
fn tests_that_read_the_owner_beside_the_stand_in_keep_credit() -> Result<(), String> {
    let head = "import size\nfrom size import f\n\n\ndef f(*args):\n    return 30\n\n\n";
    let mocked =
        "from unittest.mock import Mock\nimport size\nfrom size import f\n\nf = Mock()\n\n\n";
    for module in [
        format!(
            "{head}@pytest.mark.parametrize('args, value', [(10, size.f(10))])\ndef test_f(args, value):\n    got = f(args)\n    assert got == value\n"
        ),
        format!(
            "{head}class TestF:\n    result = size.f(10)\n\n    def test_f(self):\n        result = f(10)\n        assert result == 30\n        assert self.result == 30\n"
        ),
        format!(
            "{mocked}@pytest.fixture(autouse=True)\ndef spy():\n    f.configure_mock(side_effect=size.f)\n\n\n{BOUND}"
        ),
    ] {
        let class = class_of(FEE, "amount * 3", &module)?;
        if class != "exposed" {
            return Err(format!(
                "the test notices the change: {class} for {module:?}"
            ));
        }
    }
    // A `conftest.py` that runs around every test may put the owner back; one
    // that only offers a fixture does not.
    let module = format!("{head}{BOUND}");
    for (conftest, expected) in [
        (
            "import pytest\nimport size\n\n\n@pytest.fixture(autouse=True)\ndef put(request):\n    request.module.f = size.f\n",
            "exposed",
        ),
        (
            "import pytest\n\n\n@pytest.fixture\ndef amount():\n    return 10\n",
            "weakly_exposed",
        ),
    ] {
        let class = class_beside(FEE, "amount * 3", &module, conftest)?;
        if class != expected {
            return Err(format!("expected {expected}, got {class} for {conftest:?}"));
        }
    }
    Ok(())
}
