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
