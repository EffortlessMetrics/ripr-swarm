#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! Which boundaries read a local the owner computes (#20482).

use super::{LocalComparison, boundary_local, readable_checks_line, spells_its_value};
use crate::analysis::language::typescript::tests::test_owner;

fn owner_with_source(
    params: &[&str],
    source: &str,
    arity: Option<usize>,
) -> super::TypeScriptOwner {
    let mut owner = test_owner("f", "src/m.ts");
    owner.params = params.iter().map(|name| name.to_string()).collect();
    owner.arity = arity;
    owner.end_line = owner.start_line + source.matches('\n').count();
    owner.source_text = Some(source.to_string());
    owner
}

fn comparison_line(source: &str, owner: &super::TypeScriptOwner, line_text: &str) -> Option<usize> {
    let needle = line_text.trim_end_matches('\r');
    source.lines().enumerate().find_map(|(index, line)| {
        (line.trim_end_matches('\r') == needle).then_some(owner.source_start_line() + index)
    })
}

fn local(
    params: &[&str],
    body: &str,
    boundary: &str,
    comparison_line_text: &str,
) -> Option<String> {
    let source = if body.contains(comparison_line_text.trim()) {
        format!("function f({}) {{\n{body}\n}}", params.join(", "))
    } else {
        format!(
            "function f({}) {{\n{body}\n{comparison_line_text}\n}}",
            params.join(", ")
        )
    };
    let owner = owner_with_source(params, &source, Some(params.len()));
    let line = comparison_line(&source, &owner, comparison_line_text)?;
    boundary_local(boundary, &owner, line, comparison_line_text, None).map(str::to_string)
}

#[test]
fn a_computed_local_is_named_on_either_side() {
    for (body, boundary, name, at) in [
        (
            "  let word = \"\";",
            "word.length == 1",
            "word",
            "  if (word.length == 1) {}",
        ),
        (
            "  let word: string = \"\";",
            "word.length == 1",
            "word",
            "  if (word.length == 1) {}",
        ),
        (
            "  const at = s.indexOf(\"#\");",
            "at == 0",
            "at",
            "  if (at == 0) {}",
        ),
        ("  const k = s + 1;", "k == 5", "k", "  if (k == 5) {}"),
        ("  let k = s;", "k == 5", "k", "  if (k == 5) {}"),
        ("  const k = s.limit;", "k == 5", "k", "  if (k == 5) {}"),
        (
            "  for (let i = 0; i < s; i++) {\n    if (i == s) {}\n  }",
            "i == s",
            "i",
            "    if (i == s) {}",
        ),
        (
            "  const last = s.length - 1;",
            "s.start == last",
            "last",
            "  if (s.start == last) {}",
        ),
    ] {
        assert_eq!(
            local(&["s"], body, boundary, at).as_deref(),
            Some(name),
            "{body}"
        );
    }
}

#[test]
fn a_parameter_a_rename_a_number_and_an_unknown_name_are_not() {
    for (body, boundary, at) in [
        ("", "s == 5", "  if (s == 5) {}"),
        ("  const k = s;", "k == 5", "  if (s == 5) {}"),
        ("  const max = 1_000;", "s == max", "  if (s == max) {}"),
        ("", "LIMIT == 5", "  if (LIMIT == 5) {}"),
        ("  const wordy = g();", "word == 5", "  if (word == 5) {}"),
        (
            "  // let word = \"\";",
            "word.length == 1",
            "  if (word.length == 1) {}",
        ),
        (
            "  const text = \"let word = 1\";",
            "word.length == 1",
            "  if (word.length == 1) {}",
        ),
        ("  this.const word = 1;", "word == 1", "  if (word == 1) {}"),
        (
            "  let kind = g();",
            "typeof kind == \"string\"",
            "  if (typeof kind == \"string\") {}",
        ),
    ] {
        assert_eq!(
            local(&["s"], body, boundary, at),
            None,
            "{body}: {boundary}"
        );
    }
}

