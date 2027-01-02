#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::*;
use crate::analysis::language::python::owners_tests::extract_owners;

const CONTEXT: &str = "class Context:
    def __init__(self, role, size=1):
        self.role = role
        self.size = size
        self.check_name = True


";

/// The fields that `new` leaves alone in place of `old`, where `make` is
/// `body` after the class.
fn apart(module: &str, new: &str, old: &str) -> Option<Vec<String>> {
    let line = module.lines().position(|line| line == new)? + 1;
    let owner = extract_owners(Path::new("subject.py"), module)
        .into_iter()
        .find(|owner| owner.name == "make")?;
    FieldsApart::of(module, &owner, line, Some(old)).map(|apart| apart.fields.into_iter().collect())
}

fn made(rest: &str) -> String {
    format!("{CONTEXT}def make():\n    ctx = Context(\"b\")\n{rest}    return ctx\n")
}

const NEW: &str = "    ctx = Context(\"b\")";
const OLD: &str = "    ctx = Context(\"a\")";

#[test]
fn a_field_set_later_or_from_another_argument_is_apart() {
    assert_eq!(
        apart(&made("    ctx.role = 1\n"), NEW, OLD),
        Some(vec!["check_name".into(), "role".into(), "size".into()])
    );
    assert_eq!(
        apart(&made(""), NEW, OLD),
        Some(vec!["check_name".into(), "size".into()])
    );
    let direct = format!("{CONTEXT}def make():\n    return Context(\"a\", size=2)\n");
    assert_eq!(
        apart(
            &direct,
            "    return Context(\"a\", size=2)",
            "    return Context(\"a\", size=3)"
        ),
        Some(vec!["check_name".into(), "role".into()])
    );
    // A class of another module: only what the function sets itself.
    let imported = "from lib import Context\n\n\ndef make():\n    ctx = Context(\"b\")\n    ctx.role = 1\n    return ctx\n";
    assert_eq!(apart(imported, NEW, OLD), Some(vec!["role".into()]));
    let texts = "class Context:\n    def __init__(self, role):\n        self.label = f\"a {role}\"\n        self.size = 1\n\n\ndef make():\n    ctx = Context(\"b\")\n    return ctx\n";
    assert_eq!(apart(texts, NEW, OLD), Some(vec!["size".into()]));
    let record = "from dataclasses import dataclass\n\n\n@dataclass\nclass Point:\n    x: int\n    y: int = 0\n\n\ndef make():\n    return Point(2)\n";
    assert_eq!(
        apart(record, "    return Point(2)", "    return Point(1)"),
        Some(vec!["y".into()])
    );
    // The first argument of `Point(2)` is `x`, not `KIND`.
    for (import, name) in [
        ("import ClassVar", "ClassVar[str]"),
        ("import ClassVar as Shared", "Shared[str]"),
        ("import ClassVar", "\"ClassVar[str]\""),
    ] {
        let shared = format!("from typing {import}\n{record}").replace(
            "    x: int\n",
            &format!("    KIND: {name} = \"k\"\n    x: int\n"),
        );
        assert_eq!(
            apart(&shared, "    return Point(2)", "    return Point(1)"),
            None,
            "{shared}"
        );
    }
}

#[test]
fn an_argument_that_may_reach_every_field_leaves_none_apart() {
    for rest in [
        "    fill(ctx)\n",
        "    ctx.fill()\n",
        "    ctx.size = ctx.role\n",
        "    other = ctx\n",
        "    ctx.size = f\"{ctx.role}\"\n",
    ] {
        assert_eq!(apart(&made(rest), NEW, OLD), None, "{rest}");
    }
    for class in [
        // The class computes, hooks or inherits something.
        "class Context(Base):\n    def __init__(self, role):\n        self.role = role\n        self.size = 1\n\n\n",
        "class Context:\n    def __init__(self, role):\n        self.role = role\n        self.fill()\n\n\n",
        "class Context:\n    def __init__(self, role):\n        self.role = int(role)\n        self.size = 1\n\n\n",
        "class Context:\n    def __init__(self, role):\n        self.role = role\n        self.size = self.role\n\n\n",
        "class Context:\n    def __init__(self, role):\n        self.role = role\n        self.size = 1\n\n    def __setattr__(self, name, value):\n        pass\n\n\n",
        "class Context:\n    def __init__(self, role):\n        if role:\n            raise ValueError\n        self.size = 1\n\n\n",
    ] {
        let module = format!("{class}def make():\n    ctx = Context(\"b\")\n    return ctx\n");
        assert_eq!(apart(&module, NEW, OLD), None, "{class}");
    }
    // Not one constructor call with another argument.
    let module = made("");
    for old in [
        "    ctx = Other(\"a\")",
        "    ctx = Context(*rows)",
        "    ctx = Context(load())",
        "    ctx = \"a\"",
        "    ctx = Context(\"b\")",
    ] {
        assert_eq!(apart(&module, NEW, old), None, "{old}");
    }
    let lower = "def make():\n    ctx = build(\"b\")\n    ctx.role = 1\n    return ctx\n";
    assert_eq!(
        apart(lower, "    ctx = build(\"b\")", "    ctx = build(\"a\")"),
        None
    );
}

