#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::*;

fn scopes(source: &str, fn_line: usize, fn_name: &str) -> NameScopes {
    name_scopes_for_fn(source, fn_line, fn_name).unwrap_or_default()
}

fn strings(segments: &[&str]) -> Vec<String> {
    segments.iter().map(|s| s.to_string()).collect()
}

fn imports_of(scope: &NameScope, name: &str) -> Vec<UseBinding> {
    scope.imports_of(name).cloned().collect()
}

/// #14087: `value_items` holds exactly the items whose name a bare call
/// runs as a value that is not a function.
#[test]
fn records_const_static_and_tuple_struct_items_as_value_items() {
    let source = "\
mod tests {
    const limit: fn(u32) -> u32 = other;
    static table: fn(u32) -> u32 = other;
    struct wrap(u32);
    struct unit;
    struct braced { x: u32 }
    enum choice { A }
    type alias = u32;
    trait shape {}
    fn helper() {}
    fn probe() {
        const inner: u32 = 1;
        assert_eq!(limit(1), 1);
    }
}
";
    let found = scopes(source, 11, "probe");
    assert_eq!(found.scopes.len(), 3, "fn body, mod tests, file root");
    let names = |names: &BTreeSet<String>| names.iter().cloned().collect::<Vec<_>>();
    assert_eq!(names(&found.scopes[0].value_items), strings(&["inner"]));
    assert_eq!(
        names(&found.scopes[1].value_items),
        strings(&["limit", "table", "wrap"])
    );
    for name in [
        "limit", "table", "wrap", "unit", "braced", "choice", "alias", "shape", "helper",
    ] {
        assert!(found.scopes[1].defines.contains(name), "{name} is defined");
    }
    assert!(found.scopes[2].value_items.is_empty());
}

/// #14087 shape B: `r#name` and `name` are one name, so every recorded
/// spelling drops the raw prefix.
#[test]
fn records_raw_identifiers_under_their_plain_names() {
    let source = "\
mod r#inner {}
mod tests {
    use crate::b::r#render;
    use crate::r#a::{r#snap as r#draw, r#other::*};
    extern crate r#alloc;
    const r#limit: u32 = 1;
    fn r#helper() {}
    fn probe() {
        assert_eq!(render(1), 1);
    }
}
";
    let found = scopes(source, 8, "probe");
    assert_eq!(found.scopes.len(), 3, "fn body, mod tests, file root");
    let tests = &found.scopes[1];
    assert_eq!(
        imports_of(tests, "render"),
        vec![UseBinding::Path(strings(&["crate", "b", "render"]))]
    );
    assert!(imports_of(tests, "r#render").is_empty());
    assert_eq!(
        imports_of(tests, "draw"),
        vec![UseBinding::Renamed(strings(&["crate", "a", "snap"]))]
    );
    // #20440: a plain `extern crate` binds its crate path, as `use alloc;`
    // does; the raw spelling is read under the plain name.
    assert_eq!(
        imports_of(tests, "alloc"),
        vec![UseBinding::Path(strings(&["alloc"]))]
    );
    assert_eq!(tests.globs, vec![Some(strings(&["crate", "a", "other"]))]);
    assert!(tests.defines.contains("limit") && tests.defines.contains("helper"));
    assert!(tests.value_items.contains("limit"));
    assert!(found.scopes[2].child_modules.contains("inner"));
}

