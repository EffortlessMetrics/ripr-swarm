#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::{
    function_names_at, has_word, in_interpolation, only_handed_out, stored_value, without_comments,
};

#[test]
fn the_changed_line_is_named_by_the_functions_that_hold_it() {
    let cases: [(&str, &[&str]); 16] = [
        (
            "const impl = (a) => (set, api) => {\n  api.persist = {\n    setOptions: (next) => {\n      if (\n        next.name",
            &["setOptions"],
        ),
        (
            "function outer() {\n  return {\n    async load<T>(id: T): Promise<void> {\n      go()",
            &["load", "outer"],
        ),
        ("const o = {\n  ready: () => done,", &["ready"]),
        ("const o = {\n  size: item => item.length,", &["size"]),
        ("const o = {\n  clear: () => { store.clear() },", &["clear"]),
        (
            "const o = {\n  run: async function () {\n    go()",
            &["run"],
        ),
        (
            "const o = {\n  first: () => {\n    go()\n  },\n  second: () => {\n    go()",
            &["second"],
        ),
        (
            "function useCount() {\n  const add = () => {\n    set((n) => {\n      return n",
            &["add", "useCount"],
        ),
        (
            "function f() {\n  if (a) {\n    for (const b of c) {\n      go()",
            &["f"],
        ),
        ("const o = {\n  get size() {\n    return 1", &[]),
        ("class A {\n  constructor(a) {\n    go()", &[]),
        ("const v = ready ? run : () => {\n  go()", &[]),
        ("const add: Adder = (a) => {\n  go()", &[]),
        (
            "const o = {\n  // fake: () => {\n  real: () => {\n    go('}')",
            &["real"],
        ),
        ("function f() {\n  done()\n}\n}\nnext", &[]),
        ("plain text", &[]),
    ];
    for (text, expected) in cases {
        assert_eq!(function_names_at(text), expected, "{text}");
    }
}

#[test]
fn a_function_the_owner_only_hands_out_needs_a_test_that_names_it() {
    for code in [
        "function f() { const app = { size, add }; return app; function add(a) { go(a) } }",
        "function f() { function add() {} return { add } }",
        "function f() { async function add() {} return { size: size, add: add, } }",
        "function f() { function* add() {} return { add } }",
        "function f(app) { function add() {} app.add = add }",
        "function f() { const add = (a) => { go(a) }; return { add, addAll: 1 } }",
        "function f(app) { function add() {}\n  app.add = add\n  return app }",
    ] {
        assert!(only_handed_out(code, "add"), "{code}");
    }
    for code in [
        // Called, passed on, renamed, or used some other way in the owner.
        "function f() { function add() {} add(); return { add } }",
        "function f() { const app = { add }; app.add(1); function add() {} return app }",
        "function f() { function add() {} return { put: add, add } }",
        "function f() { function add() {} on(size, add, 1); return { add } }",
        "function f() { function add() {} return [size, add, 1] }",
        "function f() { function add() {} return add }",
        "function f() { function add() {} return <a run={add} /> }",
        "function f() { function add() {} return { add } && add == 1 }",
        "function f() { function add() {} return { add: add() } }",
        "function f(app) { function add() {} app.add = add() }",
        "function f(app) { function add() {} app.add = add.bind(app) }",
        // Never handed out, or declared twice.
        "function f() { function add() {} }",
        "function f() { function add() {} { function add() {} } return { add } }",
        // Another name.
        "function f() { function addAll() {} return { addAll } }",
    ] {
        assert!(!only_handed_out(code, "add"), "{code}");
    }
}

#[test]
fn a_name_in_a_template_placeholder_is_a_use() {
    assert!(in_interpolation("go(`a ${add()} b`)", "add"));
    assert!(in_interpolation("go(`${[{ size }].map(add)}`)", "add"));
    assert!(!in_interpolation("go(`add ${size} add`, add)", "add"));
    assert!(!in_interpolation("go(`${addAll()}`)", "add"));
    assert!(in_interpolation("go(`${\"}\" && add()}`)", "add"));
    assert!(in_interpolation(r"go(`${'\'}' + add()}`)", "add"));
}

#[test]
fn a_test_names_a_function_by_its_whole_name_outside_comments() {
    for text in ["app.add(1)", "app['add'](1)", "/'/.test(add(1))"] {
        assert!(has_word(&without_comments(text), "add"), "{text}");
    }
    for text in [
        "app.addAll(1)",
        "go() // add\n",
        "/* add */ go()",
        "/'/.test(value); // add",
    ] {
        assert!(!has_word(&without_comments(text), "add"), "{text}");
    }
}

#[test]
fn a_local_is_followed_to_the_end_of_its_statement() {
    for (text, value) in [
        (
            "const run = () => app.add(1);\ngo();",
            " = () => app.add(1)",
        ),
        ("const run = () => app.add(1)\ngo()", " = () => app.add(1)"),
        ("let run =\n  add;", " =\n  add"),
        (
            "run = async () => {\n  a;\n}\ngo()",
            " = async () => {\n  a;\n}",
        ),
        ("function run() { a; }\ngo()", "() { a; }"),
    ] {
        assert_eq!(stored_value(text, "run").as_deref(), Some(value), "{text}");
    }
    for text in ["app.run = add;", "run == add;", "rerun = add;", "run(add);"] {
        assert_eq!(stored_value(text, "run"), None, "{text}");
    }
}
