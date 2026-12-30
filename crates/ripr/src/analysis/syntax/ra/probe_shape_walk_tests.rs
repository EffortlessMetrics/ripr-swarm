#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
//! Frozen nine-walk oracle from main 14afcde1c; do not optimize this oracle.
//! Behavior changes follow production: #18664 added the `Err(..)` payload
//! error-path shape (`call_is_err_payload`).
use super::*;

#[test]
fn arm_geometry_refuses_macro_arrows_and_invalid_source() {
    assert!(
        match_arm_source_ranges("macro_rules! m { ($x:expr) => { $x }; } pub fn f() { m!(1); }")
            .is_empty()
    );
    assert!(match_arm_source_ranges("fn f() { match x { 0 =>").is_empty());
}

pub(super) fn reference_probe_shapes(
    function: &ast::Fn,
    text: &str,
    source: &Arc<str>,
    line_index: &LineIndex,
) -> Vec<ProbeShapeFact> {
    let mut shapes = Vec::new();
    push_unsafe_boundary_probe_shapes(&mut shapes, function, source, line_index);

    for if_expr in function
        .syntax()
        .descendants()
        .filter_map(ast::IfExpr::cast)
    {
        if let Some(condition) = if_expr.condition() {
            push_probe_shape(
                &mut shapes,
                line_index,
                text,
                source,
                ProbeShapeKind::Predicate,
                condition.syntax().text_range().start(),
                condition.syntax().text_range().end(),
            );
        }
    }

    for while_expr in function
        .syntax()
        .descendants()
        .filter_map(ast::WhileExpr::cast)
    {
        if let Some(condition) = while_expr.condition() {
            push_probe_shape(
                &mut shapes,
                line_index,
                text,
                source,
                ProbeShapeKind::Predicate,
                condition.syntax().text_range().start(),
                condition.syntax().text_range().end(),
            );
        }
    }

    for bin_expr in function
        .syntax()
        .descendants()
        .filter_map(ast::BinExpr::cast)
    {
        if bin_expr
            .op_token()
            .is_some_and(|token| is_predicate_operator(token.text()))
        {
            push_probe_shape(
                &mut shapes,
                line_index,
                text,
                source,
                ProbeShapeKind::Predicate,
                bin_expr.syntax().text_range().start(),
                bin_expr.syntax().text_range().end(),
            );
        }
        // RIPR-SPEC-0228: a field assignment (`self.f = ..`, `self.f op= ..`)
        // is a field write, probed as `field_construction` like a
        // constructed field instead of falling to `static_unknown`.
        if field_assignment_path(&bin_expr).is_some() {
            push_probe_shape(
                &mut shapes,
                line_index,
                text,
                source,
                ProbeShapeKind::FieldConstruction,
                bin_expr.syntax().text_range().start(),
                bin_expr.syntax().text_range().end(),
            );
        }
    }

    let body = function.body();
    for return_expr in function
        .syntax()
        .descendants()
        .filter_map(ast::ReturnExpr::cast)
    {
        let range = return_expr.syntax().text_range();
        push_probe_shape(
            &mut shapes,
            line_index,
            text,
            source,
            ProbeShapeKind::ReturnValue,
            range.start(),
            range.end(),
        );
        let return_text = slice_text(text, range.start(), range.end());
        // #6904: a `return` inside a closure, `async` block or nested `fn`
        // leaves that body, not the owner. Share the `direct_calls` filter.
        if has_error_path_text(&return_text)
            && !body
                .as_ref()
                .is_some_and(|body| enclosed_by_nested_fn_like(return_expr.syntax(), body))
        {
            push_probe_shape(
                &mut shapes,
                line_index,
                text,
                source,
                ProbeShapeKind::ErrorPath,
                range.start(),
                range.end(),
            );
        }
    }

    if let Some(tail_expr) = body.as_ref().and_then(|body| body.tail_expr()) {
        let range = tail_expr.syntax().text_range();
        let tail_text = slice_text(text, range.start(), range.end());
        // #15459: mirrors the unit statement-block tail refusal.
        let unit_statement_block = function.ret_type().is_none()
            && ast::BlockExpr::cast(tail_expr.syntax().clone())
                .is_some_and(|block| block.tail_expr().is_none());
        if !unit_statement_block && is_tail_return_value_text(&tail_text) {
            push_probe_shape(
                &mut shapes,
                line_index,
                text,
                source,
                ProbeShapeKind::ReturnValue,
                range.start(),
                range.end(),
            );
            if has_error_path_text(&tail_text) {
                push_probe_shape(
                    &mut shapes,
                    line_index,
                    text,
                    source,
                    ProbeShapeKind::ErrorPath,
                    range.start(),
                    range.end(),
                );
            }
        }
        // #14385: tail `if`/`else` branch values; one shared helper, not a walk.
        super::probe_shapes::push_tail_if_branch_return_values(
            &mut shapes,
            line_index,
            text,
            source,
            &tail_expr,
        );
    }

    for call_expr in function
        .syntax()
        .descendants()
        .filter_map(ast::CallExpr::cast)
    {
        let range = call_expr.syntax().text_range();
        let call_text = slice_text(text, range.start(), range.end());
        push_call_deletion_probe_shape(&mut shapes, line_index, text, source, call_expr.syntax());
        if has_return_value_text(&call_text) && !call_is_argument(&call_expr) {
            push_probe_shape(
                &mut shapes,
                line_index,
                text,
                source,
                ProbeShapeKind::ReturnValue,
                range.start(),
                range.end(),
            );
        }
        if has_error_path_text(&call_text) || call_is_err_payload(&call_expr) {
            push_probe_shape(
                &mut shapes,
                line_index,
                text,
                source,
                ProbeShapeKind::ErrorPath,
                range.start(),
                range.end(),
            );
        }
    }

    for method_call in function
        .syntax()
        .descendants()
        .filter_map(ast::MethodCallExpr::cast)
    {
        let range = method_call.syntax().text_range();
        let method_text = slice_text(text, range.start(), range.end());
        push_call_deletion_probe_shape(&mut shapes, line_index, text, source, method_call.syntax());
        if method_call
            .name_ref()
            .is_some_and(|name| is_effect_call_name(&name.syntax().text().to_string()))
            || has_effect_text(&method_text)
        {
            push_probe_shape(
                &mut shapes,
                line_index,
                text,
                source,
                ProbeShapeKind::SideEffect,
                range.start(),
                range.end(),
            );
        }
    }

    for field in function
        .syntax()
        .descendants()
        .filter_map(ast::RecordExprField::cast)
    {
        let range = field.syntax().text_range();
        push_probe_shape(
            &mut shapes,
            line_index,
            text,
            source,
            ProbeShapeKind::FieldConstruction,
            range.start(),
            range.end(),
        );
    }

    for match_expr in function
        .syntax()
        .descendants()
        .filter_map(ast::MatchExpr::cast)
    {
        if let Some(token) = match_expr.match_token() {
            let snippet = match_expr_probe_text(
                text,
                match_expr.expr().map(|expr| expr.syntax().text_range()),
                match_expr.syntax().text_range(),
            );
            push_probe_shape_with_text(
                &mut shapes,
                line_index,
                ProbeShapeKind::MatchArm,
                token.text_range().start(),
                token.text_range().end(),
                link_shape_text(source, token.text_range().start(), snippet),
                Some((
                    line_index.line(token.text_range().start()),
                    line_index.line_for_range_end(
                        match_expr
                            .expr()
                            .map(|expr| expr.syntax().text_range().end())
                            .unwrap_or(token.text_range().end()),
                    ),
                )),
            );
        }
    }

    for arm in function
        .syntax()
        .descendants()
        .filter_map(ast::MatchArm::cast)
    {
        if let Some(token) = arm.fat_arrow_token() {
            let snippet = match_arm_probe_text(
                text,
                arm.syntax().text_range().start(),
                token.text_range().start(),
            );
            push_probe_shape_with_text(
                &mut shapes,
                line_index,
                ProbeShapeKind::MatchArm,
                token.text_range().start(),
                token.text_range().end(),
                link_shape_text(source, token.text_range().start(), snippet),
                Some((
                    line_index.line(
                        arm.pat()
                            .map(|pat| pat.syntax().text_range().start())
                            .unwrap_or(token.text_range().start()),
                    ),
                    line_index.line_for_range_end(token.text_range().end()),
                )),
            );
        }
    }

    shapes.sort_by(|a, b| {
        a.start_line
            .cmp(&b.start_line)
            .then(a.end_line.cmp(&b.end_line))
            .then(a.kind.as_str().cmp(b.kind.as_str()))
            .then(a.text.cmp(&b.text))
    });
    shapes.dedup_by(|a, b| {
        a.start_line == b.start_line
            && a.end_line == b.end_line
            && a.kind == b.kind
            && a.text == b.text
    });
    shapes
}

