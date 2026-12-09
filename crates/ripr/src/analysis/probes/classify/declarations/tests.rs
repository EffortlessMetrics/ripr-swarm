#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::probes"))]
use super::*;
use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
use std::path::Path;

const SOURCE: &str = "struct Path;\nfn project(\n    out: &Path,\n) {}\n";

fn declaration_facts(source: &str) -> Result<FileData, String> {
    let facts = RaRustSyntaxAdapter.summarize_file(Path::new("src/lib.rs"), source)?;
    Ok(FileData {
        path: facts.path,
        returns: facts.returns,
        literals: facts.literals,
        probe_shapes: facts.probe_shapes,
        used_lexical_fallback: facts.used_lexical_fallback,
        module_declarations: facts.module_declarations,
        unresolved_property_macros: facts.unresolved_property_macros,
        verus_guard_facts: facts.verus_guard_facts,
        role_provenance: facts.role_provenance,
        source: facts.source,
        item_scopes: facts.item_scopes,
        macro_candidates: facts.macro_candidates,
        external_docs: facts.external_docs,
        constant_syntax: facts.constant_syntax,
    })
}

/// #13983: parameters of a `fn` written directly in a macro call are type
/// declarations; fn pointers, calls and non-type values are not.
#[test]
fn macro_wrapped_fn_parameter_is_a_declaration_but_a_call_argument_is_not() -> Result<(), String> {
    let source = "feature! {\n    pub fn mul3<T: Copy>(\n        a: u32,\n        cb: fn(u8) -> u8,\n        d: u32 = 1,\n    ) -> u32 {\n        a\n    }\n}\nwrap! {\n    make(\n        a: u32,\n    )\n    type F = fn(\n        b: u32,\n    );\n}\n";
    let facts = declaration_facts(source)?;
    for (line, text) in [(3, "a: u32,"), (4, "cb: fn(u8) -> u8,")] {
        let shape = declaration_shape(&facts, line, text)
            .ok_or_else(|| format!("macro fn parameter not a declaration: {text}"))?;
        assert_eq!(shape.family, ProbeFamily::StaticUnknown);
    }
    for (line, text) in [(5, "d: u32 = 1,"), (12, "a: u32,"), (15, "b: u32,")] {
        assert!(
            declaration_shape(&facts, line, text).is_none(),
            "not a fn parameter list: {text}"
        );
    }
    Ok(())
}

/// #13983 remainder: the generic list may hold `Item = u8` and
/// `Fn() -> u8`, and the fn may sit in a macro-wrapped `impl`/`trait`
/// body or a nested item macro. Anything that is not an item position
/// (a fn body, a macro arm, a call, a struct literal) keeps its probe.
#[test]
fn macro_fn_parameter_reads_through_generic_bounds_and_item_containers() -> Result<(), String> {
    let decl = |source: &str, line: usize, text: &str| -> Result<bool, String> {
        Ok(declaration_shape(&declaration_facts(source)?, line, text).is_some())
    };
    for header in [
        "fn f<I: Iterator<Item = u8>>(",
        "fn f<F: Fn() -> u8>(",
        "fn f<'a, F: FnMut(&'a str) -> Option<Vec<u8>>, const N: usize>(",
        "pub(crate) async unsafe fn f<T: Into<Box<dyn Fn() -> u8>>>(",
        "fn f<const N: usize, T: Arr<{ N }>>(",
    ] {
        let source = format!("feature! {{\n    {header}\n        a: T,\n    ) {{}}\n}}\n");
        assert!(decl(&source, 3, "a: T,")?, "generic header: {header}");
    }
    for (open, close) in [
        ("impl Foo {", "}"),
        (
            "impl<F: Fn() -> u8, I: Iterator<Item = u8>> Tr<I> for Foo<F> where F: Send, {",
            "}",
        ),
        ("pub unsafe trait Tr: Sized {", "}"),
        ("pub(crate) mod inner {", "}"),
        ("inner::cfg! {", "}"),
        ("cfg_a! { impl Foo {", "} }"),
    ] {
        let source = format!(
            "feature! {{\n    {open}\n        fn f(\n            &self,\n            a: u32,\n        ) {{}}\n    {close}\n}}\n"
        );
        assert!(decl(&source, 5, "a: u32,")?, "item container: {open}");
        assert!(!decl(&source, 4, "&self,")?, "receiver has no type: {open}");
    }
    // Not an item position, or not a balanced fn header: fail closed.
    for (open, close) in [
        ("fn outer() {", "}"),
        ("(x) => {", "}"),
        ("Foo {", "}"),
        ("let x = impl_like {", "};"),
        ("impl Foo { fn g() {} } wrap {", "}"),
        ("make(", ")"),
    ] {
        let source = format!(
            "feature! {{\n    {open}\n        fn f(\n            a: u32,\n        ) {{}}\n    {close}\n}}\n"
        );
        assert!(
            !decl(&source, 4, "a: u32,")?,
            "not an item position: {open}"
        );
    }
    for header in [
        "fn f<T(",
        "fn f<T -> (",
        "f<T: Fn() -> u8>(",
        "fn f<T> g(",
        "x => f>(",
        "fn f<T>; y > (",
    ] {
        let source = format!("feature! {{\n    {header}\n        a: T,\n    ) {{}}\n}}\n");
        assert!(!decl(&source, 3, "a: T,")?, "not a fn header: {header}");
    }
    Ok(())
}

