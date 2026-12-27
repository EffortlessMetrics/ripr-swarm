#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Which everyday helper shapes a test is read through (#21506). Each row
//! gives the statement the test then holds; a row that must stay as written
//! gives none.

use super::helper_inline::inline_test_helpers;
use super::owners_tests::extract_tests;
use super::source_facts::parse_module_result;
use rustpython_parser::ast::Mod;
use std::path::Path;

/// The body of `test_total` after the helper pass, without its `def` line.
fn body_after(source: &str) -> Result<String, String> {
    let tests = extract_tests(Path::new("tests/test_core.py"), source);
    let test = tests
        .iter()
        .find(|test| test.name == "test_total")
        .ok_or_else(|| format!("test_total is extracted: {source}"))?;
    let lines: Vec<&str> = test
        .body_text
        .lines()
        .skip_while(|line| !line.trim_start().starts_with("def "))
        .skip(1)
        .map(str::trim)
        .collect();
    Ok(lines.join("|"))
}

fn module(helper: &str, test: &str) -> String {
    format!("import enum\nfrom core import total, Item\n\n\n{helper}\n\n{test}")
}

const PLAIN: &str = "def verify(size, want):\n    assert total(size) == want\n";
const LOCAL: &str = "def verify(size, want):\n    out = total(size)\n    assert out == want\n";
const TWICE: &str =
    "def verify(size):\n    out = total(size)\n    assert out\n    assert out == 1\n";

fn check(rows: &[(&str, &str, &str)]) -> Result<(), String> {
    for (helper, test, want) in rows {
        let source = module(helper, test);
        let body = body_after(&source)?;
        assert_eq!(body, *want, "{source}");
    }
    Ok(())
}

#[test]
fn an_argument_is_placed_as_the_call_gives_it() -> Result<(), String> {
    check(&[
        (
            PLAIN,
            "def test_total():\n    verify(size=0, want=False)\n",
            "assert total(0) == False",
        ),
        (
            PLAIN,
            "def test_total():\n    verify([1, 2], {'a': 1})\n",
            "assert total([1, 2]) == {'a': 1}",
        ),
        (
            PLAIN,
            "def test_total():\n    size = 0\n    verify(size, False)\n",
            "size = 0|assert total(size) == False",
        ),
        (
            PLAIN,
            "def test_total():\n    verify(Item(3), enum.Enum)\n",
            "assert total(Item(3)) == enum.Enum",
        ),
        (
            LOCAL,
            "def test_total():\n    verify(\n        'a',\n        [Item('a', 1), Item('b', 2)],\n    )\n",
            "assert total('a') == [Item('a', 1), Item('b', 2)]",
        ),
        (
            "def verify(size, *, want=False):\n    assert total(size) == want\n",
            "def test_total():\n    verify(0)\n",
            "assert total(0) == False",
        ),
        (
            PLAIN,
            "def test_total():\n    verify(\n        0,\n        (1, 2),\n    )  # edge\n    assert True\n",
            "assert total(0) == (1, 2)|||# edge|assert True",
        ),
    ])
}

#[test]
fn a_name_bound_for_the_next_statement_is_folded_into_it() -> Result<(), String> {
    check(&[
        (
            LOCAL,
            "def test_total():\n    verify(0, False)\n    verify(1, True)\n",
            "assert total(0) == False|assert total(1) == True",
        ),
        (
            "def verify(size, want):\n    out = total(size) + 1\n    assert out * 2 == want\n",
            "def test_total():\n    verify(0, 4)\n",
            "out = total(0) + 1; assert out * 2 == 4",
        ),
        // Read twice: kept, once for the test.
        (
            TWICE,
            "def test_total():\n    verify(0)\n",
            "out = total(0); assert out; assert out == 1",
        ),
        (
            TWICE,
            "def test_total():\n    verify(0)\n    verify(1)\n",
            "out = total(0); assert out; assert out == 1|verify(1)",
        ),
        // The test has its own `out`.
        (
            TWICE,
            "def test_total():\n    out = 1\n    verify(0)\n    assert out\n",
            "out = 1|verify(0)|assert out",
        ),
        // Something runs between the binding and its read.
        (
            "def verify(box, want):\n    count = len(box)\n    total(box)\n    assert count == want\n",
            "def test_total():\n    verify([], 0)\n",
            "verify([], 0)",
        ),
        (
            "def verify(box, want):\n    count = len(box)\n    total(box)\n    assert count == want\n",
            "def test_total():\n    box = []\n    verify(box, 0)\n",
            "box = []|count = len(box); total(box); assert count == 0",
        ),
    ])
}