fn equivalent_file_facts(text: &str) -> Result<FileFacts, String> {
    let path = Path::new("src/probe_shape_equivalence.rs");
    let actual = summarize_file_with_parser(path, text)?;
    let reference = summarize_file_with_probe_shapes(path, text, reference_probe_shapes)?;
    assert_eq!(actual, reference, "complete FileFacts changed");
    for (left, right) in actual.probe_shapes.iter().zip(&reference.probe_shapes) {
        assert_eq!(
            left.text.shared_source().is_some(),
            right.text.shared_source().is_some()
        );
        if let Some(source) = left.text.shared_source() {
            assert!(Arc::ptr_eq(source, &actual.source));
        }
        if let Some(source) = right.text.shared_source() {
            assert!(Arc::ptr_eq(source, &reference.source));
        }
    }
    Ok(actual)
}

const MIXED: &str = r#"
struct State { value: i32 }
unsafe fn raw(ptr: *const i32) -> i32 { unsafe { *ptr } }
fn mixed(mut x: i32, mut state: State) -> Result<i32, String> {
    if x > 0 { notify(); }
    while x < 3 { x += 1; }
    state.value = x;
    let _record = State { value: x };
    state.send();
    let y = match get(x) {
        Ok(v) if v > 2 => v,
        Ok(v) => v + 1,
        Err(e) => return Err(e),
    };
    Ok(y)
}
#[test]
fn observes() { assert_eq!(mixed(1, State { value: 0 }).unwrap(), 4); }
"#;