#[test]
fn an_assertion_on_fields_apart_reads_nothing_of_the_change() {
    let apart = FieldsApart {
        owner: "make".into(),
        fields: ["size".into(), "check_name".into()].into(),
        numeric: Vec::new(),
    };
    let body = |after: &str| format!("def test_make():\n    ctx = make()\n{after}");
    for assertion in [
        "assert ctx.size == 1",
        "assert ctx.check_name is False",
        "assert (ctx.size, ctx.check_name) == (1, False)",
        "assert make().size == 1",
        "self.assertEqual(ctx.size, 1)",
    ] {
        assert!(
            apart.is_all_read_by(assertion, &body(&format!("    {assertion}\n"))),
            "{assertion}"
        );
    }
    for assertion in [
        "assert ctx.role == \"a\"",
        "assert (ctx.size, ctx.role) == (1, \"a\")",
        "assert ctx.size == expected(ctx)",
        "assert ctx.size == limit",
        "assert ctx == Context(\"a\")",
        "assert ctx.size.real == 1",
        "assert other().size == 1",
        "assert 1 == 1",
    ] {
        assert!(
            !apart.is_all_read_by(assertion, &body(&format!("    {assertion}\n"))),
            "{assertion}"
        );
    }
    for before in [
        "    ctx.fill()\n",
        "    fill(ctx)\n",
        "    ctx = change(ctx)\n",
        "    ctx = make()\n",
    ] {
        assert!(
            !apart.is_all_read_by("assert ctx.size == 1", &body(before)),
            "{before}"
        );
    }
}

/// The fields left alone when `return R(old, 2)` becomes `return R(new, 2)`,
/// and the parameters that must hold a number for that.
fn computed(head: &str, old: &str, new: &str) -> Option<(Vec<String>, Vec<String>)> {
    let line = |value: &str| format!("    return R({value}, 2)");
    let module = format!("{head}\n\n\ndef make(n):\n{}\n", line(new));
    let at = module.lines().position(|text| text == line(new))? + 1;
    let owner = extract_owners(Path::new("subject.py"), &module)
        .into_iter()
        .find(|owner| owner.name == "make")?;
    let apart = FieldsApart::of(&module, &owner, at, Some(&line(old)))?;
    Some((apart.fields.into_iter().collect(), apart.numeric))
}

const RECORD: &str =
    "from dataclasses import dataclass\n\n\n@dataclass\nclass R:\n    a: int\n    b: int";

#[test]
fn a_computed_argument_leaves_the_other_fields_apart() {
    let b = || vec!["b".to_string()];
    let n = || vec!["n".to_string()];
    for (old, new, numeric) in [
        ("n", "n + 1", n()),
        ("n - 1", "n", n()),
        ("n * 2", "n * 3", vec![]),
        ("n / 2", "n / 4", vec![]),
        ("1 if n > 2 else 0", "1 if n > 3 else 0", vec![]),
    ] {
        assert_eq!(computed(RECORD, old, new), Some((b(), numeric)), "{new}");
    }
    for (old, new) in [
        ("n", "n.pop()"),
        ("n / 2", "n / 0"),
        ("n[0]", "n[1]"),
        ("n", "n + m"),
        ("n", "n + [0]"),
    ] {
        assert_eq!(computed(RECORD, old, new), None, "{new}");
    }
}

#[test]
fn standard_records_keep_each_argument_in_its_field() {
    let b = Some((vec!["b".to_string()], vec!["n".to_string()]));
    for head in [
        "from typing import NamedTuple\n\n\nclass R(NamedTuple):\n    a: int\n    b: int",
        "import typing\n\n\nclass R(typing.NamedTuple):\n    a: int\n    b: int",
        "from collections import namedtuple\n\nR = namedtuple(\"R\", \"a b\")",
        "from collections import namedtuple\n\nR = namedtuple(\"R\", \"a, b\")",
        "import collections\n\nR = collections.namedtuple(\"R\", [\"a\", \"b\"])",
    ] {
        assert_eq!(computed(head, "n", "n + 1"), b, "{head}");
    }
    for head in [
        "from fakes import NamedTuple\n\n\nclass R(NamedTuple):\n    a: int\n    b: int",
        "from fakes import namedtuple\n\nR = namedtuple(\"R\", \"a b\")",
        "from collections import namedtuple\n\nR = namedtuple(\"R\", NAMES)",
        "from collections import namedtuple\n\nR = namedtuple(\"R\", \"a b\")\nR = wrap(R)",
    ] {
        assert_eq!(computed(head, "n", "n + 1"), None, "{head}");
    }

    let namespace = "from types import SimpleNamespace\n\n\ndef make():\n    return SimpleNamespace(a=2, b=3)\n";
    let edit = |module: &str| {
        apart(
            module,
            "    return SimpleNamespace(a=2, b=3)",
            "    return SimpleNamespace(a=1, b=3)",
        )
    };
    assert_eq!(edit(namespace), Some(vec!["b".into()]));
    assert_eq!(edit(&namespace.replace("types", "fakes")), None);
}
