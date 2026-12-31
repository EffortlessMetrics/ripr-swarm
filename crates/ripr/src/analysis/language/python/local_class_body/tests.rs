use super::*;
use crate::analysis::language::python::owners_tests::extract_owners;
use std::path::Path;

/// The owner of the changed `line`, and the class the reading names.
fn read(source: &str, line: usize) -> Result<(String, Option<String>), String> {
    let owners = extract_owners(Path::new("app/rows.py"), source);
    let owner = owners
        .iter()
        .filter(|owner| owner.start_line <= line && line <= owner.end_line)
        .min_by_key(|owner| owner.end_line - owner.start_line)
        .ok_or("fixture must parse an owner around the changed line")?;
    Ok((
        owner.qualified_name.clone(),
        class_holding(source, owner, line),
    ))
}

#[test]
fn given_a_class_written_directly_in_a_function_then_its_body_belongs_to_the_function()
-> Result<(), String> {
    for (source, line, owner) in [
        (
            "def describe(n):\n    class Row:\n        size = n + 1\n\n    return Row.size\n",
            3,
            "describe",
        ),
        // The function never uses the class: still named, whatever follows.
        (
            "def describe(n):\n    class Row:\n        size = n + 1\n\n    return n\n",
            3,
            "describe",
        ),
        // With a base and a decorator, and on a line that is not a store.
        (
            "def describe(n):\n    @keep\n    class Row(Base):\n        if n > 1:\n            size = 5\n\n    return Row\n",
            4,
            "describe",
        ),
        // In a method of a class at the top of the file.
        (
            "class Maker:\n    def describe(self, n):\n        class Row:\n            size = n + 1\n\n        return Row.size\n",
            4,
            "Maker.describe",
        ),
        // In a function written inside another.
        (
            "def outer(n):\n    def describe():\n        class Row:\n            size = n + 1\n\n        return Row.size\n\n    return describe()\n",
            4,
            "outer.describe",
        ),
    ] {
        let (found, class) = read(source, line)?;
        assert_eq!(found, owner, "{source}");
        assert_eq!(class.as_deref(), Some("Row"), "{source}");
    }
    Ok(())
}

#[test]
fn given_a_line_outside_such_a_class_body_then_no_class_is_named() -> Result<(), String> {
    for (source, line, owner) in [
        // A plain statement of the function, before and after the class.
        (
            "def describe(n):\n    size = n + 1\n    class Row:\n        pass\n\n    return size\n",
            2,
            "describe",
        ),
        (
            "def describe(n):\n    class Row:\n        size = 2\n\n    return Row.size + n\n",
            5,
            "describe",
        ),
        // A class under a block of the function keeps the reading it had.
        (
            "def describe(n):\n    if n:\n        class Row:\n            size = n + 1\n\n        return Row.size\n    return 0\n",
            4,
            "describe",
        ),
        (
            "def describe(n):\n    try:\n        class Row:\n            size = n + 1\n    finally:\n        pass\n    return Row.size\n",
            4,
            "describe",
        ),
        // A method of the class written inside the function is an owner of
        // its own.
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
        let (found, class) = read(source, line)?;
        assert_eq!(found, owner, "{source}");
        assert_eq!(class, None, "{source}");
    }
    Ok(())
}
