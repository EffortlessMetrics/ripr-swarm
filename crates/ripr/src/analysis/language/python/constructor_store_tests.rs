//! Constructor stores read back through the built instance (#17857).
//!
//! A straight-line pytest test that compares `Cls(...).<attr>` with a literal
//! credits a changed `self.<attr> = ...` of `__init__`, or a changed default
//! of the parameter that store reads, when the stored value is computable on
//! both sides of the edit and the comparison holds for exactly one of them.
//! Every control below starts from a credited shape and changes one thing
//! that makes the test pass (or fail) on both sides at runtime.

use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

const OWNER_FILE: &str = "src/kwlib/core.py";
const CREDIT: &str = "strong_oracle_observes_constructor_store";
const IMPORT: &str = "from kwlib.core import Lock\n\n\n";

/// `class Lock` with `__init__(signature)` holding `body` lines, then `rest`.
fn class_source(signature: &str, body: &[&str], rest: &str) -> String {
    let mut source = format!("class Lock:\n    def __init__({signature}):\n");
    for line in body {
        source.push_str("        ");
        source.push_str(line);
        source.push('\n');
    }
    source.push_str(rest);
    source
}

/// A pytest module holding `test_lock` with `body` lines.
fn test_module(body: &[&str]) -> String {
    let mut module = format!("{IMPORT}def test_lock():\n");
    for line in body {
        module.push_str("    ");
        module.push_str(line);
        module.push('\n');
    }
    module
}

fn classify(
    source: &str,
    new_line: &str,
    old_line: &str,
    test_src: &str,
) -> Result<Finding, String> {
    let owners = extract_owners(Path::new(OWNER_FILE), source);
    let tests = extract_tests(Path::new("tests/test_lock.py"), test_src);
    if !tests.iter().any(|test| test.name == "test_lock") {
        return Err(format!("fixture must parse `test_lock`: {test_src}"));
    }
    let mut lines = source
        .lines()
        .enumerate()
        .filter(|(_, line)| *line == new_line);
    let (Some((index, _)), None) = (lines.next(), lines.next()) else {
        return Err(format!("the changed line must occur once in {source}"));
    };
    let line = index + 1;
    if !owners.iter().any(|owner| {
        owner.qualified_name == "Lock.__init__"
            && owner.start_line <= line
            && line <= owner.end_line
    }) {
        return Err(format!("the changed line must be in `__init__`: {source}"));
    }
    classify_change_with_source(
        Path::new(OWNER_FILE),
        line,
        new_line,
        Some(old_line),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "the change must yield a finding".to_string())
}

fn credited(finding: &Finding) -> bool {
    finding.class == ExposureClass::Exposed
        && finding.alignment_reason.as_deref() == Some(CREDIT)
        && finding.oracle_alignment.as_deref() == Some("direct")
}

fn expect_credit(case: &str, finding: &Finding) -> Result<(), String> {
    if credited(finding) {
        return Ok(());
    }
    Err(format!(
        "{case}: the flipped literal comparison must be exposed: {:?} {:?} {:?}",
        finding.class, finding.alignment_reason, finding.evidence
    ))
}

/// A literal store edit may already be credited by the bound-result field
/// reader (`strong_oracle_observes_owner_result_field`); either reader's
/// credit is the correct reading.
fn expect_exposed(case: &str, finding: &Finding) -> Result<(), String> {
    if finding.class == ExposureClass::Exposed
        && finding.oracle_alignment.as_deref() == Some("direct")
    {
        return Ok(());
    }
    Err(format!(
        "{case}: the flipped literal comparison must be exposed: {:?} {:?} {:?}",
        finding.class, finding.alignment_reason, finding.evidence
    ))
}

fn expect_kept(case: &str, finding: &Finding) -> Result<(), String> {
    if finding.class != ExposureClass::Exposed
        && finding.alignment_reason.as_deref() != Some(CREDIT)
    {
        return Ok(());
    }
    Err(format!(
        "{case}: the change must not be credited: {:?} {:?}",
        finding.class, finding.alignment_reason
    ))
}