#[test]
fn a_helper_is_read_through_another_helper_and_a_class() -> Result<(), String> {
    check(&[
        (
            &format!("{PLAIN}\n\ndef outer(size, want):\n    verify(size, want)\n"),
            "def test_total():\n    outer(0, False)\n",
            "assert total(0) == False",
        ),
        (
            "",
            "class TestTotal:\n    def verify(self, size, want):\n        out = total(size)\n        self.assertEqual(out, want)\n\n    def test_total(self):\n        self.verify(0, False)\n",
            "self.assertEqual(total(0), False)",
        ),
        (
            PLAIN,
            "class TestTotal:\n    def test_total(self):\n        with self.subTest():\n            verify(0, False)\n",
            "with self.subTest():|assert total(0) == False",
        ),
        // A name in prose does not rebind it.
        (
            &format!("# verify the total\n{PLAIN}"),
            "def test_total():\n    \"\"\"verify it\"\"\"\n    verify(0, False)\n",
            "\"\"\"verify it\"\"\"|assert total(0) == False",
        ),
    ])
}

/// Both spellings must run the same code, so each of these stays as written.
#[test]
fn a_call_whose_meaning_would_change_stays_as_written() -> Result<(), String> {
    let call = "def test_total():\n    verify(0, False)\n";
    let kept = "verify(0, False)";
    check(&[
        // The helper may be another function by then.
        (&format!("{PLAIN}\n\nverify = print\n"), call, kept),
        (&format!("@wrap\n{PLAIN}"), call, kept),
        (
            &format!("{PLAIN}\n\npatch('test_core.verify')\n"),
            call,
            kept,
        ),
        (
            PLAIN,
            "def test_total():\n    verify = print\n    verify(0, False)\n",
            "verify = print|verify(0, False)",
        ),
        // The test binds a name that the helper reads from the module.
        (
            PLAIN,
            "def test_total():\n    total = abs\n    verify(0, False)\n",
            "total = abs|verify(0, False)",
        ),
        (
            PLAIN,
            "def test_total():\n    for total in [abs]:\n        verify(0, False)\n",
            "for total in [abs]:|verify(0, False)",
        ),
        // The helper binds its own parameter, or a name twice.
        (
            "def verify(size, want):\n    size = 1\n    assert total(size) == want\n",
            call,
            kept,
        ),
        // The helper does not always reach its assert.
        (
            "def verify(size, want):\n    return\n    assert total(size) == want\n",
            call,
            kept,
        ),
        (
            "def verify(size, want):\n    assert total(size) == want\n    yield\n",
            call,
            kept,
        ),
        // A list written twice is two lists, and a call written twice runs
        // twice.
        (
            "def verify(size):\n    assert total(size) == size\n",
            "def test_total():\n    verify([1])\n",
            "verify([1])",
        ),
        (
            "def verify(size):\n    assert total(size) == size\n",
            "def test_total():\n    verify(Item(1))\n",
            "verify(Item(1))",
        ),
        // An attribute is read before the helper runs, not after.
        (
            PLAIN,
            "def test_total():\n    item = Item()\n    verify(item, item.size)\n",
            "item = Item()|verify(item, item.size)",
        ),
        // `made(1)` may see what the helper ran.
        (
            &format!("def made(size):\n    return size\n\n\n{PLAIN}"),
            "def test_total():\n    verify(0, made(1))\n",
            "verify(0, made(1))",
        ),
        // A helper that only looks at the test's object has its own reader.
        (
            "def verify(item, want):\n    assert item.size == want\n",
            "def test_total():\n    item = Item()\n    verify(item, 1)\n",
            "item = Item()|verify(item, 1)",
        ),
        // Another method of the same name.
        (
            "class Other:\n    def verify(self, size, want):\n        pass\n",
            "class TestTotal:\n    def verify(self, size, want):\n        assert total(size) == want\n\n    def test_total(self):\n        self.verify(0, False)\n",
            "self.verify(0, False)",
        ),
        (
            PLAIN,
            "class TestTotal:\n    def test_total(self):\n        self.verify(0, False)\n",
            "self.verify(0, False)",
        ),
    ])
}

