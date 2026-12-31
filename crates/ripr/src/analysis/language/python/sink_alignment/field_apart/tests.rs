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

/// Reading the file before the edit is a second whole parse. A constructed
/// object whose fields nothing here describes has the same answer without it.
#[test]
fn the_old_file_is_parsed_only_when_a_field_may_be_apart() -> Result<(), String> {
    use crate::analysis::language::python::module_parse::uncached_module_parses;
    let unknown = "from lib import Report\n\n\ndef make():\n    return Report(\"b\")\n";
    let known = "class Report:\n    def __init__(self, role):\n        self.role = role\n        self.size = 1\n\n\ndef make():\n    return Report(\"b\")\n";
    for (module, parses, fields) in [
        (unknown, 0, None),
        (known, 1, Some(vec!["size".to_string()])),
    ] {
        // Extracting the owner parses the new file; every later ask shares it.
        let owner = extract_owners(Path::new("subject.py"), module)
            .into_iter()
            .find(|owner| owner.name == "make")
            .ok_or("`make` is an owner")?;
        let line = owner.start_line + 1;
        parse_module_shared(Path::new("subject.py"), module)?;
        let before = uncached_module_parses();
        let apart = FieldsApart::of(module, &owner, line, Some("    return Report(\"a\")"));
        assert_eq!(uncached_module_parses() - before, parses, "{module}");
        assert_eq!(
            apart.map(|apart| apart.fields.into_iter().collect::<Vec<_>>()),
            fields
        );
    }
    Ok(())
}