#[test]
fn records_scopes_innermost_first_with_imports_globs_and_definitions() {
    let source = "\
pub mod celsius { pub fn snap(v: u32) -> u32 { v } }
#[cfg(test)]
mod tests {
    use super::*;
    use super::celsius::snap;
    use crate::{a::{self}, b::render as draw};
    #[test]
    fn rounds() {
        use super::other::snap as snap;
        assert_eq!(snap(1), 1);
    }
}
";
    let found = scopes(source, 8, "rounds");
    assert_eq!(found.scopes.len(), 3, "fn body, mod tests, file root");
    assert!(found.scopes[0].fn_body);
    assert_eq!(found.scopes[0].modules, vec!["tests".to_string()]);
    assert_eq!(
        imports_of(&found.scopes[0], "snap"),
        vec![UseBinding::Path(strings(&["super", "other", "snap"]))]
    );
    assert!(!found.scopes[0].block_binds("snap"));
    assert!(!found.scopes[1].fn_body);
    assert_eq!(found.scopes[1].modules, vec!["tests".to_string()]);
    assert_eq!(
        imports_of(&found.scopes[1], "snap"),
        vec![UseBinding::Path(strings(&["super", "celsius", "snap"]))]
    );
    assert_eq!(found.scopes[1].globs, vec![Some(strings(&["super"]))]);
    assert!(!found.scopes[1].defines.contains("snap"));
    assert!(found.scopes[2].modules.is_empty());
    assert!(
        found.scopes[2].child_modules.contains("celsius"),
        "the root declares `mod celsius`"
    );
    assert!(!found.scopes[2].defines.contains("snap"));

    assert_eq!(
        imports_of(&found.scopes[1], "draw"),
        vec![UseBinding::Renamed(strings(&["crate", "b", "render"]))]
    );
    assert_eq!(
        imports_of(&found.scopes[1], "a"),
        vec![UseBinding::Path(strings(&["crate", "a"]))]
    );
}

#[test]
fn a_module_item_of_the_name_is_a_definition_of_that_scope() {
    let source = "\
pub fn delay() -> u32 { 5 }
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn warm() { assert_eq!(delay(), 5); }
}
";
    let found = scopes(source, 6, "warm");
    assert_eq!(found.scopes.len(), 3);
    assert!(!found.scopes[1].defines.contains("delay"));
    assert!(found.scopes[2].defines.contains("delay"));
    assert!(found.scopes[1].child_modules.is_empty());
    assert!(found.scopes[2].child_modules.contains("tests"));
}

/// Review finding: a `use` inside a nested block binds its name only in
/// that block, so it is recorded as block-bound, never as the function
/// body's own import. The same name imported at the body's top level is
/// an ordinary import (control).
#[test]
fn a_block_local_use_is_block_bound_not_function_wide() {
    let source = "\
#[test]
fn mixed() {
    use crate::a::render;
    {
        use crate::b::render;
        assert_eq!(render(2), 4);
    }
    let check = || {
        use crate::c::*;
    };
    assert_eq!(render(1), 2);
}
";
    let found = scopes(source, 2, "mixed");
    let body = &found.scopes[0];
    assert!(body.fn_body);
    assert_eq!(
        imports_of(body, "render"),
        vec![UseBinding::Path(strings(&["crate", "a", "render"]))],
        "only the top-level import is the body's own"
    );
    assert!(body.block_bindings.contains("render"));
    assert!(body.block_globs, "the closure's glob is block-bound");
    assert!(body.block_binds("render"));

    let top_only = "\
#[test]
fn top() {
    use crate::a::render;
    assert_eq!(render(1), 2);
}
";
    let found = scopes(top_only, 2, "top");
    assert!(!found.scopes[0].block_binds("render"));
    assert_eq!(
        imports_of(&found.scopes[0], "render"),
        vec![UseBinding::Path(strings(&["crate", "a", "render"]))]
    );
}

/// Review finding: a nested fn's own `use` binds only inside that fn,
/// yet its calls are part of the test body's text, so it is
/// block-bound; a block-local rename records the name it renames.
#[test]
fn a_nested_fn_item_and_a_block_rename_are_block_bound() {
    let source = "\
mod tests {
    use crate::b::render;
    #[test]
    fn t() {
        fn via_a(x: i32) -> i32 {
            use crate::a::render;
            render(x)
        }
        {
            use crate::a::draw as fast;
        }
        assert_eq!(via_a(1), 2);
    }
}
";
    let found = scopes(source, 4, "t");
    let body = &found.scopes[0];
    assert!(body.fn_body);
    assert!(body.defines.contains("via_a"));
    assert!(imports_of(body, "render").is_empty());
    assert!(
        body.block_binds("render"),
        "the nested fn's `use` is block-bound"
    );
    assert!(body.block_bindings.contains("fast"));
    assert!(body.block_rename_targets.contains("draw"));
    assert!(!body.block_rename_targets.contains("render"));

    // From the nested fn itself, its `use` is its own top-level import,
    // and the enclosing test body does not re-count it as block-bound.
    let inner = scopes(source, 5, "via_a");
    assert_eq!(
        imports_of(&inner.scopes[0], "render"),
        vec![UseBinding::Path(strings(&["crate", "a", "render"]))]
    );
    assert!(inner.scopes[1].fn_body);
    assert!(!inner.scopes[1].block_bindings.contains("render"));
}