/// A binding that one helper leaves in the test must not reach the code of
/// another: the module's `size` is 5 here, and `total(5)` is what runs.
#[test]
fn a_kept_binding_does_not_capture_a_name_of_another_helper() -> Result<(), String> {
    let first = "def first():\n    size = 0\n    assert size == 0\n    assert size < 1\n";
    let second = "def second(want):\n    assert total(size) == want\n";
    let helpers = format!("size = 5\n\n\n{first}\n\n{second}");
    check(&[
        (
            &helpers,
            "def test_total():\n    first()\n    second(False)\n",
            "first()|assert total(size) == False",
        ),
        (
            &helpers,
            "def test_total():\n    second(False)\n    first()\n",
            "assert total(size) == False|first()",
        ),
    ])
}

/// An argument is evaluated before the helper runs, so one that may raise is
/// neither moved behind an assert nor dropped where the test expects it to.
#[test]
fn an_argument_that_may_raise_keeps_its_place() -> Result<(), String> {
    let late = "def verify(size, item):\n    assert total(size) == False\n    assert item.n == 1\n";
    let unread = "def verify(size, item):\n    assert total(size) == False\n";
    let raises = "def test_total():\n    with raises(ValueError):\n        verify(0, Item(-1))\n";
    check(&[
        (late, raises, "with raises(ValueError):|verify(0, Item(-1))"),
        (
            late,
            "def test_total():\n    with raises(ValueError):\n        verify(0, [Item(-1)])\n",
            "with raises(ValueError):|verify(0, [Item(-1)])",
        ),
        (
            late,
            "def test_total():\n    verify(0, Item(1))\n",
            "assert total(0) == False; assert Item(1).n == 1",
        ),
        (
            unread,
            "def test_total():\n    verify(0, Item(1))\n",
            "verify(0, Item(1))",
        ),
        (
            unread,
            "def test_total():\n    verify(0, missing)\n",
            "verify(0, missing)",
        ),
        // `reset()` binds the module's `state` again.
        (
            "state = 0\n\n\ndef reset():\n    global state\n    state = 1\n\n\ndef verify(size):\n    reset()\n    assert total(size)\n",
            "def test_total():\n    verify(state)\n",
            "verify(state)",
        ),
    ])
}

/// `self.verify` is the class's own method only while `self` is its object.
#[test]
fn a_method_helper_needs_its_own_object() -> Result<(), String> {
    let class = "class TestTotal:\n    def verify(self, size, want):\n        assert total(size) == want\n\n";
    let test = |lines: &str| format!("{class}{lines}");
    let kept = "self.verify(0, False)";
    check(&[
        (
            "",
            &test(
                "    def test_total(self):\n        self = Mock()\n        self.verify(0, False)\n",
            ),
            "self = Mock()|self.verify(0, False)",
        ),
        (
            "",
            &test("    @staticmethod\n    def test_total(self):\n        self.verify(0, False)\n"),
            kept,
        ),
        (
            &format!("{class}\n"),
            "class TestTotal(Quiet):\n    def test_total(self):\n        self.verify(0, False)\n",
            kept,
        ),
        (
            "",
            &test(
                "    def setup_method(self):\n        object.__setattr__(self, NAME, print)\n\n    def test_total(self):\n        self.verify(0, False)\n",
            ),
            kept,
        ),
    ])
}

#[test]
fn a_helper_of_several_calls_or_bindings_is_written_whole() -> Result<(), String> {
    check(&[
        (
            &format!("{PLAIN}\n\ndef outer():\n    verify(5, False)\n    verify(0, False)\n"),
            "def test_total():\n    outer()\n",
            "assert total(5) == False; assert total(0) == False",
        ),
        (
            "def verify(size, want):\n    out = size\n    assert out.bit_length() == want\n    assert total(size)\n",
            "def test_total():\n    verify(5, 3)\n",
            "out = 5; assert out.bit_length() == 3; assert total(5)",
        ),
        (
            "def verify(run, size, want):\n    assert run(size) == want\n",
            "def test_total():\n    verify(total, 0, False)\n",
            "assert total(0) == False",
        ),
        // A chain of bindings stays as it is.
        (
            "def verify(size, want):\n    out = total(size)\n    text = out[0]\n    assert text == want\n",
            "def test_total():\n    verify(0, 'a')\n",
            "out = total(0); text = out[0]; assert text == 'a'",
        ),
        // The next line's parenthesis is not this name's call.
        (
            &format!("{PLAIN}\n\nfrom other import verify\n(1)\n"),
            "def test_total():\n    verify(0, False)\n",
            "verify(0, False)",
        ),
    ])
}