#[test]
fn probe_walk_full_facts_all_shape_categories() -> Result<(), String> {
    let facts = equivalent_file_facts(MIXED)?;
    assert_eq!(facts.functions.len(), 3);
    assert_eq!(facts.tests.len(), 1);
    for kind in [
        ProbeShapeKind::Predicate,
        ProbeShapeKind::ReturnValue,
        ProbeShapeKind::ErrorPath,
        ProbeShapeKind::CallDeletion,
        ProbeShapeKind::FieldConstruction,
        ProbeShapeKind::SideEffect,
        ProbeShapeKind::MatchArm,
        ProbeShapeKind::UnsafeBoundary,
    ] {
        assert!(
            facts.probe_shapes.iter().any(|shape| shape.kind == kind),
            "missing {kind:?}"
        );
    }
    assert!(
        facts
            .probe_shapes
            .iter()
            .any(|shape| shape.end_byte > shape.start_byte)
    );
    Ok(())
}

// #11549: only a parsed call to `unreachable_unchecked` / `assert_unchecked`
// relabels an `unsafe` block; a string, comment or similarly named item does not.
#[test]
fn probe_walk_labels_unchecked_assumption_blocks_by_parsed_call_only() -> Result<(), String> {
    let text = r#"
fn assumes(x: u32) -> u32 {
    if x == 0 { unsafe { std::hint::unreachable_unchecked() }; }
    unsafe { core::hint::assert_unchecked(x > 0) };
    x
}
fn plain(p: *const u8) -> u8 {
    // unsafe { unreachable_unchecked() }
    let note = "unreachable_unchecked";
    let _ = note;
    unsafe { *p }
}
fn lookalike() {
    unsafe { my_unreachable_unchecked_total() };
}
fn project_function() {
    unsafe { local::assert_unchecked(true) };
}
fn deferred() {
    unsafe {
        fn never_called() { std::hint::assert_unchecked(true) }
        let _ = || core::hint::unreachable_unchecked();
    }
}
"#;
    let facts = equivalent_file_facts(text)?;
    let labels: Vec<&str> = facts
        .probe_shapes
        .iter()
        .filter(|shape| shape.kind == ProbeShapeKind::UnsafeBoundary)
        .map(|shape| shape.text.as_str())
        .collect();
    let assumed = labels
        .iter()
        .filter(|label| **label == UNCHECKED_ASSUMPTION_LABEL)
        .count();
    assert_eq!(assumed, 2, "{labels:?}");
    assert_eq!(
        labels
            .iter()
            .filter(|label| **label == "unsafe block")
            .count(),
        4,
        "{labels:?}"
    );
    Ok(())
}