const BOUND_YIELDS: [&str; 2] = ["lock = Lock()", "assert lock.yields is True"];
const BOUND_LIMIT: [&str; 2] = ["lock = Lock()", "assert lock.count == 7"];
const STORE_NEW: &str = "        self.count = 9";
const STORE_OLD: &str = "        self.count = 7";

/// The store edit `self.count = 7` -> `9` in a class with `rest` after
/// `__init__` and `more` statements after the store.
fn store_edit(more: &[&str], rest: &str, test_body: &[&str]) -> Result<Finding, String> {
    let mut body = vec!["self.count = 9"];
    body.extend_from_slice(more);
    classify(
        &class_source("self", &body, rest),
        STORE_NEW,
        STORE_OLD,
        &test_module(test_body),
    )
}

#[test]
fn a_changed_constructor_default_read_through_its_store_is_exposed() -> Result<(), String> {
    // #17857: the keyword-only default, the positional default, and the
    // default stored as written.
    for (case, new_header, old_header, store, test_body) in [
        (
            "keyword-only default through `not`",
            "    def __init__(self, *, fast: bool = True):",
            "    def __init__(self, *, fast: bool = False):",
            "self.yields = not fast",
            &BOUND_YIELDS[..],
        ),
        (
            "positional default through `not`",
            "    def __init__(self, fast=True):",
            "    def __init__(self, fast=False):",
            "self.yields = not fast",
            &BOUND_YIELDS[..],
        ),
        (
            "default stored as written",
            "    def __init__(self, fast=True):",
            "    def __init__(self, fast=False):",
            "self.fast = fast",
            &["lock = Lock()", "assert lock.fast is False"][..],
        ),
        (
            "inline construction",
            "    def __init__(self, fast=True):",
            "    def __init__(self, fast=False):",
            "self.fast = fast",
            &["assert Lock().fast is False"][..],
        ),
        (
            "string default",
            "    def __init__(self, mode='w'):",
            "    def __init__(self, mode='r'):",
            "self.mode = mode",
            &["lock = Lock()", "assert lock.mode == 'r'"][..],
        ),
        (
            "`True` -> `1` under identity",
            "    def __init__(self, fast=1):",
            "    def __init__(self, fast=True):",
            "self.fast = fast",
            &["lock = Lock()", "assert lock.fast is True"][..],
        ),
    ] {
        let source = format!("class Lock:\n{new_header}\n        {store}\n");
        let finding = classify(&source, new_header, old_header, &test_module(test_body))?;
        expect_credit(case, &finding)?;
    }
    Ok(())
}

#[test]
fn a_changed_constructor_store_read_through_the_instance_is_exposed() -> Result<(), String> {
    // The probe on #17857: the store itself, read on a bound local.
    let negated = classify(
        &class_source("self, fast=False", &["self.yields = fast"], ""),
        "        self.yields = fast",
        "        self.yields = not fast",
        &test_module(&BOUND_YIELDS),
    )?;
    expect_credit("`not fast` -> `fast` at the default", &negated)?;
    let passed = classify(
        &class_source("self, fast=False", &["self.yields = fast"], ""),
        "        self.yields = fast",
        "        self.yields = not fast",
        &test_module(&["lock = Lock(True)", "assert lock.yields is False"]),
    )?;
    expect_credit("`not fast` -> `fast` at a passed literal", &passed)?;
    let keyword = classify(
        &class_source("self, *, fast=False", &["self.yields = fast"], ""),
        "        self.yields = fast",
        "        self.yields = not fast",
        &test_module(&["lock = Lock(fast=True)", "assert lock.yields is False"]),
    )?;
    expect_credit("`not fast` -> `fast` at a keyword literal", &keyword)?;
    // Other methods may write the attribute, and the test may use the
    // instance freely once the assertion has read it.
    let methods = "\n    def reset(self):\n        self.count = 0\n";
    expect_exposed(
        "another method writes the attribute",
        &store_edit(&[], methods, &BOUND_LIMIT)?,
    )?;
    expect_exposed(
        "a method call after the assertion",
        &store_edit(
            &[],
            methods,
            &[
                "lock = Lock()",
                "assert lock.count == 7",
                "lock.reset()",
                "assert lock.count == 0",
            ],
        )?,
    )?;
    expect_exposed(
        "a function body that names the class",
        &store_edit(&[], "\n\ndef make():\n    return Lock()\n", &BOUND_LIMIT)?,
    )?;
    expect_exposed(
        "later statements that leave the attribute alone",
        &store_edit(&["self.items = []"], "", &BOUND_LIMIT)?,
    )?;
    let annotated = classify(
        &class_source("self", &["self.count: int = 9"], ""),
        "        self.count: int = 9",
        "        self.count: int = 7",
        &test_module(&BOUND_LIMIT),
    )?;
    expect_exposed("annotated store", &annotated)
}

