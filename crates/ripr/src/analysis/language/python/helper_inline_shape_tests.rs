#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Which everyday helper shapes a test is read through (#21506). Each row
//! gives the statement the test then holds; a row that must stay as written
//! gives none.

use super::owners_tests::extract_tests;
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
            "assert (total(0) + 1) * 2 == 4",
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
fn a_helper_of_several_calls_and_a_folded_number_are_written_whole() -> Result<(), String> {
    check(&[
        (
            &format!("{PLAIN}\n\ndef outer():\n    verify(5, False)\n    verify(0, False)\n"),
            "def test_total():\n    outer()\n",
            "assert total(5) == False; assert total(0) == False",
        ),
        (
            "def verify(size, want):\n    out = size\n    assert out.bit_length() == want\n    assert total(size)\n",
            "def test_total():\n    verify(5, 3)\n",
            "assert (5).bit_length() == 3; assert total(5)",
        ),
        (
            "def verify(run, size, want):\n    assert run(size) == want\n",
            "def test_total():\n    verify(total, 0, False)\n",
            "assert total(0) == False",
        ),
        // A chain of bindings keeps all but its last.
        (
            "def verify(size, want):\n    out = total(size)\n    text = out[0]\n    assert text == want\n",
            "def test_total():\n    verify(0, 'a')\n",
            "out = total(0); assert out[0] == 'a'",
        ),
        // The next line's parenthesis is not this name's call.
        (
            &format!("{PLAIN}\n\nfrom other import verify\n(1)\n"),
            "def test_total():\n    verify(0, False)\n",
            "verify(0, False)",
        ),
    ])
}
