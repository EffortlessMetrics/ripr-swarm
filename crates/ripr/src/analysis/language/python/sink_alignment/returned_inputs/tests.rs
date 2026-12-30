#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]

use super::super::super::call_chain_tests::{assert_credit, classify};
use super::returned_inputs;

const OLD: &str = "        return 0";

/// `Box.label` changed from `return 0` to `line`, with the body of one test.
fn check(line: &str, test: &str, credited: bool) -> Result<(), String> {
    let source = format!(
        "class Box:\n    def __init__(self, spec, kind=\"k\"):\n        self.spec = spec\n        self.kind = kind\n\n    def label(self):\n        {line}\n\n    def apply(self, value):\n        self.spec = value\n\n    def refresh(self):\n        self.spec = self.label()\n        return self\n\n\nclass Wide(Box):\n    def label(self):\n        return \"wide\"\n\n\ndef refreshed():\n    return Box(\"a\").refresh()\n"
    );
    let test = format!("from pkg.box import Box, Wide, refreshed\n\n\ndef test_box():\n{test}");
    let finding = classify(
        &[
            ("pkg/__init__.py", ""),
            ("pkg/box.py", &source),
            ("tests/test_box.py", &test),
        ],
        "pkg/box.py",
        7,
        OLD,
        &format!("        {line}"),
    )?;
    assert_credit(&finding, credited, &format!("{line}\n{test}"));
    Ok(())
}

#[test]
fn a_check_of_a_field_the_changed_return_reads_earns_nothing() -> Result<(), String> {
    for (line, test) in [
        (
            "return self.spec + \"!\"",
            "    box = Box(\"a\")\n    assert box.spec == \"a\"\n    box.label()\n",
        ),
        (
            "return self.spec",
            "    box = Wide(\"a\")\n    assert box.spec == \"a\"\n    assert box.label() == \"wide\"\n",
        ),
        (
            "return f\"[{self.spec}]\"",
            "    box = Box(spec=\"a\")\n    out = box.label()\n    assert box.spec == \"a\"\n    assert out is not None\n",
        ),
        (
            "return self.spec if self.kind else \"\"",
            "    \"\"\"The spec for a box, shown with its kind.\"\"\"\n    box = Box(\"a\", kind=\"b\")\n    box.label()\n    assert (box.spec, box.kind) == (\"a\", \"b\")\n",
        ),
    ] {
        check(line, test, false)?;
    }
    Ok(())
}

#[test]
fn a_check_of_the_result_keeps_its_credit() -> Result<(), String> {
    for (line, test) in [
        (
            "return self.spec + \"!\"",
            "    box = Box(\"a\")\n    assert box.spec == \"a\"\n    assert box.label() == \"a!\"\n",
        ),
        (
            "return self.spec + \"!\"",
            "    box = Box(\"a\")\n    box.spec = box.label()\n    assert box.spec == \"a!\"\n",
        ),
        (
            "return self.spec + \"!\"",
            "    box = Box(\"a\")\n    for box.spec in [box.label()]:\n        assert box.spec == \"a!\"\n",
        ),
        (
            "return self.spec + \"!\"",
            "    box = Box(\"a\")\n    out = box.label()\n    setattr(box, \"spec\", out)\n    assert box.spec == \"a!\"\n",
        ),
        (
            "return self.spec + \"!\"",
            "    box = Box(\"a\")\n    box.apply(box.label())\n    assert box.spec == \"a!\"\n",
        ),
        (
            "return self.spec + \"!\"",
            "    box = Box(\"a\")\n    v = box.label()\n    box.apply(v)\n    assert box.spec == \"a!\"\n",
        ),
        (
            "return self.spec + \"!\"",
            "    box = Box(\"a\")\n    box.label()\n    box.refresh()\n    assert box.spec == \"a!\"\n",
        ),
        (
            "return self.spec + \"!\"",
            "    box = Box(\"a\")\n    same = box\n    same.spec = box.label()\n    assert box.spec == \"a!\"\n",
        ),
        (
            "return self.spec + \"!\"",
            "    box = Box(Box(\"a\").label())\n    box.label()\n    assert box.spec == \"a!\"\n",
        ),
        (
            "return self.spec + \"!\"",
            "    box = refreshed()\n    box.label()\n    assert box.spec == \"a!\"\n",
        ),
        (
            "return self.spec",
            "    box = Box([1])\n    box.label().append(2)\n    assert box.spec == [1, 2]\n",
        ),
        (
            "return self.spec",
            "    box = Box([1])\n    out = box.label()\n    out += [2]\n    assert box.spec == [1, 2]\n",
        ),
        (
            "return self.spec",
            "    box = Box([1])\n    out = box.label()\n    out[0] = 9\n    assert box.spec == [9]\n",
        ),
        (
            "return Box(self.spec + \"!\")",
            "    box = Box(\"a\")\n    other = box.label()\n    assert other.spec == \"a!\"\n",
        ),
        (
            "return Box(self.spec + \"!\")",
            "    box = Box(\"a\")\n    box = box.label()\n    assert box.spec == \"a!\"\n",
        ),
    ] {
        check(line, test, true)?;
    }
    Ok(())
}

#[test]
fn only_fields_read_outside_calls_are_inputs() {
    for (line, fields) in [
        ("return self.spec", &["spec"][..]),
        ("return cls.spec + 1", &["spec"]),
        ("return self.a == self.b and not self.c", &["a", "b", "c"]),
        ("return (self.a, f\"{self.b:>4}\")", &["a", "b"]),
        ("return self.items.pop()", &[]),
        ("return sorted(self.items)", &[]),
        ("return self.count + self.bump(self.count)", &[]),
        ("return self.items[0]", &[]),
        ("return other.spec", &[]),
        ("return self.spec + spec", &[]),
        ("return [", &[]),
        ("self.spec = 1", &[]),
        ("returned = self.spec", &[]),
    ] {
        assert_eq!(returned_inputs(line), fields, "{line}");
    }
}
