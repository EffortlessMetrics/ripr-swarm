#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::function_names_at;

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
