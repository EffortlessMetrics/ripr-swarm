#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! #21999: which edits of a range check move one end, and which rebindings
//! leave an integer argument alone.

use super::*;
use crate::analysis::language::python::owners_tests::extract_owners;

fn moved(old: &str, new: &str) -> Option<(String, String)> {
    MovedEnd::read(old, new).map(|read| read.operands())
}

#[test]
fn one_moved_end_is_read() {
    let pair = |left: &str, right: &str| Some((left.to_owned(), right.to_owned()));
    for (old, new, expected) in [
        ("if 0 <= v < 10:", "if 0 <= v <= 10:", pair("v", "10")),
        (
            "if not 0 <= v < 10:",
            "if not 0 <= v <= 10:",
            pair("v", "10"),
        ),
        (
            "if not (0 <= v < 10):",
            "if not (0 < v < 10):",
            pair("0", "v"),
        ),
        ("if lo < v < hi:", "if lo <= v < hi:", pair("lo", "v")),
        ("while -1 < v < 9:", "while -1 <= v < 9:", pair("-1", "v")),
        (
            "if 0 <= v and v < 10:",
            "if 0 <= v and v <= 10:",
            pair("v", "10"),
        ),
        (
            "return 1 if 0 <= v < 10 else 2",
            "return 1 if 0 <= v <= 10 else 2",
            pair("v", "10"),
        ),
    ] {
        assert_eq!(moved(old, new), expected, "{old} -> {new}");
    }
}

#[test]
fn any_other_edit_is_not_read() {
    for (old, new) in [
        // An earlier branch may answer the call.
        ("elif 0 <= v < 10:", "elif 0 <= v <= 10:"),
        // One comparison is the plain rule's.
        ("if v < 10:", "if v <= 10:"),
        // Unchanged, two moved, reversed, a moved number, another operand.
        ("if 0 <= v < 10:", "if 0 <= v < 10:"),
        ("if 0 <= v < 10:", "if 0 < v <= 10:"),
        ("if 0 <= v < 10:", "if 0 <= v > 10:"),
        ("if 0 <= v < 10:", "if 0 <= v <= 9:"),
        ("if 0 <= v < 10:", "if 0 <= w <= 10:"),
        // The rest of the condition or of the line changed too.
        ("if 0 <= v < 10:", "if not 0 <= v <= 10:"),
        ("if 0 <= v and v < 10:", "if 0 <= v or v <= 10:"),
        (
            "return 1 if 0 <= v < 10 else 2",
            "return 3 if 0 <= v <= 10 else 2",
        ),
        // Another condition can decide, or an operand has no one value.
        ("if 0 <= v or v < 10:", "if 0 <= v or v <= 10:"),
        ("if flag and 0 <= v < 10:", "if flag and 0 <= v <= 10:"),
        ("if 0 <= f(v) < 10:", "if 0 <= f(v) <= 10:"),
        ("if 0 <= self.v < 10:", "if 0 <= self.v <= 10:"),
        ("if 0 <= v < 1e999:", "if 0 <= v <= 1e999:"),
    ] {
        assert_eq!(moved(old, new), None, "{old} -> {new}");
    }
}

#[test]
fn only_a_conversion_in_place_keeps_an_integer() -> Result<(), String> {
    for (body, expected) in [
        ("    value = int(value)\n", true),
        (
            "    try:\n        value = int(value)\n    except ValueError:\n        return 0\n",
            true,
        ),
        ("    value = float(value)\n    value = int(value)\n", true),
        ("    pass\n", false),
        ("    value = abs(value)\n", false),
        ("    value = int(value, 16)\n", false),
        ("    value = int(other)\n", false),
        ("    value = int(value)\n    value += 1\n", false),
        ("    value = int(value)\n    value = 3\n", false),
        (
            "    value = int(value)\n    for value in range(3):\n        pass\n",
            false,
        ),
        ("    value = int(value)\n    del value\n", false),
        (
            "    value = int(value)\n    if (value := 3):\n        pass\n",
            false,
        ),
        (
            "    value = int(value)\n    with open(\"f\") as value:\n        pass\n",
            false,
        ),
        ("    int = round\n    value = int(value)\n", false),
        ("    int: object = bool\n    value = int(value)\n", false),
        ("    int, other = bool, 1\n    value = int(value)\n", false),
        (
            "    value = int(value)\n    def inner():\n        nonlocal value\n        value = 3\n    inner()\n",
            false,
        ),
    ] {
        let source = format!("def words(value, other=1):\n{body}    return value\n");
        let owners = extract_owners(Path::new("m.py"), &source);
        let owner = owners
            .iter()
            .find(|owner| owner.name == "words")
            .ok_or("owner extracts")?;
        assert_eq!(
            integer_kept_by_rebinding(&source, owner, "value"),
            expected,
            "{body}"
        );
    }
    Ok(())
}