#[test]
fn macro_wrapped_struct_field_is_a_declaration_but_a_construction_is_not() -> Result<(), String> {
    let source = "pin_project! {\n    pub struct Task<B> {\n        #[pin]\n        rx: Rx<B>,\n        buffered: Option<Cursor<Box<[u8]>>>,\n    }\n}\nfn make() {\n    wrap! {\n        Task {\n            buffered: None,\n        }\n    }\n}\n";
    let facts = declaration_facts(source)?;
    for (line, text) in [
        (4, "rx: Rx<B>,"),
        (5, "buffered: Option<Cursor<Box<[u8]>>>,"),
    ] {
        let shape = declaration_shape(&facts, line, text)
            .ok_or_else(|| format!("macro struct field not a declaration: {text}"))?;
        assert_eq!(shape.family, ProbeFamily::StaticUnknown);
        assert_eq!(shape.start_line, line);
    }
    assert!(
        declaration_shape(&facts, 11, "buffered: None,").is_none(),
        "a construction inside a macro keeps its probe"
    );
    let decl = |source: &str, line: usize, text: &str| -> Result<bool, String> {
        Ok(declaration_shape(&declaration_facts(source)?, line, text).is_some())
    };
    // Type syntax stays a declaration: fn pointers, Fn bounds, tuples, paths.
    for body in [
        "cb: fn(u8) -> u8,",
        "boxed: Option<Box<dyn Fn(u8) + Send>>,",
        "pair: (u8, Foo),",
        "buf: [u8; 4],",
        "buf: [u8; N],",
        "r: &'a str,",
        "b: Box<dyn Fn(u8) -> u8>,",
        "pub(crate) v: Vec<u8>,",
        "c: [A; N],",
        "m: HashMap<K, V>,",
        "p: *const u8,",
        "s: [T],",
        "s: [T; N],",
        "s: [T; 4],",
        "s: [Foo<A, B>],",
        "s: [fn(u8) -> u8],",
        "u: (),",
        "g: Foo<>,",
        "h: fn(),",
        "s: [(u8, u8)],",
        "h: Box<dyn for<'a> Fn(&'a u8)>,",
        "q: &&'a str,",
        "pub(super) x: u8,",
        "pub(self) z: u8,",
    ] {
        let source = format!("m! {{\n    struct S {{\n        {body}\n    }}\n}}\n");
        assert!(
            decl(&source, 3, body)?,
            "type syntax must be a declaration: {body}"
        );
    }
    // Anything that could execute stays a lexical field_construction.
    for body in [
        "buf: [u8; cap()],",
        "buf: [u8; N + 1],",
        "inner: Wrap!(u8),",
        "value: compute(),",
        "value: Foo::<u8>(),",
        "value: Foo { a: 1 },",
        "value: [compute(); 3],",
        "b: u8, c: u8,",
        "a: u8 = 3,",
        "a: u8; b",
        "f: pub_fn(x),",
        "f: [A, B],",
        "f: [],",
        "f: [;3],",
        "f: [;],",
        "f: [T;],",
        "f: <>,",
        "f: [A, B; 3],",
        "f: a * b,",
        "f: a - b,",
        "f: a & b,",
        "f: |x| x,",
        "f: BASE + 1,",
        "f: a | b,",
        "f: 17,",
        "f: \"s\",",
        "f: true,",
        "f: 1.5,",
        "f: 'a',",
        "f: a.b,",
        "f: x as u8,",
        "f: -1,",
        "f: 1..2,",
        "f: a?,",
        "f: a && b,",
        "f: a < b,",
        "f: (1, 2),",
        "f: [1, 2],",
        "f: [0u8; 3],",
    ] {
        let source = format!("m! {{\n    struct S {{\n        {body}\n    }}\n}}\n");
        assert!(
            !decl(&source, 3, body)?,
            "expression-bearing field keeps its probe: {body}"
        );
    }
    // The header search stops at every non-struct owner and identifier.
    for (header, why) in [
        ("fn go()", "fn body"),
        ("impl K", "impl body"),
        ("enum E", "enum body"),
        ("trait T", "trait body"),
        ("let x =", "assignment"),
        ("x =>", "match arm"),
        ("let y = 1; Foo", "after a statement"),
        ("my_struct", "identifier ending in struct"),
        ("struct S(u8), T", "tuple struct then literal"),
        ("struct S { z: u8 } T", "closed struct then literal"),
    ] {
        let source = format!("m! {{\n    {header} {{\n        a: u8,\n    }}\n}}\n");
        assert!(
            !decl(&source, 3, "a: u8,")?,
            "{why}: `{header}` must not own a declaration"
        );
    }
    // A long generic header is searched to the tree boundary, not capped.
    let generics = (0..40)
        .map(|i| format!("A{i}: Clone"))
        .collect::<Vec<_>>()
        .join(", ");
    let source = format!("m! {{\n    pub struct S<{generics}> {{\n        a: u8,\n    }}\n}}\n");
    assert!(
        decl(&source, 3, "a: u8,")?,
        "long struct header must still be found"
    );
    Ok(())
}

