use super::*;
use crate::analysis::language::python::owners_tests::extract_owners;
use std::path::Path;

/// The owner of the changed `line`, and the unused class the rule names.
fn read(source: &str, line: usize) -> Result<(String, Option<String>), String> {
    let owners = extract_owners(Path::new("app/rows.py"), source);
    let owner = owners
        .iter()
        .filter(|owner| owner.start_line <= line && line <= owner.end_line)
        .min_by_key(|owner| owner.end_line - owner.start_line)
        .ok_or("fixture must parse an owner around the changed line")?;
    Ok((
        owner.qualified_name.clone(),
        unused_local_class(source, owner, line),
    ))
}

#[test]
fn given_a_class_written_inside_a_function_then_its_body_belongs_to_the_function()
-> Result<(), String> {
    for (source, line, owner) in [
        (
            "def describe(n):\n    class Row:\n        size = n + 1\n\n    return Row.size\n",
            3,
            "describe",
        ),
        // The class line itself.
        (
            "def describe(n):\n    class Row:\n        size = n + 1\n\n    return Row.size\n",
            2,
            "describe",
        ),
        // In a method of a class at the top of the file.
        (
            "class Maker:\n    def describe(self, n):\n        class Row:\n            size = n + 1\n\n        return Row.size\n",
            4,
            "Maker.describe",
        ),
        // A method of the class written inside the function keeps its own
        // owner.
        (
            "def describe(n):\n    class Row:\n        def get(self):\n            return n + 1\n\n    return Row().get()\n",
            4,
            "Row.get",
        ),
        // A class at the top of the file keeps its own owner.
        (
            "class Row:\n    size = 1 + 1\n\n\ndef describe(n):\n    return Row.size\n",
            2,
            "Row",
        ),
    ] {
        assert_eq!(read(source, line)?.0, owner, "{source}");
    }
    Ok(())
}

#[test]
fn given_a_function_that_never_uses_its_class_then_the_class_is_named() -> Result<(), String> {
    for (source, line) in [
        (
            "def describe(n):\n    class Row:\n        size = n + 1\n\n    return n\n",
            3,
        ),
        // The annotated form.
        (
            "def describe(n):\n    class Row:\n        size: int = n\n\n    return n\n",
            3,
        ),
        // The function reads another plain attribute only.
        (
            "def describe(n):\n    class Row:\n        size = n + 1\n        other = 2\n\n    return Row.other\n",
            3,
        ),
        // The class body names itself in a string annotation only.
        (
            "def describe(n):\n    class Row:\n        size = n + 1\n        nxt: \"Row\" = None\n\n    return n\n",
            3,
        ),
        // Under a branch of the function.
        (
            "def describe(n):\n    if n:\n        class Row:\n            size = n + 1\n\n    return n\n",
            4,
        ),
        // A line that is not one plain store, in a class nothing names.
        (
            "def describe(n):\n    class Row:\n        if n > 1:\n            size = 5\n\n    return n\n",
            3,
        ),
    ] {
        assert_eq!(read(source, line)?.1.as_deref(), Some("Row"), "{source}");
    }
    Ok(())
}

#[test]
fn given_a_function_that_may_use_its_class_then_nothing_is_named() -> Result<(), String> {
    for (source, line) in [
        // The attribute the line binds is read.
        (
            "def describe(n):\n    class Row:\n        size = n + 1\n\n    return Row.size\n",
            3,
        ),
        // The class itself leaves the function, is called, or is handed on.
        (
            "def describe(n):\n    class Row:\n        size = n + 1\n\n    return Row\n",
            3,
        ),
        (
            "def describe(n):\n    class Row:\n        size = n + 1\n\n    return Row().size\n",
            3,
        ),
        (
            "def describe(n):\n    class Row:\n        size = n + 1\n\n    return show(Row)\n",
            3,
        ),
        // A dunder attribute reads the whole class.
        (
            "def describe(n):\n    class Row:\n        size: int = n\n\n    return Row.__annotations__[\"size\"].__name__\n",
            3,
        ),
        (
            "def describe(n):\n    class Row:\n        size = n + 1\n\n    return Row.__dict__\n",
            3,
        ),
        // A nested function or a lambda reads it.
        (
            "def describe(n):\n    class Row:\n        size = n + 1\n\n    def get():\n        return Row.size\n\n    return get()\n",
            3,
        ),
        (
            "def describe(n):\n    class Row:\n        size = n + 1\n\n    return (lambda: Row.size)()\n",
            3,
        ),
        // A base, a keyword or a decorator may run code with the class.
        (
            "def describe(n):\n    class Row(Base):\n        size = n + 1\n\n    return n\n",
            3,
        ),
        (
            "def describe(n):\n    class Row(metaclass=Meta):\n        size = n + 1\n\n    return n\n",
            3,
        ),
        (
            "def describe(n):\n    @register\n    class Row:\n        size = n + 1\n\n    return n\n",
            4,
        ),
        // The namespace is read whole, or the name is not a local.
        (
            "def describe(n):\n    class Row:\n        size = n + 1\n\n    return locals()\n",
            3,
        ),
        (
            "def describe(n):\n    global Row\n\n    class Row:\n        size = n + 1\n\n    return n\n",
            5,
        ),
        // A line that is not one plain store, in a class the function reads.
        (
            "def describe(n):\n    class Row:\n        if n > 1:\n            size = 5\n        other = 2\n\n    return Row.other\n",
            3,
        ),
        // Not in a class at all, and in a method of the class.
        ("def describe(n):\n    size = n + 1\n    return n\n", 2),
        (
            "def describe(n):\n    class Row:\n        def get(self):\n            return n + 1\n\n    return n\n",
            4,
        ),
    ] {
        assert_eq!(read(source, line)?.1, None, "{source}");
    }
    Ok(())
}
