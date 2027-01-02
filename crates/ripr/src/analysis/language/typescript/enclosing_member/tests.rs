#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::{
    calls_unread, function_names_at, has_word, in_interpolation, only_handed_out, renamed_member,
    stored_value, uses_handed_out, without_comments,
};

#[test]
fn a_builtin_collection_method_call_is_not_credited_as_the_enclosing_function() -> Result<(), String>
{
    let body = "const z = new Set();\nit('grows', () => { z.add(1); });";
    let code = super::super::mask_comments_and_strings_text(body);
    let at = code.find(".add").map(|dot| dot + 1).ok_or("missing .add")?;
    assert!(
        !super::is_named_function_call(body, &code, at, "add"),
        "Set.prototype.add must not stand in for the changed add()"
    );
    Ok(())
}

#[test]
fn a_generic_builtin_collection_initializer_is_also_ignored() -> Result<(), String> {
    let body = "const z = new Set<number>();\nit('grows', () => { z.add(1); });";
    let code = super::super::mask_comments_and_strings_text(body);
    let at = code.find(".add").map(|dot| dot + 1).ok_or("missing .add")?;
    assert!(
        !super::is_named_function_call(body, &code, at, "add"),
        "Set<number> must not stand in for the changed add()"
    );
    Ok(())
}

#[test]
fn a_literal_array_initializer_is_also_ignored() -> Result<(), String> {
    let body = "const z = [1];\nz.add(9);";
    let code = super::super::mask_comments_and_strings_text(body);
    let at = code.find(".add").map(|dot| dot + 1).ok_or("missing .add")?;
    assert!(
        !super::is_named_function_call(body, &code, at, "add"),
        "a local [] literal must not stand in for the changed add()"
    );
    Ok(())
}

#[test]
fn an_earlier_product_call_does_not_block_set_add_suppression() -> Result<(), String> {
    let body = "const q = store.make();\nconst z = new Set();\nz.add(9);";
    let code = super::super::mask_comments_and_strings_text(body);
    let at = code.find(".add").map(|dot| dot + 1).ok_or("missing .add")?;
    assert!(
        !super::is_named_function_call(body, &code, at, "add"),
        "only the receiver of this call should matter"
    );
    Ok(())
}

#[test]
fn a_product_class_whose_name_starts_with_set_still_counts() -> Result<(), String> {
    let body = "const z = new SetStore();\nz.add(9);";
    let code = super::super::mask_comments_and_strings_text(body);
    let at = code.find(".add").map(|dot| dot + 1).ok_or("missing .add")?;
    assert!(
        super::is_named_function_call(body, &code, at, "add"),
        "new SetStore() must not read as builtin new Set()"
    );
    Ok(())
}

#[test]
fn a_product_binding_still_counts_after_unrelated_setup() -> Result<(), String> {
    let body = "const q = store.make();\nconst z = store;\nz.add(9);";
    let code = super::super::mask_comments_and_strings_text(body);
    let at = code.find(".add").map(|dot| dot + 1).ok_or("missing .add")?;
    assert!(
        super::is_named_function_call(body, &code, at, "add"),
        "a product z binding must still count"
    );
    Ok(())
}

#[test]
fn a_product_method_call_still_counts_as_the_enclosing_function() -> Result<(), String> {
    let body = "const store = make();\nit('applies', () => { store.add(1); });";
    let code = super::super::mask_comments_and_strings_text(body);
    let at = code.find(".add").map(|dot| dot + 1).ok_or("missing .add")?;
    assert!(
        super::is_named_function_call(body, &code, at, "add"),
        "a call on the product under test must still count"
    );
    Ok(())
}