#[test]
fn bound_fallback_rejects_const_expression_and_macro_authority() -> Result<(), String> {
    for text in ["T: Trait<{ construct() }>,", "T: Trait<types!()>,"] {
        let source = format!("fn f<T>()\nwhere\n    {text}\n{{}}\n");
        let facts = declaration_facts(&source)?;
        assert!(
            declaration_shape(&facts, 3, text).is_none(),
            "expression or macro acquired declaration authority: {text}"
        );
    }
    Ok(())
}

#[test]
fn parameter_shape_preserves_exact_coordinates_and_unknown_family() -> Result<(), String> {
    for source in [SOURCE.to_string(), SOURCE.replace('\n', "\r\n")] {
        let facts = declaration_facts(&source)?;
        let shape = declaration_shape(&facts, 3, "    out: &Path,")
            .ok_or_else(|| "missing parser-confirmed parameter".to_string())?;
        assert_eq!(shape.family, ProbeFamily::StaticUnknown);
        assert_eq!(shape.start_line, 3);
        assert_eq!(Some(shape.start_byte), source.find("out: &Path,"));
        assert_eq!(shape.text, "out: &Path,");
        assert!(!shape.standalone_call);
        assert!(shape.unsafe_boundary.is_none());
    }
    Ok(())
}

#[test]
fn parameter_shape_requires_current_parser_owned_source() -> Result<(), String> {
    let mut facts = declaration_facts(SOURCE)?;
    assert!(declaration_shape(&facts, 3, "out: &Other,").is_none());
    assert!(declaration_shape(&facts, 0, "out: &Path,").is_none());
    assert!(declaration_shape(&facts, 30, "out: &Path,").is_none());
    facts.used_lexical_fallback = true;
    assert!(declaration_shape(&facts, 3, "out: &Path,").is_none());
    facts.used_lexical_fallback = false;
    facts.source = "struct Path;\nfn project(\n    out: &Path,\n".into();
    assert!(declaration_shape(&facts, 3, "out: &Path,").is_none());
    facts.source = std::sync::Arc::from("");
    assert!(declaration_shape(&facts, 3, "out: &Path,").is_none());
    Ok(())
}

