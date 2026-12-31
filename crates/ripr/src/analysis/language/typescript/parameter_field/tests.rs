#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! Which edits of a parameter's field are the only change of the result
//! (#23224).

use super::*;

fn field(source: &str, old: &str) -> Option<String> {
    let new = source.lines().find(|line| line.contains("o.b = "))?;
    ts_changed_parameter_field(
        Some(source),
        &["o".to_string(), "n".to_string()],
        Some(old),
        new,
    )
    .and_then(|fields| fields.first().map(|field| field.key.clone()))
}

#[test]
fn a_field_set_on_a_returned_parameter_is_the_only_change() {
    for source in [
        "function f(o: any) {\n  o.b = 3\n  return o\n}",
        "function f(o: { a: number; b?: number }) {\n  o.b = 3;\n  return o;\n}",
        "const f = (o, n) => {\n  o.a = n;\n  if (n > 1) return o;\n  o.b = 3;\n  return o;\n}",
        "function f(o) {\n  o.b = o.a + 1;\n  return o;\n}",
    ] {
        assert_eq!(
            field(source, "  o.b = 2;").as_deref(),
            Some("b"),
            "{source}"
        );
    }
}

#[test]
fn a_field_that_something_else_can_read_is_not() {
    for source in [
        // Another field takes the value.
        "function f(o) {\n  o.b = 3;\n  o.a = o.b + 1;\n  return o;\n}",
        "function f(o) {\n  o.b = 3;\n  const { b } = n;\n  return o;\n}",
        // The object is handed on, or has a method that can read the field.
        "function f(o) {\n  o.b = 3;\n  log(o);\n  return o;\n}",
        "function f(o) {\n  o.b = 3;\n  o.reset();\n  return o;\n}",
        "function f(o) {\n  const p = o;\n  o.b = 3;\n  return o;\n}",
        "function f(o) {\n  o.b = 3;\n  o[n] = 1;\n  return o;\n}",
        // The result is not the object, or not always.
        "function f(o) {\n  o.b = 3;\n  return o.a;\n}",
        "function f(o) {\n  o.b = 3;\n  if (n) return null;\n  return o;\n}",
        "function f(o) {\n  o.b = 3;\n  return o as Other;\n}",
        "function f(o) {\n  o.b = 3;\n}",
        "function f(o) {\n  o.b = 3;\n  n.map(() => 1);\n  return o;\n}",
        // The value may do more.
        "function f(o) {\n  o.b = next();\n  return o;\n}",
    ] {
        assert_eq!(field(source, "  o.b = 2;"), None, "{source}");
    }
    // Another field, or another object.
    let source = "function f(o) {\n  o.b = 3;\n  return o;\n}";
    assert_eq!(field(source, "  o.c = 3;"), None);
    assert_eq!(field(source, "  n.b = 3;"), None);
}

#[test]
fn a_test_object_with_accessors_is_seen() {
    assert!(may_hold_accessors("const o = { set b(v) { this.a = v } }"));
    assert!(may_hold_accessors("f(new Item())"));
    assert!(!may_hold_accessors("expect(f({ a: 'new' }).a).toBe(1)"));
}

#[test]
fn a_check_of_the_field_on_the_argument_is_told_from_one_on_the_result() {
    let fields = [TypeScriptChangedField {
        key: "limit".to_string(),
        value: "3".to_string(),
        old_value: "2".to_string(),
    }];
    let reads = |observed: &str, body: &str| {
        reads_field_of_argument(observed, body, &fields, &["f".to_string()])
    };
    let argument =
        "const o: any = { name: 'n' };\nexpect(f(o).name).toBe('n');\nexpect(o.limit).toBe(3);";
    assert!(reads("o.limit", argument));
    assert!(!reads("o.name", argument));
    assert!(!reads("f(o).limit", argument));
    for result in [
        "const r = f({});",
        "const r: any = f({});",
        "let r;\nr = f({});",
    ] {
        assert!(!reads("r.limit", result), "{result}");
    }
}