// #12196: the call is resolved to the `core::hint` intrinsic through the
// file's `use` bindings, not taken from its spelling.
#[test]
fn probe_walk_resolves_unchecked_assumption_through_use_bindings() -> Result<(), String> {
    let assumed = |text: &str| -> Result<usize, String> {
        let facts = equivalent_file_facts(text)?;
        Ok(facts
            .probe_shapes
            .iter()
            .filter(|shape| shape.kind == ProbeShapeKind::UnsafeBoundary)
            .filter(|shape| shape.text == UNCHECKED_ASSUMPTION_LABEL)
            .count())
    };
    // Established: a bare import, a renamed import, an aliased or imported
    // module, a glob, a block-local import and the `intrinsics` spelling.
    for (name, text) in [
        (
            "bare import",
            "use std::hint::unreachable_unchecked;\nfn f() { unsafe { unreachable_unchecked() }; }\n",
        ),
        (
            "renamed import",
            "use core::hint::assert_unchecked as assume;\nfn f(x: bool) { unsafe { assume(x) }; }\n",
        ),
        (
            "aliased module",
            "use std::hint as h;\nfn f() { unsafe { h::unreachable_unchecked() }; }\n",
        ),
        (
            "imported module",
            "use core::hint::{self, black_box};\nfn f() { unsafe { hint::unreachable_unchecked() }; }\n",
        ),
        (
            "glob",
            "use std::hint::*;\nfn f() { unsafe { unreachable_unchecked() }; }\n",
        ),
        (
            "block-local import",
            "fn f() { use std::hint::unreachable_unchecked; unsafe { unreachable_unchecked() }; }\n",
        ),
        (
            "absolute std path",
            "fn f() { unsafe { ::std::hint::unreachable_unchecked() }; }\n",
        ),
        (
            "absolute core path",
            "fn f(x: bool) { unsafe { ::core::hint::assert_unchecked(x) }; }\n",
        ),
        (
            "import inside the unsafe block",
            "fn f() { unsafe { use std::hint::unreachable_unchecked; unreachable_unchecked() }; }\n",
        ),
        (
            "intrinsics path",
            "fn f(x: bool) { unsafe { std::intrinsics::assert_unchecked(x) }; }\n",
        ),
    ] {
        assert_eq!(assumed(text)?, 1, "{name} must be established");
    }
    // Not established: a bare name nothing imports, a project function of that
    // name, an import from another module, an aliased project module.
    for (name, text) in [
        (
            "unimported bare name",
            "fn f() { unsafe { unreachable_unchecked() }; }\n",
        ),
        (
            "local function",
            "fn unreachable_unchecked() {}\nfn f() { unsafe { unreachable_unchecked() }; }\n",
        ),
        (
            "import from another module",
            "use crate::util::assert_unchecked;\nfn f(x: bool) { unsafe { assert_unchecked(x) }; }\n",
        ),
        (
            "aliased project module",
            "use crate::checks as h;\nfn f() { unsafe { h::unreachable_unchecked() }; }\n",
        ),
        (
            "parent module import is not inherited",
            "use std::hint::unreachable_unchecked;\nmod inner { fn f() { unsafe { unreachable_unchecked() }; } }\n",
        ),
        (
            "nested block import shadows the outer one",
            "use std::hint::assert_unchecked;\nfn f() { unsafe { { use crate::checks::assert_unchecked; assert_unchecked(true); } }; }\n",
        ),
        (
            "local function inside the unsafe block",
            "fn f() { unsafe { fn unreachable_unchecked() {} unreachable_unchecked() }; }\n",
        ),
        (
            "let binding shadows a renamed import",
            "use std::hint::assert_unchecked as assume;\nfn f() { let assume = |_: bool| {}; unsafe { assume(true) }; }\n",
        ),
        (
            "parameter shadows an import",
            "use std::hint::unreachable_unchecked;\nfn f(unreachable_unchecked: fn()) { unsafe { unreachable_unchecked() }; }\n",
        ),
        (
            "raw-spelled parameter shadows an import",
            "use std::hint::unreachable_unchecked;\nfn f(r#unreachable_unchecked: fn()) { unsafe { r#unreachable_unchecked() }; }\n",
        ),
        (
            "raw-spelled parameter shadows a plain call",
            "use std::hint::unreachable_unchecked;\nfn f(r#unreachable_unchecked: fn()) { unsafe { unreachable_unchecked() }; }\n",
        ),
        (
            "absolute path to another crate",
            "fn f() { unsafe { ::other::hint::unreachable_unchecked() }; }\n",
        ),
        (
            "self path",
            "fn f() { unsafe { self::unreachable_unchecked() }; }\n",
        ),
    ] {
        assert_eq!(assumed(text)?, 0, "{name} must keep the plain label");
    }
    Ok(())
}