/// Segments come from the syntax tree: spacing around `::` does not
/// matter, and a leading `::`, a renamed `extern crate` or one with an
/// attribute binds opaquely (#20440).
#[test]
fn use_paths_are_read_through_the_syntax_tree() {
    let source = "\
mod tests {
    use crate :: b :: render;
    use ::other::render as other_render;
    extern crate dep as a;
    #[macro_use]
    extern crate mac;
    use ::glob::*;
    fn t() {}
}
";
    let found = scopes(source, 8, "t");
    let tests = &found.scopes[1];
    assert_eq!(
        imports_of(tests, "render"),
        vec![UseBinding::Path(strings(&["crate", "b", "render"]))]
    );
    assert_eq!(imports_of(tests, "other_render"), vec![UseBinding::Opaque]);
    assert_eq!(imports_of(tests, "a"), vec![UseBinding::Opaque]);
    assert_eq!(imports_of(tests, "mac"), vec![UseBinding::Opaque]);
    assert_eq!(tests.globs, vec![None]);
}

fn generated_scopes(source: &str, line: usize, name: &str, items: bool) -> Option<NameScopes> {
    let parse = parse_clean_source_file(source)?;
    name_scopes_for_test_caller(
        &parse.tree(),
        &LineIndex::new(source),
        None,
        line,
        name,
        Some(MacroGeneratedOrigin {
            body_declares_items: items,
        }),
    )
}

fn has_owner_import(scopes: &NameScopes) -> bool {
    scopes.scopes.iter().any(|scope| {
        imports_of(scope, "owner") == vec![UseBinding::Path(strings(&["demo", "owner"]))]
    })
}

#[test]
fn macro_invocation_line_borrows_enclosing_module_imports() -> Result<(), String> {
    let source = "\
use demo::owner;\n\
child_table! {\n\
    child_under(3, 5, true)\n\
}\n";
    let scopes = generated_scopes(source, 2, "child_under", false)
        .ok_or_else(|| "invocation scopes".to_string())?;
    assert!(has_owner_import(&scopes), "{scopes:?}");
    Ok(())
}

#[test]
fn indented_macro_invocation_keeps_module_imports() -> Result<(), String> {
    let source = "\
mod tests {\n\
    use demo::owner;\n\
    child_table!(child_under);\n\
}\n";
    let scopes = generated_scopes(source, 3, "child_under", false)
        .ok_or_else(|| "indented invocation scopes".to_string())?;
    assert!(has_owner_import(&scopes), "{scopes:?}");
    Ok(())
}

#[test]
fn generated_test_never_borrows_a_same_name_sibling_on_its_line() {
    // `mod a { gen!(case); } mod b { #[test] fn case() {..} }` on one line:
    // the line does not open the invocation, so no scopes, and the
    // sibling's `use` is never lent to the generated test.
    let source = "\
mod a { child_table!(case); } mod b { use demo::owner; #[test] fn case() { owner(1); } }\n";
    assert!(generated_scopes(source, 1, "case", false).is_none());
}