#[test]
fn a_value_the_assertion_cannot_tell_apart_keeps_the_prior_reading() -> Result<(), String> {
    let default_edit = |new: &str, old: &str, store: &str, test_body: &[&str]| {
        let new_header = format!("    def __init__(self, {new}):");
        let old_header = format!("    def __init__(self, {old}):");
        let source = format!("class Lock:\n{new_header}\n        {store}\n");
        classify(&source, &new_header, &old_header, &test_module(test_body))
    };
    for (case, new, old, store, test_body) in [
        (
            "the call passes the parameter by keyword",
            "fast=True",
            "fast=False",
            "self.fast = fast",
            &["lock = Lock(fast=False)", "assert lock.fast is False"][..],
        ),
        (
            "the call passes the parameter by position",
            "fast=True",
            "fast=False",
            "self.fast = fast",
            &["lock = Lock(False)", "assert lock.fast is False"][..],
        ),
        (
            "a surplus positional argument raises on both sides",
            "fast=True",
            "fast=False",
            "self.fast = fast",
            &["lock = Lock(False, 5)", "assert lock.fast is False"][..],
        ),
        (
            "an unknown keyword raises on both sides",
            "fast=True",
            "fast=False",
            "self.fast = fast",
            &["lock = Lock(slow=1)", "assert lock.fast is False"][..],
        ),
        (
            "the call's arguments cannot be counted",
            "fast=True",
            "fast=False",
            "self.fast = fast",
            &[
                "args = {'fast': False}",
                "lock = Lock(**args)",
                "assert lock.fast is False",
            ][..],
        ),
        (
            "`1` -> `True` compares equal",
            "n=True",
            "n=1",
            "self.n = n",
            &["lock = Lock()", "assert lock.n == 1"][..],
        ),
        (
            "both values satisfy `!=`",
            "n=2",
            "n=1",
            "self.n = n",
            &["lock = Lock()", "assert lock.n != 5"][..],
        ),
        (
            "neither `0` nor `1` is `False`",
            "n=1",
            "n=0",
            "self.n = n",
            &["lock = Lock()", "assert lock.n is False"][..],
        ),
        (
            "identity against a number is not read",
            "n=2",
            "n=1",
            "self.n = n",
            &["lock = Lock()", "assert lock.n is 1"][..],
        ),
        (
            "another parameter's default",
            "a=1, b=3",
            "a=1, b=2",
            "self.a = a",
            &["lock = Lock()", "assert lock.a == 1"][..],
        ),
        (
            "a default that is not a literal",
            "fast=OTHER",
            "fast=FLAG",
            "self.fast = fast",
            &["lock = Lock()", "assert lock.fast is False"][..],
        ),
        (
            "a stored expression this pass does not compute",
            "fast=True",
            "fast=False",
            "self.kind = 'k' if fast is not None else 'n'",
            &["lock = Lock()", "assert lock.kind == 'k'"][..],
        ),
        (
            "an unrelated attribute",
            "fast=True",
            "fast=False",
            "self.fast = fast; self.name = 'x'",
            &["lock = Lock()", "assert lock.name == 'x'"][..],
        ),
    ] {
        expect_kept(case, &default_edit(new, old, store, test_body)?)?;
    }
    Ok(())
}