#[test]
fn probe_walk_full_facts_nested_return_targets_and_duplicate_shapes() -> Result<(), String> {
    let text = r#"
fn outer(x: i32) -> Result<i32, String> {
    fn inner() -> Result<i32, String> { return Err("inner".into()); }
    let deferred = || { return Err::<i32, _>("closure"); };
    let future = async { return Err::<i32, _>("async"); };
    let _ = (deferred, future);
    if x > 0 { return Err("outer".into()); }
    Ok(x)
}
"#;
    let facts = equivalent_file_facts(text)?;
    assert_eq!(facts.functions.len(), 2);
    let outer = facts
        .functions
        .iter()
        .find(|f| f.name == "outer")
        .ok_or("missing outer")?;
    let inner = facts
        .functions
        .iter()
        .find(|f| f.name == "inner")
        .ok_or("missing inner")?;
    assert!(outer.start_line < inner.start_line && outer.end_line > inner.end_line);
    // Nested function predicates/returns are still visited; only the existing
    // return-target exclusion controls ErrorPath ownership. File-level dedup
    // must remain identical when outer and inner contribute the same shape.
    assert!(
        facts
            .probe_shapes
            .iter()
            .any(|s| s.kind == ProbeShapeKind::ReturnValue && s.text.contains("inner"))
    );
    Ok(())
}

#[test]
fn err_payload_call_gets_an_error_path_shape_whatever_its_type_name() -> Result<(), String> {
    // #18664: the payload call inside `Err(..)` is the error payload whether
    // or not its type's name contains `Error`.
    for name in ["PayError", "E", "Oops"] {
        let text = format!(
            "pub enum {name} {{ Code(u32) }}\nfn spaced(x: u32) -> Result<u32, {name}> {{\n    if x > 9 {{\n        return Err(\n            {name}::Code(8),\n        );\n    }}\n    Err::<u32, {name}>({name}::Code(x))\n}}\nfn qualified(x: u32) -> Result<u32, {name}> {{\n    Result::Err({name}::Code(x))\n}}\n"
        );
        let facts = equivalent_file_facts(&text)?;
        for payload in [format!("{name}::Code(8)"), format!("{name}::Code(x)")] {
            let error_paths = facts
                .probe_shapes
                .iter()
                .filter(|s| s.kind == ProbeShapeKind::ErrorPath && &*s.text == payload.as_str())
                .count();
            assert!(
                error_paths >= 1,
                "{name}: missing error-path shape on payload `{payload}`"
            );
        }
    }
    Ok(())
}

