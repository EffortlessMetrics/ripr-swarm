use super::*;
use crate::analysis::language::python::owners_tests::extract_owners;
use std::path::Path;

/// The removed-line reading of `line` in the old file `source`.
fn removed_in(source: &str, line: usize) -> Option<String> {
    let owners = extract_owners(Path::new("app/rows.py"), source);
    removed_class_holding(source, &owners, line)
}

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

#[test]
fn given_an_owner_that_is_not_the_innermost_function_then_no_class_is_named() -> Result<(), String>
{
    // The class stands in `describe`, written inside `outer`: asked about
    // `outer`, the reading names nothing.
    let source = "def outer(n):\n    def describe():\n        class Row:\n            size = n + 1\n\n        return Row.size\n\n    return describe()\n";
    let owners = extract_owners(Path::new("app/rows.py"), source);
    let outer = owners
        .iter()
        .find(|owner| owner.qualified_name == "outer")
        .ok_or("fixture must parse `outer`")?;
    let inner = owners
        .iter()
        .find(|owner| owner.qualified_name == "outer.describe")
        .ok_or("fixture must parse `outer.describe`")?;
    assert_eq!(class_holding(source, outer, 4), None);
    assert_eq!(class_holding(source, inner, 4).as_deref(), Some("Row"));
    // The line that opens the class and its decorator are part of it; a
    // blank line and a line past the end name nothing.
    let source =
        "def describe(n):\n    @keep\n    class Row(Base):\n        size = 2\n\n    return Row\n";
    let owner = &extract_owners(Path::new("app/rows.py"), source)[0];
    assert_eq!(owner.qualified_name, "describe");
    assert_eq!(class_holding(source, owner, 3).as_deref(), Some("Row"));
    assert_eq!(class_holding(source, owner, 5), None);
    assert_eq!(class_holding(source, owner, 6), None);
    assert_eq!(class_holding(source, owner, 60), None);
    Ok(())
}

#[test]
fn given_a_removed_line_then_it_is_read_in_the_old_file_under_any_function_name()
-> Result<(), String> {
    let old = "def descr(n):\n    class Row:\n        extra = n + 1\n        size = 2\n\n    return Row.size\n";
    let new = "def describe(n):\n    class Row:\n        size = 2\n\n    return Row.size\n";
    let owner = &extract_owners(Path::new("app/rows.py"), new)[0];
    assert_eq!(owner.qualified_name, "describe");
    // The old file names the function `descr`: the live reading refuses it,
    // the removed-line reading takes the function as it stands.
    assert_eq!(class_holding(old, owner, 3), None);
    assert_eq!(removed_in(old, 3).as_deref(), Some("Row"));
    // A function under a block of another function is not an owner: its
    // lines stay with the function around it, removed or not.
    let nested = "def describe(n):\n    if n:\n        def inner():\n            class Row:\n                extra = n + 1\n                size = 2\n\n            return getattr(Row, 'extra', 0)\n\n        return inner()\n";
    let outer = &extract_owners(Path::new("app/rows.py"), nested)[0];
    assert_eq!(outer.qualified_name, "describe");
    assert_eq!(removed_in(nested, 5), None);
    assert_eq!(class_holding(nested, outer, 5), None);
    // The same at any depth below the block: a function in a function, a
    // method of a class, and a function in such a method.
    for (deep, line) in [
        (
            "def describe(n):\n    if n:\n        def mid():\n            def inner():\n                class Row:\n                    extra = n + 1\n\n                return Row.extra\n\n            return inner()\n\n        return mid()\n",
            6,
        ),
        (
            "def describe(n):\n    with n:\n        class Outer:\n            def get(self):\n                class Row:\n                    extra = n + 1\n\n                return Row.extra\n\n        return Outer().get()\n",
            6,
        ),
        (
            "def describe(n):\n    if n:\n        class Outer:\n            def get(self):\n                def inner():\n                    class Row:\n                        extra = n + 1\n\n                    return Row.extra\n\n                return inner()\n\n        return Outer().get()\n",
            7,
        ),
    ] {
        let outer = &extract_owners(Path::new("app/rows.py"), deep)[0];
        assert_eq!(outer.qualified_name, "describe", "{deep}");
        assert_eq!(removed_in(deep, line), None, "{deep}");
    }
    // A method under a block of a class written directly in the function is
    // an owner, so its own class is named.
    let method = "def describe(n):\n    class Outer:\n        if n:\n            def get(self):\n                class Row:\n                    extra = n + 1\n\n                return Row.extra\n\n    return Outer().get()\n";
    let get = extract_owners(Path::new("app/rows.py"), method)
        .into_iter()
        .find(|owner| owner.name == "get")
        .ok_or("fixture must parse `get`")?;
    assert_eq!(class_holding(method, &get, 6).as_deref(), Some("Row"));
    assert_eq!(removed_in(method, 6).as_deref(), Some("Row"));
    // A removed plain statement of the function names no class.
    let old = "def descr(n):\n    extra = n + 1\n    class Row:\n        size = 2\n\n    return Row.size\n";
    assert_eq!(removed_in(old, 2), None);
    Ok(())
}

#[test]
fn given_a_function_in_the_class_without_an_owner_then_its_lines_name_the_class()
-> Result<(), String> {
    // `get` belongs to a class under a block of `Row`, so it is no owner and
    // its line is read with `describe`.
    let source = "def describe(n):\n    class Row:\n        if n:\n            class Inner:\n                def get(self):\n                    return n + 1\n\n    return 2\n";
    let (owner, class) = read(source, 6)?;
    assert_eq!(owner, "describe");
    assert_eq!(class.as_deref(), Some("Row"));
    assert_eq!(removed_in(source, 6).as_deref(), Some("Row"));
    // Two functions of one name inside each other: the owner's own class.
    let source = "def describe(n):\n    def describe():\n        class Row:\n            size = n + 1\n\n        return Row.size\n\n    class Other:\n        size = n + 2\n\n    return describe()\n";
    let owners = extract_owners(Path::new("app/rows.py"), source);
    let outer = owners
        .iter()
        .find(|owner| owner.qualified_name == "describe")
        .ok_or("fixture must parse `describe`")?;
    assert_eq!(class_holding(source, outer, 9).as_deref(), Some("Other"));
    assert_eq!(class_holding(source, outer, 4), None);
    Ok(())
}

#[test]
fn given_a_function_in_the_class_named_like_the_owner_then_the_owner_is_matched_by_its_lines()
-> Result<(), String> {
    // The inner `describe` is no owner and ends on the owner's last line.
    let source = "def describe(n):\n    print(2)\n    class Row:\n        if n:\n            class Inner:\n                def describe(self):\n                    print(n + 1)\n";
    let (owner, class) = read(source, 7)?;
    assert_eq!(owner, "describe");
    assert_eq!(class.as_deref(), Some("Row"));
    assert_eq!(removed_in(source, 7).as_deref(), Some("Row"));
    Ok(())
}