#[test]
fn authored_test_on_the_invocation_line_is_not_a_generated_one() {
    // Provenance, not the line, selects the path: an authored summary
    // never takes the invocation fallback.
    let source = "use demo::owner;\nchild_table!(case);\n";
    let parse = parse_clean_source_file(source);
    assert!(parse.is_some());
    let tree = parse.map(|parse| parse.tree());
    assert!(tree.is_some_and(|tree| {
        name_scopes_for_test_caller(&tree, &LineIndex::new(source), None, 2, "case", None).is_none()
    }));
}

#[test]
fn a_rebound_std_macro_name_takes_no_invocation_scopes() {
    let origin = Some(MacroGeneratedOrigin::default());
    let run = |source: &str, line: usize| -> Result<Option<NameScopes>, String> {
        let parse = parse_clean_source_file(source).ok_or("parse")?;
        Ok(name_scopes_for_test_caller(
            &parse.tree(),
            &LineIndex::new(source),
            None,
            line,
            "case",
            origin,
        ))
    };
    // Control: no rebinding, the invocation scopes are borrowed.
    let plain = "use demo::owner;\nchild_table!(case);\n";
    assert!(matches!(run(plain, 2), Ok(Some(_))));
    // A local `macro_rules!` reusing a std name, an explicit import of it.
    let local = "use demo::owner;\nmacro_rules! assert_eq { () => {}; }\nchild_table!(case);\n";
    assert!(matches!(run(local, 3), Ok(None)));
    let imported = "use demo::owner;\nuse other::assert_eq;\nchild_table!(case);\n";
    assert!(matches!(run(imported, 3), Ok(None)));
    // Raw identifiers name the same binding, including an import alias.
    for import in [
        "use other::r#assert_eq;",
        "use other::anything as r#assert_eq;",
    ] {
        let source = format!("use demo::owner;\n{import}\nchild_table!(case);\n");
        assert!(matches!(run(&source, 3), Ok(None)), "{import}");
    }
}

#[test]
fn opaque_macro_calls_in_a_generated_body_may_declare() {
    // `helpers::bind!()` may expand to a `use`; a bare name that is not a
    // known std expression macro may too. Bare std assertions are exempt.
    assert!(expansion_declares_items(
        "fn t() { helpers::bind!(); owner(1); }"
    ));
    assert!(expansion_declares_items("fn t() { bind!(); owner(1); }"));
    // #21380: a closure parameter no call resolves through rebinds no callee.
    assert!(!expansion_declares_items(
        "fn t() { let n = owner(1).map(|v| v.to_string()); assert_eq!(n, None); }"
    ));
    assert!(expansion_declares_items(
        "fn t() { let n = pick().map(|owner| owner(1)); }"
    ));
    assert!(expansion_declares_items(
        "fn t() { let n = pick().map(|owner| apply(owner)); }"
    ));
    assert!(expansion_declares_items(
        "fn t() { let n = pick().map(|owner| { assert_eq!(owner (1), 2) }); }"
    ));
    assert!(expansion_declares_items(
        "fn t() { std::assert_eq!(1, 1); }"
    ));
    assert!(!expansion_declares_items(
        "fn t() { assert_eq!(owner(1), 2); }"
    ));
}

#[test]
fn several_invocations_on_one_line_borrow_no_scopes() {
    let source = "use demo::a::render;\nt!(one); mod x { use demo::b::render; t!(two); }\n";
    assert!(generated_scopes(source, 2, "two", false).is_none());
    assert!(generated_scopes(source, 2, "one", false).is_none());
}

#[test]
fn non_let_bindings_in_an_expansion_count_as_declarations() {
    for body in [
        "let f = |render: i32| render + 1; f(1);",
        "for render in 0..1 { render; }",
        "if let Some(render) = x { render; }",
        "match x { Some(render) => render, None => 0 };",
    ] {
        let text = format!("#[test]\nfn case() {{ {body} }}\n");
        assert!(expansion_declares_items(&text), "{body}");
    }
    assert!(!expansion_declares_items(
        "#[test]\nfn case() { let want = 3; assert_eq!(owner(1), want); }\n"
    ));
}