/// `total(size) // 10` can hide a change of `total(size)`: the test reads as
/// its own two statements do, with the binding kept.
#[test]
fn a_value_computed_from_a_result_keeps_its_binding() -> Result<(), String> {
    let test = "def test_total():\n    verify(0, 1)\n";
    for value in [
        "total(size) // 10",
        "round(total(size), -1)",
        "str(total(size))[0]",
        "total(size) and 'yes'",
        "total(size) if want else want",
        "[total(size), 3][1]",
    ] {
        let source = module(
            &format!("def verify(size, want):\n    out = {value}\n    assert out == want\n"),
            test,
        );
        let kept = value.replace("size", "0").replace("want", "1");
        assert_eq!(
            body_after(&source)?,
            format!("out = {kept}; assert out == 1"),
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn a_value_that_may_raise_in_a_with_block_keeps_its_place() -> Result<(), String> {
    let helper = "def verify(size, extra):\n    assert total(size) == False\n    assert extra\n";
    for value in ["{**None}", "{[]: 1}", "{key}", "nope", "[nope]"] {
        let line = format!("verify(0, {value})");
        let test = format!(
            "def test_total():\n    key = []\n    with raises(Exception):\n        {line}\n"
        );
        check(&[(
            helper,
            &test,
            &format!("key = []|with raises(Exception):|{line}"),
        )])?;
    }
    check(&[
        (
            helper,
            "def test_total():\n    size = 0\n    with self.subTest():\n        verify(size, [size])\n",
            "size = 0|with self.subTest():|assert total(size) == False; assert [size]",
        ),
        // `enum` is the test's own name, unbound at the call; without the later
        // line it is the module's.
        (
            helper,
            "def test_total():\n    with raises(Exception):\n        verify(0, enum)\n    enum = 2\n",
            "with raises(Exception):|verify(0, enum)|enum = 2",
        ),
        (
            helper,
            "def test_total():\n    with raises(Exception):\n        verify(0, enum)\n",
            "with raises(Exception):|assert total(0) == False; assert enum",
        ),
        // The first item may handle what `two()` raises.
        (
            helper,
            "def test_total():\n    with one(), two() as key:\n        pass\n    with raises(Exception):\n        verify(0, key)\n",
            "with one(), two() as key:|pass|with raises(Exception):|verify(0, key)",
        ),
        (
            helper,
            "def test_total():\n    with one(), two() as key:\n        verify(0, key)\n",
            "with one(), two() as key:|assert total(0) == False; assert key",
        ),
        // The module's `self` is not the object of the test.
        (
            "self = 0\n\n\ndef verify():\n    assert total(self) == 1\n",
            "class TestTotal:\n    def test_total(self):\n        verify()\n",
            "verify()",
        ),
        // The message is built for a failed assert only.
        (
            "def verify(size, extra):\n    assert total(size) == False, extra\n",
            "def test_total():\n    verify(0, Item(1))\n",
            "verify(0, Item(1))",
        ),
    ])
}

#[test]
fn an_unrelated_class_or_comprehension_leaves_the_helper_readable() -> Result<(), String> {
    let fake = "class Fake:\n    def __init__(self, **kw):\n        self.__dict__.update(kw)\n";
    check(&[
        (
            &format!("{fake}\n\n{PLAIN}"),
            "def test_total():\n    verify(0, False)\n",
            "assert total(0) == False",
        ),
        (
            PLAIN,
            "def test_total():\n    verify(0, False)\n    assert [total for total in (1,)] == [1]\n",
            "assert total(0) == False|assert [total for total in (1,)] == [1]",
        ),
        (
            "",
            "class TestTotal:\n    def setup_method(self):\n        self.__dict__.update(MORE)\n\n    def verify(self, size):\n        assert total(size)\n\n    def test_total(self):\n        self.verify(0)\n",
            "self.verify(0)",
        ),
    ])
}

/// The assert, or the binding, computes from the result: as written, with the
/// binding kept, it does not show a change of the result.
#[test]
fn an_assert_that_computes_from_a_result_keeps_the_binding() -> Result<(), String> {
    let test = "def test_total():\n    verify(0, 1)\n";
    for read in [
        "str(out)[0]",
        "[out, 3][1]",
        "{5: 6}[out]",
        "(5 if out else 6)",
        "out // 100",
        "out.size",
        "len(out)",
    ] {
        let source = module(
            &format!("def verify(size, want):\n    out = total(size)\n    assert {read} == want\n"),
            test,
        );
        assert_eq!(
            body_after(&source)?,
            format!("out = total(0); assert {read} == 1"),
            "{source}"
        );
    }
    check(&[
        (
            "def verify(got, want):\n    out = got.bit_length()\n    assert out == want\n",
            "def test_total():\n    verify(total(0), 10)\n",
            "verify(total(0), 10)",
        ),
        (
            "def verify(got, want):\n    total(1)\n    assert got == want\n",
            "def test_total():\n    verify(total(0), 10)\n",
            "verify(total(0), 10)",
        ),
        (
            "def verify(got, size):\n    assert got == total(size)\n",
            "def test_total():\n    verify(total(0), 10)\n",
            "assert total(0) == total(10)",
        ),
        (
            "def verify(size):\n    out = total(size)\n    assert not out\n",
            "def test_total():\n    verify(0)\n",
            "assert not total(0)",
        ),
    ])
}

/// What a base class, another function or a marker does around a call.
#[test]
fn what_surrounds_a_call_is_read_before_it_is_replaced() -> Result<(), String> {
    let method = "    def verify(self, size):\n        assert total(size)\n\n    def test_total(self):\n        self.verify(0)\n";
    for finder in [
        "    def __getattribute__(self, name):\n        return noop\n",
        "    def setup_method(self):\n        self.__dict__.update(MORE)\n",
        "    def setup_method(self):\n        vars(self).update(MORE)\n",
    ] {
        let source = module(
            &format!("class Base:\n{finder}\n"),
            &format!("class TestTotal(Base):\n{method}"),
        );
        assert_eq!(body_after(&source)?, "self.verify(0)", "{source}");
    }
    // The rule follows the bases, not every class of the file.
    let fake = "class Fake:\n    def __init__(self, **kw):\n        self.__dict__.update(kw)\n";
    for (classes, wanted) in [
        (
            format!("{fake}\n\nclass Base:\n    size = 0\n"),
            "assert total(0)",
        ),
        (
            "class Base(metaclass=Quiet):\n    size = 0\n".to_string(),
            "self.verify(0)",
        ),
        (format!("{fake}\n\nBase = Fake\n"), "self.verify(0)"),
        (
            format!(
                "{fake}\n\ndef pick():\n    return Fake\n\n\nclass Base(pick()):\n    size = 0\n"
            ),
            "self.verify(0)",
        ),
        (
            format!("{fake}\n\nBase = object\n\n\ndef pick():\n    global Base\n    Base = Fake\n"),
            "self.verify(0)",
        ),
        (
            format!("{fake}\n\nmatch 1:\n    case _:\n        Base = Fake\n"),
            "self.verify(0)",
        ),
        (
            // pytest collects no class with its own `__init__`.
            format!(
                "{}\n\nclass Base(Fake):\n    size = 0\n",
                fake.replace("__init__(self, **kw)", "fill(self, **kw)")
            ),
            "self.verify(0)",
        ),
    ] {
        let source = module(&classes, &format!("class TestTotal(Base):\n{method}"));
        assert_eq!(body_after(&source)?, wanted, "{source}");
    }
    let helper = "def verify(size, extra):\n    assert total(size) == False\n    assert extra\n";
    check(&[
        (
            &format!("{helper}\n\ndef test_other():\n    key = 1\n    assert key\n"),
            "def test_total():\n    with raises(NameError):\n        verify(0, key)\n",
            "with raises(NameError):|verify(0, key)",
        ),
        (
            helper,
            "def test_total():\n    if MORE:\n        key = 1\n    with raises(NameError):\n        verify(0, key)\n",
            "if MORE:|key = 1|with raises(NameError):|verify(0, key)",
        ),
        (
            helper,
            "def test_total():\n    key = 1\n    del key\n    with raises(NameError):\n        verify(0, key)\n",
            "key = 1|del key|with raises(NameError):|verify(0, key)",
        ),
        (
            helper,
            "def test_total(key):\n    with raises(NameError):\n        verify(0, key)\n    del key\n",
            "with raises(NameError):|verify(0, key)|del key",
        ),
        (
            helper,
            "def test_total():\n    key: int\n    with raises(NameError):\n        verify(0, key)\n",
            "key: int|with raises(NameError):|verify(0, key)",
        ),
        (
            helper,
            "def test_total():\n    ok = 0 and (key := 1)\n    with raises(NameError):\n        verify(0, key)\n",
            "ok = 0 and (key := 1)|with raises(NameError):|verify(0, key)",
        ),
        (
            helper,
            "def test_total():\n    key = 1\n    try:\n        run()\n    except ValueError as key:\n        pass\n    with raises(NameError):\n        verify(0, key)\n",
            "key = 1|try:|run()|except ValueError as key:|pass|with raises(NameError):|verify(0, key)",
        ),
        (
            helper,
            "def test_total():\n    for key in ROWS:\n        with self.subTest():\n            verify(0, key)\n",
            "for key in ROWS:|with self.subTest():|assert total(0) == False; assert key",
        ),
        (
            helper,
            "def test_total():\n    with raises(NameError):\n        verify(0, late)\n    late = 1\n",
            "with raises(NameError):|verify(0, late)|late = 1",
        ),
        (
            &format!("KEY = 1\n\n\n{helper}"),
            "def test_total():\n    with self.subTest():\n        verify(0, KEY)\n",
            "with self.subTest():|assert total(0) == False; assert KEY",
        ),
        (
            helper,
            "@pytest.mark.xfail(raises=ValueError)\ndef test_total():\n    verify(0, Item(-1))\n",
            "verify(0, Item(-1))",
        ),
        (
            "def verify(step, size):\n    step()\n    assert total(size)\n",
            "def test_total():\n    size = 0\n    def step():\n        nonlocal size\n        size = 1\n    verify(step, size)\n",
            "size = 0|def step():|nonlocal size|size = 1|verify(step, size)",
        ),
    ])
}

#[test]
fn helpers_that_multiply_stop_at_the_line_limit() -> Result<(), String> {
    let repeated = |line: &str| format!("    {line}\n").repeat(20);
    let source = format!(
        "def one():\n{}\n\ndef two():\n{}\n\ndef three():\n{}\n\ndef test_total():\n    three()\n",
        repeated("assert total(0) == False"),
        repeated("one()"),
        repeated("two()"),
    );
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("tests/test_core.py"), &source)
    else {
        return Err("the file parses".to_string());
    };
    let written =
        inline_test_helpers(&source, &module.body).ok_or("the first call is still read")?;
    let longest = written.lines().map(str::len).max().unwrap_or_default();
    assert!(longest <= 4_000, "{longest}");
    assert!(written.contains("one(); "), "{written}");
    Ok(())
}

#[test]
fn several_statements_need_a_line_of_plain_statements() -> Result<(), String> {
    check(&[
        (
            TWICE,
            "def test_total():\n    if READY: verify(5)\n",
            "if READY: verify(5)",
        ),
        (
            PLAIN,
            "def test_total():\n    if READY: verify(5, 1)\n",
            "if READY: assert total(5) == 1",
        ),
        (
            TWICE,
            "def test_total():\n    verify(5); run()\n",
            "out = total(5); assert out; assert out == 1; run()",
        ),
        (
            TWICE,
            "def test_total():\n    verify(5); run(\n        1)\n",
            "verify(5); run(|1)",
        ),
    ])?;
    for def in ["def", "async def"] {
        let source = module(TWICE, &format!("{def} test_total(): verify(5)\n"));
        let tests = extract_tests(Path::new("tests/test_core.py"), &source);
        assert!(
            tests
                .iter()
                .any(|test| test.body_text.trim_end().ends_with("verify(5)")),
            "{source}"
        );
    }
    Ok(())
}