#[test]
fn parameter_shape_rejects_non_fn_context_and_shared_body() -> Result<(), String> {
    for (source, line, text) in [
        (
            "struct Path;\nstruct Wrap<'a> { out: &'a Path }\nfn p() -> Wrap<'static> {\n    Wrap {\n        out: &Path,\n    }\n}\n",
            5,
            "out: &Path,",
        ),
        (
            "struct Path;\ntype Handler = fn(\n    out: &Path,\n);\n",
            3,
            "out: &Path,",
        ),
        (
            "struct Path;\nfn project(\n    out: &Path,) -> i32 { 7 }\n",
            3,
            "out: &Path,) -> i32 { 7 }",
        ),
        (
            "struct Path;\nfn project() { let callback = |\n    out: &Path,\n| 7; }\n",
            3,
            "out: &Path,",
        ),
        (
            "struct Path;\nfn project(\n    out: &Path, /* note */) -> i32 { 7 }\n",
            3,
            "out: &Path, /* note */) -> i32 { 7 }",
        ),
        (
            "struct Path;\nfn project(\n    out: &Path, /* note */ other: &Path,\n) {}\n",
            3,
            "out: &Path, /* note */ other: &Path,",
        ),
    ] {
        let facts = declaration_facts(source)?;
        assert!(
            declaration_shape(&facts, line, text).is_none(),
            "non-parameter or shared line was reclassified: {source}"
        );
    }
    Ok(())
}

#[test]
fn parameter_comment_trivia_preserves_text_and_byte_coordinates() -> Result<(), String> {
    for suffix in [
        ", // output: never executable",
        ", /* output */",
        ", /* outer /* nested */ note */ // tail",
        " /* no comma on last parameter */",
    ] {
        for newline in ["\n", "\r\n"] {
            let text = format!("out: &Path{suffix}");
            let source = format!("// λ\nstruct Path;\nfn project(\n    {text}\n) {{}}\n")
                .replace('\n', newline);
            let facts = declaration_facts(&source)?;
            let shape = declaration_shape(&facts, 4, &text)
                .ok_or_else(|| format!("commented parameter was lost: {text}"))?;
            assert_eq!(shape.family, ProbeFamily::StaticUnknown);
            assert_eq!(shape.start_line, 4);
            assert_eq!(Some(shape.start_byte), source.find("out: &Path"));
            assert_eq!(shape.text, text);
            assert!(shape.unsafe_boundary.is_none());
        }
    }
    Ok(())
}

#[test]
fn record_fields_preserve_trivia_visibility_and_byte_identity() -> Result<(), String> {
    for text in [
        "value: Marker,",
        "pub value: Marker, // field",
        "pub(crate) value: Marker, /* outer /* nested */ tail */",
        "value: Marker /* final field */",
    ] {
        for newline in ["\n", "\r\n"] {
            let source = format!("// λ\nstruct Marker;\nstruct Packet {{\n    {text}\n}}\n")
                .replace('\n', newline);
            let facts = declaration_facts(&source)?;
            let shape = declaration_shape(&facts, 4, text)
                .ok_or_else(|| format!("record declaration was not retained: {text}"))?;
            assert_eq!(shape.family, ProbeFamily::StaticUnknown);
            assert_eq!(shape.text, text);
            assert_eq!(shape.start_line, 4);
            assert_eq!(Some(shape.start_byte), source.find(text));
            assert!(!shape.standalone_call);
            assert!(shape.unsafe_boundary.is_none());
        }
    }
    Ok(())
}