#[test]
fn a_property_path_to_the_product_still_counts_as_the_enclosing_function() -> Result<(), String> {
    let body = "const z = new Set();\nconst wrapper = { z: store };\nit('applies', () => { wrapper.z.add(9); });";
    let code = super::super::mask_comments_and_strings_text(body);
    let at = code.find(".add").map(|dot| dot + 1).ok_or("missing .add")?;
    assert!(
        super::is_named_function_call(body, &code, at, "add"),
        "wrapper.z must still count even when an inner binding uses z"
    );
    Ok(())
}

#[test]
fn a_shadowed_collection_binding_does_not_steal_product_credit() -> Result<(), String> {
    let body = "const z = store;\n{ const z = new Set(); }\nz.add(9);";
    let code = super::super::mask_comments_and_strings_text(body);
    let at = code.find("z.add").map(|dot| dot + 2).ok_or("missing add")?;
    assert!(
        super::is_named_function_call(body, &code, at, "add"),
        "contradictory bindings must not demote a product call"
    );
    Ok(())
}

#[test]
fn an_indexed_array_initializer_is_not_a_fresh_local_collection() -> Result<(), String> {
    let body = "const z = [store][0];\nz.add(9);";
    let code = super::super::mask_comments_and_strings_text(body);
    let at = code.find(".add").map(|dot| dot + 1).ok_or("missing .add")?;
    assert!(
        super::is_named_function_call(body, &code, at, "add"),
        "[store][0] must not read as a fresh [] literal"
    );
    Ok(())
}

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
    assert!(in_interpolation("go(`${/* } */ add()}`)", "add"));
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
        "/'/.test(value);//add",
        "/'/.test(value); /* add */ go()",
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

#[test]
fn a_member_that_the_test_defines_itself_is_not_the_handed_out_one() {
    for (body, used) in [
        ("const other = { add() { fail() } };", false),
        ("const other = { size, async add (a) { fail() } };", false),
        ("const other = { add: () => { fail() } };", false),
        ("const other = { add: app.add };", true),
        ("const other = { add(a) { return app.add(a) } };", true),
        ("const other = { ...app, size: 1 };", true),
        ("const other = { ...app, add: () => 1 };", true),
        ("const other = { add };", true),
        ("const other = Build();", true),
        ("", true),
    ] {
        let test = [body.to_string()];
        for call in [
            "() => other.add(1)",
            "() => other?.add(1)",
            "() => other['add'](1)",
            "() => other?.[ \"add\"](1)",
        ] {
            assert_eq!(uses_handed_out(call, &test, "add"), used, "{body} {call}");
        }
    }
    for text in [
        "() => { add(1) }",
        "() => app.other.add(1)",
        "f(add)",
        "f(['add'])",
    ] {
        assert!(uses_handed_out(text, &[], "add"), "{text}");
    }
}

#[test]
fn a_helper_or_a_computed_member_can_run_any_function() {
    for text in [
        "() => low(app)",
        "() => { low() }",
        "low(app, () => 1)",
        "() => app[key](1)",
        "() => app[key]?.(1)",
        "() => Object.values(app)[0](1)",
    ] {
        assert!(calls_unread(text, &["low"]), "{text}");
    }
    for text in [
        "() => app.close()",
        "() => low().close()",
        "() => low()?.close()",
        "() => app.low()",
        "() => lower(app)",
        "low",
        "() => app['close'](1)",
        "() => app[ \"close\" ](1)",
        "[1].length",
    ] {
        assert!(!calls_unread(text, &["low"]), "{text}");
    }
}

#[test]
fn a_member_taken_under_another_name_is_followed() {
    for text in [
        "const { add: run } = app;",
        "const { size, add: run, ...rest } = build();",
        "({ add : run } = app);",
    ] {
        assert_eq!(
            renamed_member(text, "run").as_deref(),
            Some("add"),
            "{text}"
        );
    }
    for text in [
        "const app = { add: run };",
        "go({ add: run }, 1);",
        "const { run } = app;",
        "const { add: rerun } = app;",
        "const x = ready ? add : run;",
    ] {
        assert_eq!(renamed_member(text, "run"), None, "{text}");
    }
}