/// #22023: a rest, default or destructured parameter leaves no plain list, so
/// the names come from the signature text.
#[test]
fn a_local_beside_parameters_that_are_no_plain_list_is_named() {
    for (source, boundary, name, at) in [
        (
            "function f(...s) { let k = 0; if (k == 5) {} }",
            "k == 5",
            Some("k"),
            "function f(...s) { let k = 0; if (k == 5) {} }",
        ),
        (
            "function f({ s }) { let k = s + 1; if (k == 5) {} }",
            "k == 5",
            Some("k"),
            "function f({ s }) { let k = s + 1; if (k == 5) {} }",
        ),
        (
            "function f(s, t = g(1)) { const k = s * t; if (k == 5) {} }",
            "k == 5",
            Some("k"),
            "function f(s, t = g(1)) { const k = s * t; if (k == 5) {} }",
        ),
        (
            "(...s) => { let k = 0; if (k == 5) {} }",
            "k == 5",
            Some("k"),
            "(...s) => { let k = 0; if (k == 5) {} }",
        ),
        (
            "function f<T>(...s: T[]) { let k = 0; if (k == 5) {} }",
            "k == 5",
            Some("k"),
            "function f<T>(...s: T[]) { let k = 0; if (k == 5) {} }",
        ),
        (
            "function f<T extends Map<A, B>>(...s: T[]) { let k = 0; if (k == 5) {} }",
            "k == 5",
            Some("k"),
            "function f<T extends Map<A, B>>(...s: T[]) { let k = 0; if (k == 5) {} }",
        ),
        // A parameter, even when an inner scope declares its name again.
        (
            "function f({ k }) { if (k == 5) { return k; } }",
            "k == 5",
            None,
            "function f({ k }) { if (k == 5) { return k; } }",
        ),
        (
            "function f({ k }) { { let k = g(); } if (k == 5) {} }",
            "k == 5",
            None,
            "function f({ k }) { { let k = g(); } if (k == 5) {} }",
        ),
        (
            "function f({ a: k = 2 }) { { let k = g(); } if (k == 5) {} }",
            "k == 5",
            None,
            "function f({ a: k = 2 }) { { let k = g(); } if (k == 5) {} }",
        ),
        // A rename the witness may follow.
        (
            "function f({ s }) {\n  const k = s;\n  if (k == 5) {}\n}",
            "k == 5",
            None,
            "  if (k == 5) {}",
        ),
        // The first parenthesis does not open the parameters.
        (
            "function f<T extends () => void>(...k) { { let k = 0; } if (k == 5) {} }",
            "k == 5",
            None,
            "function f<T extends () => void>(...k) { { let k = 0; } if (k == 5) {} }",
        ),
        (
            "[key(1)](...k) { { let k = 0; } if (k == 5) {} }",
            "k == 5",
            None,
            "[key(1)](...k) { { let k = 0; } if (k == 5) {} }",
        ),
        (
            "@dec(1) f(...k) { { let k = 0; } if (k == 5) {} }",
            "k == 5",
            None,
            "@dec(1) f(...k) { { let k = 0; } if (k == 5) {} }",
        ),
        ("function f(...s", "k == 5", None, "function f(...s"),
    ] {
        let mut owner = test_owner("f", "src/m.ts");
        owner.params = Vec::new();
        owner.arity = None;
        owner.end_line = owner.start_line + source.matches('\n').count();
        owner.source_text = Some(source.to_string());
        let line = comparison_line(source, &owner, at);
        assert!(line.is_some(), "{source}");
        assert_eq!(
            boundary_local(boundary, &owner, line.unwrap_or(0), at, None),
            name,
            "{source}"
        );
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
    let source = "function f(s) {\n  const at = s.indexOf(\"#\");\n  if (at > 0) {\n}";
    let owner = owner_with_source(&["s"], source, Some(1));
    let comparison = "  if (at > 0) {";
    let line = comparison_line(source, &owner, comparison);
    assert!(line.is_some());
    let line = line.unwrap_or(0);
    let read = |old: &str, new: &str| {
        LocalComparison::read("", Some(old), new, &owner, line).map(|comparison| {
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

/// #22242: a block-local `let`/`const` must not bind an outer comparison.
#[test]
fn an_inner_block_local_does_not_bind_an_outer_comparison() {
    for (params, signature, body, boundary, comparison) in [
        (
            &["parts"][..],
            "function f(...parts: string[])",
            "  if (parts.length) {\n    let depth = parts.length;\n    void depth;\n  }",
            "depth == 0",
            "  if (depth > 0) {}",
        ),
        (
            &["parts"][..],
            "export function f(...parts: string[])",
            "  if (parts.length) {\n    const depth = parts.length;\n    void depth;\n  }",
            "depth == 0",
            "  if (depth > 0) {}",
        ),
        (
            &["parts", "depth"][..],
            "function f(parts: string[], depth = 0)",
            "  if (parts.length) {\n    let depth = parts.length;\n  }",
            "depth == 0",
            "  if (depth > 0) {}",
        ),
        (
            &["a"][..],
            "function f({ a })",
            "  { let depth = a; }\n  void a;",
            "depth == 0",
            "  if (depth > 0) {}",
        ),
    ] {
        let source = format!("{signature} {{\n{body}\n{comparison}\n  return \"out\";\n}}");
        let owner = owner_with_source(params, &source, Some(params.len()));
        let line = comparison_line(&source, &owner, comparison);
        assert!(line.is_some(), "{signature}");
        assert_eq!(
            boundary_local(boundary, &owner, line.unwrap_or(0), comparison, None),
            None,
            "{signature}"
        );
    }
}

#[test]
fn a_same_scope_local_before_the_comparison_still_counts() {
    let source = concat!(
        "function f(s) {\n",
        "  let depth = s;\n",
        "  if (depth > 0) {}\n",
        "}"
    );
    let owner = owner_with_source(&["s"], source, Some(1));
    let comparison = "  if (depth > 0) {}";
    let line = comparison_line(source, &owner, comparison);
    assert!(line.is_some());
    assert_eq!(
        boundary_local("depth == 0", &owner, line.unwrap_or(0), comparison, None).as_deref(),
        Some("depth")
    );
}

#[test]
fn a_comparison_inside_the_inner_block_still_reads_the_inner_local() {
    let source = concat!(
        "function f(parts) {\n",
        "  if (parts.length) {\n",
        "    let depth = parts.length;\n",
        "    if (depth > 0) {}\n",
        "  }\n",
        "}"
    );
    let owner = owner_with_source(&["parts"], source, Some(1));
    let comparison = "    if (depth > 0) {}";
    let line = comparison_line(source, &owner, comparison);
    assert!(line.is_some());
    assert_eq!(
        boundary_local("depth == 0", &owner, line.unwrap_or(0), comparison, None).as_deref(),
        Some("depth")
    );
}

#[test]
fn var_inside_a_block_binds_an_outer_comparison() {
    let source = concat!(
        "function f(parts) {\n",
        "  if (parts.length) {\n",
        "    var depth = parts.length;\n",
        "  }\n",
        "  if (depth > 0) {}\n",
        "}"
    );
    let owner = owner_with_source(&["parts"], source, Some(1));
    let comparison = "  if (depth > 0) {}";
    let line = comparison_line(source, &owner, comparison);
    assert!(line.is_some());
    assert_eq!(
        boundary_local("depth == 0", &owner, line.unwrap_or(0), comparison, None).as_deref(),
        Some("depth")
    );
}

#[test]
fn identifier_scan_skips_a_longer_prefix_that_contains_the_name() {
    let source = concat!(
        "function f(s) {\n",
        "  let depth = s;\n",
        "  if (adepth > depth) {}\n",
        "}"
    );
    let owner = owner_with_source(&["s"], source, Some(1));
    let comparison = "  if (adepth > depth) {}";
    let line = comparison_line(source, &owner, comparison);
    assert!(line.is_some());
    assert_eq!(
        boundary_local("depth == 0", &owner, line.unwrap_or(0), comparison, None).as_deref(),
        Some("depth")
    );
}

#[test]
fn a_braceless_for_loop_does_not_bind_a_comparison_after_it() {
    let source = concat!(
        "function f(items) {\n",
        "  let sum = 0;\n",
        "  for (let depth of items) sum += depth;\n",
        "  if (depth > 5) {}\n",
        "}"
    );
    let owner = owner_with_source(&["items"], source, Some(1));
    let comparison = "  if (depth > 5) {}";
    let line = comparison_line(source, &owner, comparison);
    assert!(line.is_some());
    assert_eq!(
        boundary_local("depth == 0", &owner, line.unwrap_or(0), comparison, None),
        None
    );
}

/// Class accessor bodies still credit a `const` local declared in the same body
/// (#22242 must not regress `ts_class_getter_factory_read`).
#[test]
fn a_class_accessor_local_in_the_same_body_still_counts() {
    use crate::analysis::language::typescript::TypeScriptMethodKind;
    use crate::analysis::language::typescript::tests::test_owner;
    use crate::domain::OwnerKind;

    let source = concat!(
        "  get value(): T {\n",
        "    const getter = this._getter;\n",
        "    if (getter === undefined) {\n",
        "      return this._value as T;\n",
        "    }\n",
        "    return this._value as T;\n",
        "  }\n"
    );
    let mut owner = test_owner("value", "src/cache.ts");
    owner.owner_kind = OwnerKind::Method;
    owner.method_kind = TypeScriptMethodKind::Getter;
    owner.end_line = owner.start_line + source.matches('\n').count();
    owner.source_text = Some(source.to_string());
    let old = "    if (getter !== undefined) {";
    let new = "    if (getter === undefined) {";
    let line = comparison_line(source, &owner, new);
    assert!(line.is_some());
    assert_eq!(
        boundary_local("getter == undefined", &owner, line.unwrap_or(0), new, None).as_deref(),
        Some("getter")
    );
    assert!(
        LocalComparison::read(
            "getter == undefined",
            Some(old),
            new,
            &owner,
            line.unwrap_or(0)
        )
        .is_some()
    );
}

/// When the candidate line no longer holds the comparison, scope still uses
/// the old line (#22242 / `currentness_matrix_typescript_comment_replaced_code`).
#[test]
fn a_removed_comparison_line_still_reads_the_function_local() {
    let source = concat!(
        "export function cappedTotal(items: number[]) {\n",
        "    let total = items.reduce((sum, item) => sum + item, 0);\n",
        "    // The cap moved to the caller.\n",
        "    return total;\n",
        "}\n"
    );
    let owner = owner_with_source(&["items"], source, Some(1));
    let old = "    if (total > CAP) {";
    let new = "    // The cap moved to the caller.";
    let line = comparison_line(source, &owner, new);
    assert!(line.is_some());
    assert!(
        LocalComparison::read("", Some(old), new, &owner, line.unwrap_or(0))
            .map(|c| c.local)
            .as_deref()
            == Some("total"),
        "expected boundary-local credit on removed comparison"
    );
}

/// Deleted-line classification passes `old_line_text = None` and the removed
/// text as the changed line (#22242).
#[test]
fn a_deleted_comparison_line_still_reads_the_function_local() {
    let source = concat!(
        "export function cappedTotal(items: number[]) {\n",
        "    let total = items.reduce((sum, item) => sum + item, 0);\n",
        "    return total;\n",
        "}\n"
    );
    let owner = owner_with_source(&["items"], source, Some(1));
    let deleted = "    if (total > CAP) {";
    let line = owner.source_start_line() + 2;
    assert_eq!(
        LocalComparison::read("total == CAP", None, deleted, &owner, line)
            .map(|c| c.local)
            .as_deref(),
        Some("total")
    );
}

#[test]
fn a_duplicate_inner_comparison_line_does_not_credit_after_an_outer_removal() {
    let source = concat!(
        "function f(parts) {\n",
        "  // outer comparison removed\n",
        "  if (parts.length) {\n",
        "    let depth = parts.length;\n",
        "  if (depth > 0) {}\n",
        "  }\n",
        "}\n"
    );
    let owner = owner_with_source(&["parts"], source, Some(1));
    let old_outer = "  if (depth > 0) {}";
    let replacement = "  // outer comparison removed";
    let line = comparison_line(source, &owner, replacement);
    assert!(line.is_some());
    let line = line.unwrap_or(0);
    assert!(LocalComparison::read("", Some(old_outer), replacement, &owner, line).is_none());
    assert!(LocalComparison::read("depth == 0", None, old_outer, &owner, line).is_none());
}

#[test]
fn a_new_comparison_with_a_different_operand_does_not_borrow_the_old_one() {
    let source = concat!(
        "function f(s) {\n",
        "  let depth = s;\n",
        "  if (width > 0) {}\n",
        "}"
    );
    let owner = owner_with_source(&["s"], source, Some(1));
    let old = "  if (depth > 0) {}";
    let new_line = "  if (width > 0) {}";
    let line = comparison_line(source, &owner, new_line);
    assert!(line.is_some());
    assert!(LocalComparison::read("", Some(old), new_line, &owner, line.unwrap_or(0)).is_none());
}

#[test]
fn a_compound_new_line_does_not_borrow_the_old_operand() {
    let source = concat!(
        "function f(s) {\n",
        "  let depth = s;\n",
        "  if (depth > 0 && s) {}\n",
        "}"
    );
    let owner = owner_with_source(&["s"], source, Some(1));
    let old = "  if (depth > 0) {}";
    let new_line = "  if (depth > 0 && s) {}";
    let line = comparison_line(source, &owner, new_line);
    assert!(line.is_some());
    assert!(LocalComparison::read("", Some(old), new_line, &owner, line.unwrap_or(0)).is_none());
}

#[test]
fn the_old_line_fallback_still_denies_an_inner_block_local() {
    let source = concat!(
        "function f(parts) {\n",
        "  // outer comparison removed\n",
        "  if (parts.length) {\n",
        "    let depth = parts.length;\n",
        "  }\n",
        "}"
    );
    let owner = owner_with_source(&["parts"], source, Some(1));
    let old = "  if (depth > 0) {}";
    let replacement = "  // outer comparison removed";
    let line = comparison_line(source, &owner, replacement);
    assert!(line.is_some());
    let line = line.unwrap_or(0);
    assert!(LocalComparison::read("", Some(old), replacement, &owner, line).is_none());
    assert!(LocalComparison::read("depth == 0", None, old, &owner, line).is_none());
}

/// A removed outer comparison must not credit through a different inner read
/// of the same name (#22242).
#[test]
fn a_different_inner_comparison_does_not_credit_a_removed_outer_read() {
    let source = concat!(
        "function f(parts) {\n",
        "  // was: if (depth > 0) {}\n",
        "  if (parts.length) {\n",
        "    let depth = parts.length;\n",
        "    if (depth > 5) {}\n",
        "  }\n",
        "}\n"
    );
    let owner = owner_with_source(&["parts"], source, Some(1));
    let old_outer = "  if (depth > 0) {}";
    let replacement = "  // was: if (depth > 0) {}";
    let line = comparison_line(source, &owner, replacement);
    assert!(line.is_some());
    let line = line.unwrap_or(0);
    assert!(LocalComparison::read("", Some(old_outer), replacement, &owner, line).is_none());
    assert!(LocalComparison::read("depth == 0", None, old_outer, &owner, line).is_none());
}

#[test]
fn a_nested_closure_parameter_does_not_bind_an_outer_comparison() {
    let source = concat!(
        "function f(s) {\n",
        "  const run = (depth) => depth > 0;\n",
        "  if (depth > 0) {}\n",
        "}"
    );
    let owner = owner_with_source(&["s"], source, Some(1));
    let comparison = "  if (depth > 0) {}";
    let line = comparison_line(source, &owner, comparison);
    assert!(line.is_some());
    assert_eq!(
        boundary_local("depth == 0", &owner, line.unwrap_or(0), comparison, None),
        None
    );
}