#[test]
fn record_field_fallback_requires_current_valid_source() -> Result<(), String> {
    let source = "struct Packet {\n    value: u8,\n}\n";
    let mut facts = declaration_facts(source)?;
    assert!(declaration_shape(&facts, 2, "value: u8,").is_some());
    assert!(declaration_shape(&facts, 2, "value: u16,").is_none());
    assert!(declaration_shape(&facts, 0, "value: u8,").is_none());
    assert!(declaration_shape(&facts, 99, "value: u8,").is_none());
    facts.used_lexical_fallback = true;
    assert!(declaration_shape(&facts, 2, "value: u8,").is_none());
    facts.used_lexical_fallback = false;
    facts.source = "struct Packet {\n    value: u8,\n".into();
    assert!(declaration_shape(&facts, 2, "value: u8,").is_none());
    facts.source = std::sync::Arc::from("");
    assert!(declaration_shape(&facts, 2, "value: u8,").is_none());
    Ok(())
}

#[test]
fn record_field_fallback_rejects_shared_or_unsupported_contexts() -> Result<(), String> {
    for (source, line, text) in [
        (
            "struct Packet {\n    first: u8, /* separator */ second: u8,\n}\n",
            2,
            "first: u8, /* separator */ second: u8,",
        ),
        (
            "struct Packet { value: u8 } fn make() -> Packet { Packet { value: 7 } }\n",
            1,
            "struct Packet { value: u8 } fn make() -> Packet { Packet { value: 7 } }",
        ),
        ("union Packet {\n    value: u8,\n}\n", 2, "value: u8,"),
        (
            "const fn width() -> usize { 4 }\nstruct Packet {\n    value: [u8; width()],\n}\n",
            3,
            "value: [u8; width()],",
        ),
        (
            "struct Packet {\n    value: field_type!(),\n}\n",
            2,
            "value: field_type!(),",
        ),
    ] {
        let facts = declaration_facts(source)?;
        assert!(
            declaration_shape(&facts, line, text).is_none(),
            "shared or unsupported field context was admitted: {text}"
        );
    }
    Ok(())
}

/// #8999: enum variant fields (multi-line and one-line variants) are
/// type declarations with exact coordinates, LF and CRLF.
#[test]
fn enum_variant_fields_preserve_trivia_and_byte_identity() -> Result<(), String> {
    for (text, line) in [
        ("value: u8,", 5),
        ("pub_ok: Marker, // field", 5),
        ("Short { offset: usize },", 7),
    ] {
        for newline in ["\n", "\r\n"] {
            let source = format!(
                "// λ\nstruct Marker;\nenum Packet {{\n    Data {{\n    {}\n    }},\n    {}\n}}\n",
                if line == 5 { text } else { "value: u8," },
                if line == 7 { text } else { "Plain," },
            )
            .replace('\n', newline);
            let facts = declaration_facts(&source)?;
            let shape = declaration_shape(&facts, line, text)
                .ok_or_else(|| format!("variant declaration was not retained: {text}"))?;
            assert_eq!(shape.family, ProbeFamily::StaticUnknown);
            assert_eq!(shape.text, text);
            assert_eq!(shape.start_line, line);
            assert_eq!(Some(shape.start_byte), source.find(text));
            assert!(!shape.standalone_call);
            assert!(shape.unsafe_boundary.is_none());
        }
    }
    Ok(())
}

/// #8999 negatives: executable or shared syntax keeps its real probes.
#[test]
fn enum_variant_declaration_authority_rejects_expressions_and_shared_lines() -> Result<(), String> {
    for (source, line, text) in [
        // Expression inside the field type.
        (
            "const N: usize = 1;\nenum E {\n    A { x: [u8; N + 1] },\n}\n",
            3,
            "A { x: [u8; N + 1] },",
        ),
        (
            "const N: usize = 1;\nenum E {\n    A {\n        x: [u8; N + 1],\n    },\n}\n",
            4,
            "x: [u8; N + 1],",
        ),
        // Declaration shares its line with a constructing body.
        (
            "enum E { A { x: u8 } } fn f() -> E { E::A { x: 7 } }\n",
            1,
            "enum E { A { x: u8 } } fn f() -> E { E::A { x: 7 } }",
        ),
        // The constructing body itself is never a declaration.
        (
            "enum E { A { x: u8 } }\nfn f() -> E {\n    E::A {\n        x: 7,\n    }\n}\n",
            4,
            "x: 7,",
        ),
        // Tuple variants carry no named field.
        ("enum E {\n    A(u8, u8),\n}\n", 2, "A(u8, u8),"),
        // A discriminant is expression syntax on the variant.
        ("enum E {\n    A { x: u8 } = 1,\n}\n", 2, "A { x: u8 } = 1,"),
        // A macro-typed field is macro syntax.
        (
            "macro_rules! m { () => { u8 } }\nenum E {\n    A { x: m!() },\n}\n",
            3,
            "A { x: m!() },",
        ),
        // An attribute carrying an expression is not plain declaration text.
        (
            "enum E {\n    #[doc = concat!(\"a\", \"b\")] A { x: u8 },\n}\n",
            2,
            "#[doc = concat!(\"a\", \"b\")] A { x: u8 },",
        ),
    ] {
        let facts = declaration_facts(source)?;
        assert!(
            declaration_shape(&facts, line, text).is_none(),
            "admitted as a variant declaration: {text}"
        );
    }
    Ok(())
}