#[test]
fn a_store_that_may_not_reach_the_instance_keeps_the_prior_reading() -> Result<(), String> {
    let property = "\n    @property\n    def count(self):\n        return 7\n\n    @count.setter\n    def count(self, value):\n        self._count = value\n";
    let setattr =
        "\n    def __setattr__(self, name, value):\n        object.__setattr__(self, name, 7)\n";
    let reset = "\n    def _reset(self):\n        self.count = 7\n";
    let view = "\n    @property\n    def view(self):\n        self.count = 7\n        return 1\n";
    for (case, more, rest) in [
        ("a later store", &["self.count = 7"][..], ""),
        ("a later augmented store", &["self.count -= 2"][..], ""),
        ("a later delete", &["del self.count"][..], ""),
        (
            "a method call on the receiver",
            &["self._reset()"][..],
            reset,
        ),
        (
            "a property read on the receiver",
            &["self.seen = self.view"][..],
            view,
        ),
        (
            "the receiver handed to a call",
            &["configure(self)"][..],
            "",
        ),
        (
            "a nested writer",
            &["def later():", "    self.count = 7", "later()"][..],
            "",
        ),
        ("a property of the attribute's name", &[][..], property),
        ("an attribute hook", &[][..], setattr),
        (
            "a module-level write on the class",
            &[][..],
            "\n\nLock.count = property(lambda self: 7, lambda self, value: None)\n",
        ),
        (
            "a second class of the same name",
            &[][..],
            "\n\nclass Lock:\n    def __init__(self):\n        self.count = 7\n",
        ),
        (
            "a module-level alias of the class",
            &[][..],
            "\n\nAlias = Lock\n",
        ),
        (
            "a decorator that names the class",
            &[][..],
            "\n\n@patches(Lock)\ndef helper():\n    pass\n",
        ),
        (
            "the class handed to a call",
            &[][..],
            "\n\nregister(Lock)\n",
        ),
        (
            "a class-level name for the attribute",
            &[][..],
            "\n    count = 7\n",
        ),
    ] {
        expect_kept(case, &store_edit(more, rest, &BOUND_LIMIT)?)?;
    }
    // Shapes that change the class header or the statements above the store.
    let test = test_module(&BOUND_LIMIT);
    for (case, source) in [
        (
            "a class decorator",
            "@force\nclass Lock:\n    def __init__(self):\n        self.count = 9\n",
        ),
        (
            "a base class",
            "class Lock(Base):\n    def __init__(self):\n        self.count = 9\n",
        ),
        (
            "a metaclass",
            "class Lock(metaclass=Meta):\n    def __init__(self):\n        self.count = 9\n",
        ),
        (
            "a `return` above the store",
            "class Lock:\n    def __init__(self, on=False):\n        if not on:\n            return\n        self.count = 9\n",
        ),
        (
            "a guarded store",
            "class Lock:\n    def __init__(self, on=False):\n        if on:\n            pass\n        else:\n            self.other = 1\n        if on:\n            self.count = 9\n",
        ),
        (
            "a decorated `__init__`",
            "class Lock:\n    @traced\n    def __init__(self):\n        self.count = 9\n",
        ),
    ] {
        let line = source
            .lines()
            .find(|line| line.trim() == "self.count = 9")
            .ok_or("the store line must exist")?;
        let old = line.replace('9', "7");
        expect_kept(case, &classify(source, line, &old, &test)?)?;
    }
    // A parameter rebound before the store no longer holds its default.
    for (case, rebinding) in [
        ("assignment", "fast = False"),
        ("walrus", "self.other = (fast := False)"),
        ("loop target", "for fast in (False,): pass"),
    ] {
        let new_header = "    def __init__(self, fast=True):";
        let source =
            format!("class Lock:\n{new_header}\n        {rebinding}\n        self.fast = fast\n");
        let finding = classify(
            &source,
            new_header,
            "    def __init__(self, fast=False):",
            &test_module(&["lock = Lock()", "assert lock.fast is False"]),
        )?;
        expect_kept(case, &finding)?;
    }
    Ok(())
}