#[test]
fn a_call_outside_an_err_construction_gets_no_payload_shape() -> Result<(), String> {
    // Controls: an `Ok(..)` payload, a second argument, a non-`Err` callee
    // ending in `Err` and another enum's `Err` variant stay without an
    // error-path shape of their own.
    let text = "pub enum E { Code(u32) }\nfn ok(x: u32) -> Result<E, u32> {\n    Ok(E::Code(x))\n}\nfn two(x: u32) -> (u32, E) {\n    pair(x, E::Code(x))\n}\nfn wrap(x: u32) -> E {\n    MyErr(E::Code(x))\n}\nfn other(x: u32) -> Outcome {\n    Outcome::Err(E::Code(x))\n}\n";
    let facts = equivalent_file_facts(text)?;
    // The fixture parsed: all four functions are present, so the absence
    // below is not vacuous.
    assert_eq!(facts.functions.len(), 4);
    assert!(
        !facts
            .probe_shapes
            .iter()
            .any(|s| s.kind == ProbeShapeKind::ErrorPath && &*s.text == "E::Code(x)"),
        "no control may give E::Code(x) an error-path shape: {:?}",
        facts
            .probe_shapes
            .iter()
            .filter(|s| s.kind == ProbeShapeKind::ErrorPath)
            .map(|s| s.text.to_string())
            .collect::<Vec<_>>()
    );
    Ok(())
}

#[test]
fn probe_walk_full_facts_multiline_match_metadata_and_unicode() -> Result<(), String> {
    for ending in ["\n", "\r\n"] {
        let text = "// café 🦀\nfn choose(x: i32) -> i32 {\n    match\n        x + 1\n    {\n        1\n        | 2 if x > 0 => 4,\n        _ => 5,\n    }\n}\n".replace('\n', ending);
        let facts = equivalent_file_facts(&text)?;
        let arms: Vec<_> = facts
            .probe_shapes
            .iter()
            .filter(|s| s.kind == ProbeShapeKind::MatchArm)
            .collect();
        assert_eq!(arms.len(), 3);
        assert!(arms.iter().any(|s| s.start_line == 3));
        assert!(arms.iter().any(|s| s.start_line == 7));
    }
    Ok(())
}