fn removed(line: usize, text: &str) -> crate::analysis::diff::ChangedLine {
    crate::analysis::diff::ChangedLine {
        line,
        new_side_line: line,
        text: text.into(),
    }
}

#[test]
fn removed_field_declarations_need_exact_old_line_and_one_owner() {
    let struct_src = "struct P {\n    offset: usize,\n    a: u8, b: u8,\n}\n";
    let enum_src = "enum E {\n    A {\n        x: u8,\n    },\n    B { y: u8 },\n}\n";
    for newline in ["\n", "\r\n"] {
        let struct_src = struct_src.replace('\n', newline);
        let enum_src = enum_src.replace('\n', newline);
        let lines = [removed(2, "offset: usize,"), removed(3, "a: u8, b: u8,")];
        assert_eq!(field_declaration_lines(&struct_src, &lines), [true, false]);
        // The variant's opening line is not read as a construction, so
        // it never takes the old-source disposition.
        let lines = [
            removed(2, "A {"),
            removed(3, "x: u8,"),
            removed(5, "B { y: u8 },"),
        ];
        assert_eq!(
            field_declaration_lines(&enum_src, &lines),
            [false, true, true]
        );
    }
    // A candidate-side line that is not this old line, or one outside the
    // file, never borrows old-source authority.
    let lines = [removed(2, "other: usize,"), removed(0, "offset: usize,")];
    assert_eq!(field_declaration_lines(struct_src, &lines), [false, false]);
    let lines = [removed(99, "offset: usize,")];
    assert_eq!(field_declaration_lines(struct_src, &lines), [false]);
    // An unparsable old source refuses everything.
    let lines = [removed(2, "offset: usize,")];
    assert_eq!(
        field_declaration_lines("struct P {\n    offset: usize,\n", &lines),
        [false]
    );
}

#[test]
fn removed_field_declarations_reject_expressions_bodies_and_macros() {
    for (source, line, text) in [
        (
            "fn f() -> P {\n    P { offset: 1 }\n}\n",
            2,
            "P { offset: 1 }",
        ),
        (
            "#[repr(u8)]\nenum E {\n    A { x: u8 } = 3,\n}\n",
            3,
            "A { x: u8 } = 3,",
        ),
        (
            "macro_rules! m { () => { u8 } }\nstruct S {\n    x: m!(),\n}\n",
            3,
            "x: m!(),",
        ),
        ("union U {\n    x: u8,\n}\n", 2, "x: u8,"),
        ("fn f(\n    out: &P,\n) {}\n", 2, "out: &P,"),
    ] {
        let lines = [removed(line, text)];
        assert_eq!(
            field_declaration_lines(source, &lines),
            [false],
            "admitted removed field declaration: {text}"
        );
    }
}