#[test]
fn a_test_that_may_change_the_instance_first_keeps_the_prior_reading() -> Result<(), String> {
    let reset = "\n    def reset(self):\n        self.count = 7\n";
    for (case, rest, test_body) in [
        (
            "a write before the assertion",
            "",
            &["lock = Lock()", "lock.count = 7", "assert lock.count == 7"][..],
        ),
        (
            "a method call before the assertion",
            reset,
            &["lock = Lock()", "lock.reset()", "assert lock.count == 7"][..],
        ),
        (
            "an alias",
            reset,
            &[
                "lock = Lock()",
                "alias = lock",
                "alias.reset()",
                "assert lock.count == 7",
            ][..],
        ),
        (
            "the instance handed to a call",
            "",
            &["lock = Lock()", "force(lock)", "assert lock.count == 7"][..],
        ),
        (
            "a property read before the assertion",
            "\n    @property\n    def view(self):\n        self.count = 7\n        return 1\n",
            &[
                "lock = Lock()",
                "seen = lock.view",
                "assert lock.count == 7",
            ][..],
        ),
        (
            "a local bound twice",
            "",
            &["lock = Lock()", "lock = make()", "assert lock.count == 7"][..],
        ),
        (
            "an assertion under a branch",
            "",
            &[
                "lock = Lock()",
                "if lock is None:",
                "    assert lock.count == 7",
            ][..],
        ),
        (
            "an assertion a handler swallows",
            "",
            &[
                "lock = Lock()",
                "try:",
                "    assert lock.count == 7",
                "except AssertionError:",
                "    pass",
            ][..],
        ),
        (
            "a call before the assertion",
            "",
            &["lock = Lock()", "install()", "assert lock.count == 7"][..],
        ),
        (
            "a call in the constructor's arguments",
            "",
            &["lock = Lock(make())", "assert lock.count == 7"][..],
        ),
        (
            "an attribute of another object",
            "",
            &["lock = Lock()", "other = make()", "assert other.count == 7"][..],
        ),
        (
            "two instances compared",
            "",
            &[
                "lock = Lock()",
                "other = Lock()",
                "assert lock.count == other.count",
            ][..],
        ),
    ] {
        expect_kept(case, &store_edit(&[], rest, test_body)?)?;
    }
    // Test modules whose shape this pass does not read.
    for (case, module) in [
        (
            "a fixture parameter",
            format!("{IMPORT}def test_lock(tmp_path):\n    lock = Lock()\n    assert lock.count == 7\n"),
        ),
        (
            "the class from another module",
            "from other.core import Lock\n\n\ndef test_lock():\n    lock = Lock()\n    assert lock.count == 7\n".to_string(),
        ),
        (
            "a module-level write on the class",
            format!("{IMPORT}Lock.count = 7\n\n\ndef test_lock():\n    lock = Lock()\n    assert lock.count == 7\n"),
        ),
        (
            "a subclass built in the test module",
            format!("{IMPORT}class Sub(Lock):\n    def __init__(self):\n        self.count = 7\n\n\ndef test_lock():\n    lock = Sub()\n    assert lock.count == 7\n"),
        ),
    ] {
        let finding = classify(
            &class_source("self", &["self.count = 9"], ""),
            STORE_NEW,
            STORE_OLD,
            &module,
        )?;
        expect_kept(case, &finding)?;
    }
    Ok(())
}

const HEADER_NEW: &str = "    def __init__(self, fast=True):";
const HEADER_OLD: &str = "    def __init__(self, fast=False):";

/// The default edit `fast=False` -> `True` read through `self.yields = not
/// fast`, in an owner module with `rest` after the class.
fn default_flip(rest: &str, test_src: &str) -> Result<Finding, String> {
    classify(
        &class_source("self, fast=True", &["self.yields = not fast"], rest),
        HEADER_NEW,
        HEADER_OLD,
        test_src,
    )
}