#[test]
fn expansion_with_local_items_borrows_no_invocation_scopes() {
    let source = "use demo::owner;\nchild_table!(case);\n";
    assert!(generated_scopes(source, 2, "case", true).is_none());
    assert!(!expansion_declares_items(
        "#[test]\nfn case() { assert_eq!(owner(1), 2); }\n"
    ));
    assert!(expansion_declares_items(
        "#[test]\nfn case() { use other::owner; assert_eq!(owner(1), 2); }\n"
    ));
    assert!(expansion_declares_items(
        "use other::owner;\n#[test]\nfn case() { owner(1); }\n"
    ));
    assert!(expansion_declares_items(
        "#[test]\nfn case() { fn owner() {} owner(); }\n"
    ));
}

#[test]
fn unparseable_or_missing_function_yields_none() {
    assert!(name_scopes_for_fn("fn broken( {", 1, "broken").is_none());
    assert!(name_scopes_for_fn("fn present() {}", 1, "absent").is_none());
    assert!(name_scopes_for_fn("fn present() {}", 2, "present").is_none());
}
#[test]
fn same_named_functions_on_one_line_have_no_unique_scope() {
    let source = "mod left { fn check() {} } mod right { fn check() {} }";
    assert!(name_scopes_for_fn(source, 1, "check").is_none());
}
#[test]
fn function_type_parameters_refuse_module_name_borrowing() {
    let source = "fn check<'a, helpers, const N: usize>() {}";
    let scopes = name_scopes_for_fn(source, 1, "check");
    assert!(scopes.as_ref().is_some_and(|scopes| {
        scopes
            .scopes
            .first()
            .is_some_and(|scope| scope.defines.contains("helpers") && !scope.defines.contains("N"))
    }));
}

/// #14087 shape C: an item-position macro invocation records the names its
/// definition or input may declare or import; a std expression macro, an
/// expression-position call and an unrelated definition record nothing.
#[test]
fn item_position_macros_record_the_names_they_may_emit() {
    let source = "\
mod tests {
    macro_rules! def { () => { fn render() {} use crate::b::fast; } }
    macro_rules! quiet { () => { fn other() {} } }
    macro_rules! local { ($name:ident) => { fn $name() { use crate::b::inner; fn nested() {} } } }
    macro_rules! matched { (fn $name:ident) => { use crate::b::lifted; } }
    macro_rules! shaped { () => { fn a(x: impl Iterator<Item = u8>) -> [u8; 3] { use crate::b::sig; } type F = fn(); use crate::b::kept; fn b() -> impl Iterator<Item = u8> where u8: Copy { use crate::b::ret; } use crate::b::after; } }
    shaped!();
    macro_rules! grouped { (fn $n:ident) => { use crate::b::{ga, gb}; } }
    grouped!(fn y);
    macro_rules! pointer { () => { type G = fn() -> u8; use crate::b::{pa, pb}; extern \"C\" { fn ffi(); } } }
    pointer!();
    macro_rules! meta { ($fn:item) => { $fn extern \"C\" { fn mffi(); } } }
    meta!(struct Z;);
    matched!(fn ignored);
    def!();
    quiet!();
    local!(made);
    handed!(slow);
    fn probe() {
        assert_eq!(render(1), 1);
        let n = len!(render);
        empty!();
    }
}
";
    let found = scopes(source, 19, "probe");
    let module = &found.scopes[1];
    for name in [
        "render", "fast", "other", "slow", "made", "lifted", "kept", "after", "ga", "gb", "pa",
        "pb", "ffi", "mffi",
    ] {
        assert!(module.macro_binds.contains(name), "{name}");
    }
    // Items inside a generated function's body stay local to that body.
    for name in ["inner", "nested", "sig", "ret"] {
        assert!(!module.macro_binds.contains(name), "{name}");
    }
    assert!(!module.macro_binds_any);
    // The body's macros: `assert_eq!` is std, `len!(..)` is an expression, and
    // `empty!()` is an unseen macro with no input.
    let body = &found.scopes[0];
    assert!(body.macro_binds_any);
    assert!(!body.macro_binds.contains("render"));
}