#[test]
fn probe_walk_full_facts_macro_opacity_comments_and_same_line_nodes() -> Result<(), String> {
    let text = r##"
macro_rules! hidden { () => { if fake() { send(); } }; }
fn compact(x: i32) -> i32 { let s = r#"match fake() { _ => send() }"#; /* while fake() {} */ hidden!(); if x > 0 { get(x) } else { get(0) } }
fn sibling(x: i32) -> i32 { match x { 0 => 1, _ => 2 } }
"##;
    let facts = equivalent_file_facts(text)?;
    assert_eq!(facts.functions.len(), 2);
    assert!(!facts.probe_shapes.iter().any(|s| s.text.contains("fake")));
    assert!(
        facts
            .probe_shapes
            .iter()
            .any(|s| s.kind == ProbeShapeKind::MatchArm)
    );
    Ok(())
}

#[test]
fn probe_walk_full_facts_real_sources() -> Result<(), String> {
    for (path, text) in [
        (
            "analysis/classify/related_tests.rs",
            include_str!("../../classify/related_tests.rs"),
        ),
        (
            "analysis/workspace/module_graph.rs",
            include_str!("../../workspace/module_graph.rs"),
        ),
    ] {
        let actual = summarize_file_with_parser(Path::new(path), text)?;
        let reference =
            summarize_file_with_probe_shapes(Path::new(path), text, reference_probe_shapes)?;
        assert!(!actual.functions.is_empty());
        assert!(!actual.probe_shapes.is_empty());
        assert_eq!(actual, reference, "complete FileFacts changed for {path}");
    }
    Ok(())
}

#[test]
fn probe_walk_full_facts_parser_refusal_parity() {
    for text in ["fn broken( {", "fn valid() {}\nfn broken() {"] {
        let actual = summarize_file_with_parser(Path::new("bad.rs"), text);
        let reference =
            summarize_file_with_probe_shapes(Path::new("bad.rs"), text, reference_probe_shapes);
        assert!(actual.is_err());
        assert_eq!(actual, reference);
    }
}

#[test]
fn probe_walk_full_facts_bodyless_methods_and_empty_bodies() -> Result<(), String> {
    let text = r#"
trait Service {
    fn required(&self, value: i32) -> Result<i32, String>;
    fn provided(&self, value: i32) -> i32 { if value > 0 { value } else { 0 } }
}
impl Service for State {
    fn required(&self, value: i32) -> Result<i32, String> { Ok(value) }
}
fn empty() {}
"#;
    let facts = equivalent_file_facts(text)?;
    assert_eq!(facts.functions.len(), 4);
    assert!(
        facts
            .probe_shapes
            .iter()
            .any(|s| s.kind == ProbeShapeKind::Predicate)
    );
    Ok(())
}

#[test]
fn probe_walk_full_facts_equal_sort_keys_keep_first_span() -> Result<(), String> {
    let text = "fn repeated() { notify(); notify(); }";
    let facts = equivalent_file_facts(text)?;
    let calls: Vec<_> = facts
        .probe_shapes
        .iter()
        .filter(|s| s.kind == ProbeShapeKind::CallDeletion && s.text == "notify()")
        .collect();
    assert_eq!(calls.len(), 1);
    let start = text.find("notify()").ok_or("missing literal call")?;
    assert_eq!(calls[0].start_byte(), start);
    assert_eq!(calls[0].end_byte(), start + "notify()".len());
    assert!(!calls[0].value_consumed);
    Ok(())
}

// #15459: a unit owner's tail block of `;`-terminated statements is not a
// returned value; a value-ending tail block or a typed owner keeps it.
#[test]
fn probe_walk_unit_tail_statement_block_has_no_return_value() -> Result<(), String> {
    let text = r#"
fn unit_unsafe(buf: &mut [u8], p: *const u8) {
    unsafe {
        buf[0].write(*p);
        buf[1].write(*p);
    }
}
fn unit_plain(buf: &mut Vec<u8>) {
    {
        buf.push(1);
        buf.push(2);
    }
}
async fn unit_async_labelled(buf: &mut Vec<u8>) {
    'done: {
        buf.push(3);
        break 'done;
    }
}
fn value_unsafe(p: *const u8) -> u8 {
    unsafe { *p }
}
fn typed_owner(buf: &mut Vec<u8>) -> () {
    {
        buf.push(1);
    }
}
"#;
    let facts = equivalent_file_facts(text)?;
    let returned: Vec<&str> = facts
        .probe_shapes
        .iter()
        .filter(|shape| shape.kind == ProbeShapeKind::ReturnValue)
        .map(|shape| shape.text.as_str())
        .collect();
    assert_eq!(returned.len(), 2, "{returned:?}");
    assert!(returned.iter().any(|t| t.contains("*p")), "{returned:?}");
    assert!(
        returned.iter().any(|t| t.contains("buf.push(1)")),
        "{returned:?}"
    );
    assert!(
        !returned.iter().any(|t| t.contains("buf[0].write")),
        "{returned:?}"
    );
    assert!(
        !returned.iter().any(|t| t.contains("buf.push(2)")),
        "{returned:?}"
    );
    assert!(
        !returned.iter().any(|t| t.contains("buf.push(3)")),
        "{returned:?}"
    );
    let statement_kinds: Vec<ProbeShapeKind> = facts
        .probe_shapes
        .iter()
        .filter(|shape| shape.text.as_str().contains("buf[0].write"))
        .map(|shape| shape.kind)
        .collect();
    assert!(
        statement_kinds.iter().any(|kind| matches!(
            kind,
            ProbeShapeKind::SideEffect | ProbeShapeKind::CallDeletion
        )),
        "statements keep their own probes: {statement_kinds:?}"
    );
    Ok(())
}