/// Rows from the review of #19482: each passes (or fails) on both sides
/// under pytest and was credited before its guard existed.
#[test]
fn a_shape_pytest_reads_alike_on_both_sides_keeps_the_prior_reading() -> Result<(), String> {
    let bound = test_module(&BOUND_YIELDS);
    expect_credit("the base default flip", &default_flip("", &bound)?)?;
    // `__init__` rebinds the parameter the old store read, so the old value
    // is the rebound `2`, not the default `1`.
    let rebound = classify(
        "class Lock:\n    def __init__(self, n=1, m=2):\n        n = 2\n        self.yields = m\n",
        "        self.yields = m",
        "        self.yields = n",
        &test_module(&["lock = Lock()", "assert lock.yields == 2"]),
    )?;
    expect_kept("the old store's parameter is rebound", &rebound)?;
    // Without the rebinding the same edit flips `== 2`.
    let unbound = classify(
        "class Lock:\n    def __init__(self, n=1, m=2):\n        self.yields = m\n",
        "        self.yields = m",
        "        self.yields = n",
        &test_module(&["lock = Lock()", "assert lock.yields == 2"]),
    )?;
    expect_credit("the old store's parameter keeps its default", &unbound)?;
    for (case, rest) in [
        (
            "a function aliases the class and replaces `__init__` at import",
            "\n\ndef _alt(self, fast=False):\n    self.yields = True\n\n\ndef _install():\n    k = Lock\n    k.__init__ = _alt\n\n\n_install()\n",
        ),
        (
            "a function body loads the class into a list",
            "\n\ndef kinds():\n    return [Lock]\n",
        ),
        (
            "an annotation loads the class",
            "\n\ndef make() -> Lock:\n    return Lock()\n",
        ),
    ] {
        expect_kept(case, &default_flip(rest, &bound)?)?;
    }
    expect_credit(
        "a function body that only constructs the class",
        &default_flip("\n\ndef make():\n    return Lock()\n", &bound)?,
    )?;
    // A second import of the test file can patch the class when it loads.
    let body = "def test_lock():\n    lock = Lock()\n    assert lock.yields is True\n";
    expect_kept(
        "the test file imports a sibling module",
        &default_flip(
            "",
            &format!("from kwlib.core import Lock\nimport patches\n\n\n{body}"),
        )?,
    )?;
    expect_kept(
        "the test file imports a name from a sibling module",
        &default_flip(
            "",
            &format!("from kwlib.core import Lock\nfrom patches import install\n\n\n{body}"),
        )?,
    )?;
    expect_credit(
        "the test file imports pytest",
        &default_flip(
            "",
            &format!("import pytest\nfrom kwlib.core import Lock\n\n\n{body}"),
        )?,
    )?;
    // An earlier assertion that fails before the edit ends the test first.
    expect_kept(
        "an earlier assertion of the same attribute is red on both sides",
        &default_flip(
            "",
            &test_module(&[
                "lock = Lock()",
                "assert lock.yields == 7",
                "assert lock.yields is True",
            ]),
        )?,
    )?;
    let two_stores = "class Lock:\n    def __init__(self, fast=False):\n        self.name = 'x'\n        self.yields = fast\n";
    let store_flip = |earlier: &str| {
        classify(
            two_stores,
            "        self.yields = fast",
            "        self.yields = not fast",
            &test_module(&["lock = Lock()", earlier, "assert lock.yields is True"]),
        )
    };
    expect_kept(
        "an earlier assertion of another attribute is red on both sides",
        &store_flip("assert lock.name == 'y'")?,
    )?;
    expect_kept(
        "an earlier assertion this pass cannot evaluate",
        &store_flip("assert lock.name")?,
    )?;
    expect_credit(
        "an earlier assertion of another attribute that holds",
        &store_flip("assert lock.name == 'x'")?,
    )
}
