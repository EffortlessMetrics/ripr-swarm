#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Pins for `NAME.startswith(..)` / `NAME.endswith(..)` guards (#17965;
//! RIPR-SPEC-0260, "Understood guard forms"): the call is read only as a
//! builtin `str` method on plain string literals, and every other spelling
//! keeps the credit.

use super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::owners_tests::{extract_owners, extract_tests};
use super::str_affix_guard::{affix_atom, is_affix_conjunct};
use super::*;
use std::path::Path;

const OWNER_FILE: &str = "src/files.py";
const TEST_FILE: &str = "tests/test_files.py";

/// An owner whose changed `return 11` sits under `if {guard}:`.
fn guarded(guard: &str) -> String {
    format!("def kind(path, strict=False):\n    if {guard}:\n        return 11\n    return 0\n")
}

/// An owner whose changed `return 11` follows `if {guard}: return 0`.
fn after_exit(guard: &str) -> String {
    format!("def kind(path, strict=False):\n    if {guard}:\n        return 0\n    return 11\n")
}

/// Classify the `return 11` line of `owner` against a test asserting
/// `{call} == {expected}`.
fn classify(owner: &str, call: &str, expected: &str) -> Result<ExposureClass, String> {
    let line = owner
        .lines()
        .position(|line| line.trim() == "return 11")
        .ok_or("owner has a `return 11` line")?
        + 1;
    let indent = if owner.contains("        return 11") {
        "        "
    } else {
        "    "
    };
    let owners = extract_owners(Path::new(OWNER_FILE), owner);
    let tests = extract_tests(
        Path::new(TEST_FILE),
        &format!(
            "from src.files import kind\n\n\ndef test_kind():\n    assert {call} == {expected}\n"
        ),
    );
    classify_change_with_context(
        Path::new(OWNER_FILE),
        line,
        &format!("{indent}return 11"),
        Some(&format!("{indent}return 10")),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(owner),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

#[test]
fn affix_atoms_parse_only_the_closed_spellings() {
    for text in [
        "path.endswith(\".py\")",
        "path.startswith('src/')",
        "_p.endswith((\".py\", '.pyi'))",
        "path.endswith((\".py\",))",
        "path.endswith((\"a,b\", \"c\"))",
        "path.startswith(\"\")",
        "path.startswith(( \"a\" , \"b\" ))",
        // A tab or a line break between the literals of a tuple.
        "path.endswith((\".py\",\t\".pyi\"))",
        "path.endswith((\n    \".py\",\n    \".pyi\",\n))",
    ] {
        assert!(affix_atom(text).is_some(), "{text}");
        assert!(is_affix_conjunct(&format!("not {text}")), "not {text}");
    }
    for text in [
        // Not a bare name receiver, or another method.
        "self.path.endswith(\".py\")",
        "path.lower().endswith(\".py\")",
        "paths[0].endswith(\".py\")",
        "path.removesuffix(\".py\")",
        "path.endswith",
        // An argument that is not a plain literal or a tuple of them.
        "path.endswith(SUFFIX)",
        "path.endswith((\".py\", SUFFIX))",
        "path.endswith(suffix())",
        "path.endswith(\".py\", 1)",
        "path.endswith(\".py\", 0, 3)",
        "path.endswith(b\".py\")",
        "path.endswith(r\".py\")",
        "path.endswith(f\".{ext}\")",
        "path.endswith(\"\\n\")",
        "path.endswith(\"\"\".py\"\"\")",
        "path.endswith(\".p\" \"y\")",
        "path.endswith([\".py\"])",
        "path.endswith(())",
        "path.endswith()",
        "path.endswith((\".py\" if strict else \".txt\",))",
        // Anything after the call.
        "path.endswith(\".py\") == strict",
        "path.endswith(\".py\").real",
        "path.endswith(\".py\") or helper()",
    ] {
        assert_eq!(affix_atom(text), None, "{text}");
    }
}

#[test]
fn an_atom_holds_as_the_str_method_does() {
    for (atom, value, holds) in [
        ("p.endswith(\".py\")", "\"main.py\"", Some(true)),
        ("p.endswith(\".py\")", "'notes.txt'", Some(false)),
        ("p.endswith(\".py\")", "\"py\"", Some(false)),
        ("p.startswith('src/')", "\"src/a.py\"", Some(true)),
        ("p.startswith('src/')", "\"lib/src/a.py\"", Some(false)),
        ("p.endswith((\".py\", \".pyi\"))", "\"a.pyi\"", Some(true)),
        ("p.endswith((\".py\", \".pyi\"))", "\"a.pyc\"", Some(false)),
        ("p.startswith(\"\")", "\"\"", Some(true)),
        ("p.startswith(\"é\")", "\"école\"", Some(true)),
        // Case is not folded.
        ("p.endswith(\".py\")", "\"MAIN.PY\"", Some(false)),
        // Not a plain string: the call would raise or is not readable.
        ("p.endswith(\".py\")", "None", None),
        ("p.endswith(\".py\")", "3", None),
        ("p.endswith(\".py\")", "b\"a.py\"", None),
        ("p.endswith(\".py\")", "\"a\\x2epy\"", None),
    ] {
        let parsed = affix_atom(atom);
        assert_eq!(
            parsed.as_ref().and_then(|parsed| parsed.holds(value)),
            holds,
            "{atom} on {value}"
        );
        assert!(parsed.is_some(), "{atom}");
    }
}

#[test]
fn an_input_without_the_affix_does_not_credit() -> Result<(), String> {
    for (owner, call, expected) in [
        (
            guarded("path.endswith(\".py\")"),
            "kind(\"notes.txt\")",
            "0",
        ),
        (
            guarded("path.startswith('src/')"),
            "kind(\"lib/a.py\")",
            "0",
        ),
        (
            guarded("path.endswith((\".py\", \".pyi\"))"),
            "kind(path=\"a.pyc\")",
            "0",
        ),
        // `not` over the atom, and an early exit ahead of the changed line.
        (guarded("not path.endswith(\".py\")"), "kind(\"a.py\")", "0"),
        (after_exit("path.endswith(\".py\")"), "kind(\"a.py\")", "0"),
        (
            after_exit("not path.endswith(\".py\")"),
            "kind(\"a.txt\")",
            "0",
        ),
        // Beside another readable conjunct.
        (
            guarded("strict and path.endswith(\".py\")"),
            "kind(\"a.txt\", True)",
            "0",
        ),
        (
            guarded("path.endswith(\".py\") or path.endswith(\".pyi\")"),
            "kind(\"a.txt\")",
            "0",
        ),
    ] {
        assert_eq!(
            classify(&owner, call, expected)?,
            ExposureClass::WeaklyExposed,
            "{call} against\n{owner}"
        );
    }
    Ok(())
}

#[test]
fn an_input_with_the_affix_keeps_credit() -> Result<(), String> {
    for (owner, call) in [
        (guarded("path.endswith(\".py\")"), "kind(\"main.py\")"),
        (guarded("path.startswith('src/')"), "kind(\"src/a.py\")"),
        (
            guarded("path.endswith((\".py\", \".pyi\"))"),
            "kind(\"a.pyi\")",
        ),
        (guarded("not path.endswith(\".py\")"), "kind(\"a.txt\")"),
        (after_exit("path.endswith(\".py\")"), "kind(\"a.txt\")"),
        (
            guarded("strict and path.endswith(\".py\")"),
            "kind(\"a.py\", True)",
        ),
        (
            guarded("path.endswith(\".py\") or path.endswith(\".pyi\")"),
            "kind(\"a.pyi\")",
        ),
    ] {
        assert_eq!(
            classify(&owner, call, "11")?,
            ExposureClass::Exposed,
            "{call} against\n{owner}"
        );
    }
    Ok(())
}

#[test]
fn an_unreadable_receiver_argument_or_binding_keeps_credit() -> Result<(), String> {
    for (owner, call) in [
        // The owner rebinds the parameter before the guard.
        (
            "def kind(path, strict=False):\n    path = path.lower()\n    if path.endswith(\".py\"):\n        return 11\n    return 0\n".to_string(),
            "kind(\"A.TXT\")",
        ),
        // Arguments this reader does not take.
        (guarded("path.endswith(SUFFIX)"), "kind(\"a.txt\")"),
        (guarded("path.endswith(\".py\", 1)"), "kind(\"a.txt\")"),
        (guarded("path.lower().endswith(\".py\")"), "kind(\"a.txt\")"),
        (guarded("path.endswith(\"\\x2epy\")"), "kind(\"a.txt\")"),
        // A binding that is not a plain string literal.
        (guarded("path.endswith(\".py\")"), "kind(name)"),
        (guarded("path.endswith(\".py\")"), "kind(\"a\" + \".txt\")"),
        (guarded("path.endswith(\".py\")"), "kind(\"a\\x2etxt\")"),
        (guarded("path.endswith(\".py\")"), "kind(Text(\"a.txt\"))"),
        // Another call beside the atom can change what it reads.
        (
            guarded("normalize(path) and path.endswith(\".py\")"),
            "kind(\"a.txt\")",
        ),
    ] {
        assert_eq!(
            classify(&owner, call, "0")?,
            ExposureClass::Exposed,
            "{call} against\n{owner}"
        );
    }
    Ok(())
}
