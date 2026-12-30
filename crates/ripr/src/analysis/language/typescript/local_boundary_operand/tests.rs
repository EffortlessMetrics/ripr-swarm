#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! Which boundaries read a local the owner computes (#20482).

use super::{LocalComparison, boundary_local, readable_checks_line, spells_its_value};
use crate::analysis::language::typescript::tests::test_owner;

fn local(params: &[&str], body: &str, boundary: &str) -> Option<String> {
    let mut owner = test_owner("f", "src/m.ts");
    owner.params = params.iter().map(|name| name.to_string()).collect();
    owner.arity = Some(params.len());
    owner.source_text = Some(format!("function f({}) {{\n{body}\n}}", params.join(", ")));
    boundary_local(boundary, &owner).map(str::to_string)
}

#[test]
fn a_computed_local_is_named_on_either_side() {
    for (body, boundary, name) in [
        ("  let word = \"\";", "word.length == 1", "word"),
        ("  let word: string = \"\";", "word.length == 1", "word"),
        ("  const at = s.indexOf(\"#\");", "at == 0", "at"),
        ("  const k = s + 1;", "k == 5", "k"),
        ("  let k = s;", "k == 5", "k"),
        ("  const k = s.limit;", "k == 5", "k"),
        ("  for (let i = 0; i < s; i++) {}", "i == s", "i"),
        ("  const last = s.length - 1;", "s.start == last", "last"),
    ] {
        assert_eq!(
            local(&["s"], body, boundary).as_deref(),
            Some(name),
            "{body}"
        );
    }
}

#[test]
fn a_parameter_a_rename_a_number_and_an_unknown_name_are_not() {
    for (body, boundary) in [
        ("", "s == 5"),
        ("  const k = s;", "k == 5"),
        ("  const max = 1_000;", "s == max"),
        ("", "LIMIT == 5"),
        ("  const wordy = g();", "word == 5"),
        ("  // let word = \"\";", "word.length == 1"),
        ("  const text = \"let word = 1\";", "word.length == 1"),
        ("  this.const word = 1;", "word == 1"),
        ("  let kind = g();", "typeof kind == \"string\""),
    ] {
        assert_eq!(local(&["s"], body, boundary), None, "{body}: {boundary}");
    }
}

/// #22023: a rest, default or destructured parameter leaves no plain list, so
/// the names come from the signature text.
#[test]
fn a_local_beside_parameters_that_are_no_plain_list_is_named() {
    for (source, boundary, name) in [
        ("function f(...s) { let k = 0; }", "k == 5", Some("k")),
        ("function f({ s }) { let k = s + 1; }", "k == 5", Some("k")),
        (
            "function f(s, t = g(1)) { const k = s * t; }",
            "k == 5",
            Some("k"),
        ),
        ("(...s) => { let k = 0; }", "k == 5", Some("k")),
        (
            "function f<T>(...s: T[]) { let k = 0; }",
            "k == 5",
            Some("k"),
        ),
        (
            "function f<T extends Map<A, B>>(...s: T[]) { let k = 0; }",
            "k == 5",
            Some("k"),
        ),
        // A parameter, even when an inner scope declares its name again.
        ("function f({ k }) { return k; }", "k == 5", None),
        ("function f({ k }) { { let k = g(); } }", "k == 5", None),
        (
            "function f({ a: k = 2 }) { { let k = g(); } }",
            "k == 5",
            None,
        ),
        // A rename the witness may follow.
        ("function f({ s }) {\n  const k = s;\n}", "k == 5", None),
        // The first parenthesis does not open the parameters.
        (
            "function f<T extends () => void>(...k) { { let k = 0; } }",
            "k == 5",
            None,
        ),
        ("[key(1)](...k) { { let k = 0; } }", "k == 5", None),
        ("@dec(1) f(...k) { { let k = 0; } }", "k == 5", None),
        ("function f(...s", "k == 5", None),
    ] {
        let mut owner = test_owner("f", "src/m.ts");
        owner.params = Vec::new();
        owner.arity = None;
        owner.source_text = Some(source.to_string());
        assert_eq!(boundary_local(boundary, &owner), name, "{source}");
    }
}

#[test]
fn a_written_out_argument_holds_no_name_and_no_spread() {
    for argument in [
        "\"./\"",
        "10",
        "-1",
        "1_000",
        "true",
        "null",
        "undefined",
        "[\"a\", 2]",
        "{ size: 2, name: \"n\" }",
        "'...x'",
    ] {
        assert!(spells_its_value(argument), "{argument}");
    }
    for argument in [
        "...t.input",
        "/* all */ ...xs",
        "[...xs]",
        "limit",
        "t.input",
        "f(1)",
        "{ size }",
        "{ size: n }",
        "flag ? 1 : 2",
        "`a${b}`",
        "() => 1",
    ] {
        assert!(!spells_its_value(argument), "{argument}");
    }
}

#[test]
fn the_readable_checks_are_counted_and_three_given() {
    let sites: Vec<String> = (1..=5)
        .map(|line| format!("test/a.test.ts:{line}"))
        .collect();
    for (count, expected) in [
        (0, None),
        (1, Some("1 at test/a.test.ts:1")),
        (2, Some("2 at test/a.test.ts:2, test/a.test.ts:1")),
        (
            5,
            Some("5 at test/a.test.ts:5, test/a.test.ts:4, test/a.test.ts:3"),
        ),
    ] {
        assert_eq!(
            readable_checks_line(&sites[..count])
                .as_deref()
                .and_then(|line| line.strip_prefix("typescript_boundary_local_checks: ")),
            expected
        );
    }
    // The closest file comes first and is not the one the limit drops.
    let near_and_far = ["near.ts:3", "near.ts:4", "near.ts:5", "far.ts:3"].map(str::to_string);
    assert_eq!(
        readable_checks_line(&near_and_far).as_deref(),
        Some("typescript_boundary_local_checks: 4 at near.ts:5, near.ts:4, near.ts:3")
    );
}

#[test]
fn an_edit_with_no_shared_boundary_still_names_the_local() {
    let mut owner = test_owner("f", "src/m.ts");
    owner.params = vec!["s".to_string()];
    owner.arity = Some(1);
    owner.source_text = Some("function f(s) {\n  const at = s.indexOf(\"#\");\n}".to_string());
    let read = |old: &str, new: &str| {
        LocalComparison::read("", Some(old), new, &owner).map(|comparison| {
            let (missing, step) = (comparison.limitation("f"), comparison.next_step("f"));
            assert!(
                missing.contains("the changed comparison reads `at`"),
                "{missing}"
            );
            assert!(step.contains("may keep reporting"), "{step}");
        })
    };
    // ufo `withoutTrailingSlash`.
    assert!(read("  if (at !== -1) {", "  if (at > 0) {").is_some());
    for (old, new) in [
        ("  if (s !== -1) {", "  if (s > 0) {"),
        ("  if (at !== -1 && s) {", "  if (at > 0 && s) {"),
        ("  if (s.start !== -1) {", "  if (at > 0) {"),
        ("  return at !== -1;", "  if (at > 0) {"),
    ] {
        assert!(read(old, new).is_none(), "{old} -> {new}");
    }
}
