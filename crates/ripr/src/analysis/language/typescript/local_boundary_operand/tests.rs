#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! Which boundaries read a local the owner computes (#20482).

use super::{LocalComparison, boundary_local};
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
    let mut unread = test_owner("f", "src/m.ts");
    unread.arity = None;
    unread.source_text = Some("function f({ s }) { let k = s + 1; }".to_string());
    assert_eq!(boundary_local("k == 5", &unread), None);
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