/// The per-line verdicts are independent of how many lines are asked at
/// once, so the shared token and declaration indexes change cost only.
#[test]
fn type_bound_lines_verdicts_do_not_depend_on_the_batch() {
    let unit =
        "struct S<T: Clone> {\n    x: T,\n}\nfn f<U>(u: U) where U: Clone {\n    let a = 1;\n}\n";
    let source = unit.repeat(40);
    let lines: Vec<_> = source
        .lines()
        .enumerate()
        .map(|(index, text)| removed(index + 1, text))
        .collect();
    let batch = type_bound_lines(&source, &lines);
    assert_eq!(batch.len(), lines.len());
    assert!(batch.iter().any(|flag| *flag), "no bound line recognized");
    assert!(batch.iter().any(|flag| !*flag), "every line recognized");
    for (line, expected) in lines.iter().zip(&batch) {
        let alone = type_bound_lines(&source, std::slice::from_ref(line));
        assert_eq!(alone, [*expected], "line {}: {}", line.line, line.text);
    }
}

// Retain the previous simple implementation as an independent equivalence oracle.
pub(super) fn legacy_type_bound_lines(
    source: &str,
    lines: &[crate::analysis::diff::ChangedLine],
) -> Vec<bool> {
    let Some(parse) = parse_clean_source_file(source) else {
        return vec![false; lines.len()];
    };
    let root = parse.tree();
    // Walk the tree once: each qualifying node re-walks its own subtree, so
    // doing it per changed line made a whole-file change (an unsaved buffer)
    // quadratic.
    let tokens = LineTokens::new(root.syntax());
    let declarations = root
        .syntax()
        .descendants()
        .filter(supported_bound_declaration)
        .map(|node| {
            let range = node.text_range();
            u32::from(range.start()) as usize..u32::from(range.end()) as usize
        })
        .collect::<Vec<_>>();
    lines
        .iter()
        .map(|line| {
            let Some(range) = source_line_byte_range(source, line.line) else {
                return false;
            };
            if source.get(range.clone()).map(str::trim) != Some(line.text.trim()) {
                return false;
            }
            let Some(span) = tokens.declaration_span(range) else {
                return false;
            };
            declarations
                .iter()
                .any(|node| node.start <= span.start && span.end <= node.end)
        })
        .collect()
}

#[test]
fn prepared_type_bound_line_ranges_match_original() -> Result<(), String> {
    for source in ["", "\n", "// α\r\n// β\n", "// no final LF", "\r\n\r\n"] {
        let prepared = TypeBoundLines::new(source);
        let syntax = prepared.syntax.ok_or("comment-only source must parse")?;
        for line in (0..=source.lines().count() + 3).chain([usize::MAX]) {
            assert_eq!(
                syntax.line_range(source.len(), line),
                source_line_byte_range(source, line),
                "source {source:?}, line {line}"
            );
        }
    }
    Ok(())
}

#[test]
fn prepared_type_bound_verdicts_match_original_coordinates_and_refusals() {
    let unit = "struct S<T: Clone>;\nfn f<T: Clone>(v: T) -> T { v }\nstruct P<T> where T: Clone {\n    value: T,\n}\ntype Runtime = [u8; { 2 }];\ntype Macro = m!();\nconst TEXT: &str = \"one\ntwo\";\n// λ\n";
    let source = unit.repeat(70);
    for source in [
        source.clone(),
        source.replace('\n', "\r\n"),
        "fn broken {".to_string(),
        String::new(),
    ] {
        let mut lines: Vec<_> = source
            .lines()
            .enumerate()
            .map(|(i, text)| crate::analysis::diff::ChangedLine {
                line: i + 1,
                new_side_line: usize::MAX,
                text: text.to_string(),
            })
            .collect();
        // Out-of-order requests and duplicates must be independent, and an
        // exact-text mismatch must not borrow a declaration from the source.
        lines.reverse();
        lines.extend(lines.clone());
        for line in [0, 1, usize::MAX] {
            lines.push(crate::analysis::diff::ChangedLine {
                line,
                new_side_line: 1,
                text: "different text".to_string(),
            });
        }
        let expected = legacy_type_bound_lines(&source, &lines);
        let prepared = TypeBoundLines::new(&source);
        assert_eq!(prepared.verdicts(&lines), expected);
        let chunks: Vec<_> = lines
            .chunks(256)
            .flat_map(|chunk| prepared.verdicts(chunk))
            .collect();
        assert_eq!(chunks, expected);
    }
}
