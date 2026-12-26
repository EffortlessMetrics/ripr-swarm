#![cfg(not(ripr_lib_test_skip = "analysis::probes"))]
use super::super::super::rust_index::{FileFacts, ProbeShapeFact, ProbeShapeKind, RustIndex};
use super::*;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// #15274: one changed arm of an inline tail `if` is found with its old
/// text; a condition-only edit, two changed arms, swapped arms, an `else if`
/// and a unit function are not arm edits.
#[test]
fn an_inline_tail_if_arm_edit_needs_exactly_one_changed_value_arm() -> Result<(), String> {
    let source = |line: &str| format!("pub fn f(x: i32) -> Option<i32> {{\n    {line}\n}}\n");
    let new = "if x % 2 == 0 { None } else { Some(0) }";
    let found = inline_tail_if_arm_edit(
        &source(new),
        2,
        "if x % 2 == 0 { Some(x) } else { Some(0) }",
    );
    let edit = found.ok_or("the one-arm edit was not found")?;
    let [arm] = edit.changed_arms.as_slice() else {
        return Err(format!(
            "expected one changed arm, got {}",
            edit.changed_arms.len()
        ));
    };
    assert_eq!(arm.removed, "Some(x)");
    assert_eq!(source(new).get(arm.range.clone()), Some("None"));
    if edit.condition_changed {
        return Err("value-only edit reported a changed condition".into());
    }
    let simultaneous = inline_tail_if_arm_edit(
        &source("if x > 5 { None } else { Some(0) }"),
        2,
        "if x > 2 { Some(x) } else { Some(0) }",
    )
    .ok_or("the simultaneous condition-and-arm edit was not found")?;
    if !simultaneous.condition_changed || simultaneous.changed_arms.len() != 1 {
        return Err("simultaneous edit must include the condition and one arm".into());
    }
    // Indented removed text pairs too.
    assert!(
        inline_tail_if_arm_edit(
            &source(new),
            2,
            "    if x % 2 == 0 { Some(x) } else { Some(0) }"
        )
        .is_some()
    );
    for removed in [
        "if changed!(x) { Some(x) } else { Some(0) }",
        "if x % 2 != 0 { None } else { Some(0) }",
        "if x % 2 == 0 { Some(x) } else { Some(1) }",
        "if x % 2 == 0 { Some(0) } else { None }",
        // An early return the edit removed is old behavior the arm
        // text cannot carry.
        "if x == 4 { return None; } if x % 2 == 0 { Some(x) } else { Some(0) }",
        new,
    ] {
        assert!(
            inline_tail_if_arm_edit(&source(new), 2, removed).is_none(),
            "{removed}"
        );
    }
    let chained = "if x == 0 { None } else if x == 1 { Some(1) } else { Some(0) }";
    assert!(
        inline_tail_if_arm_edit(
            &source(chained),
            2,
            "if x == 0 { Some(x) } else if x == 1 { Some(1) } else { Some(0) }"
        )
        .is_none()
    );
    // A comparison anywhere in either side's arm stays a predicate.
    let wrapped = |line: &str| format!("pub fn h(x: i32) -> Option<bool> {{\n    {line}\n}}\n");
    assert!(
        inline_tail_if_arm_edit(
            &wrapped("if x % 2 == 0 { Some(x >= 10) } else { None }"),
            2,
            "if x % 2 == 0 { Some(x > 10) } else { None }"
        )
        .is_none()
    );
    assert!(
        inline_tail_if_arm_edit(
            &wrapped("if x % 2 == 0 { Some(true) } else { None }"),
            2,
            "if x % 2 == 0 { Some(x > 10) } else { None }"
        )
        .is_none()
    );
    // A loop nested in the old arm may never produce its value.
    assert!(
        inline_tail_if_arm_edit(
            &source("if x % 2 == 0 { Some(2) } else { Some(0) }"),
            2,
            "if x % 2 == 0 { Some(loop {}) } else { Some(0) }"
        )
        .is_none()
    );
    // The innermost function owns the line: a nested function's tail
    // `if` is found without reading the outer function's tail.
    let nested = "pub fn outer(x: i32) -> i32 {\n    fn inner(x: i32) -> i32 {\n        if x > 0 { 3 } else { 2 }\n    }\n    inner(x)\n}\n";
    assert!(inline_tail_if_arm_edit(nested, 3, "if x > 0 { 1 } else { 2 }").is_some());
    // A trailing comment on both lines still pairs.
    assert!(
        inline_tail_if_arm_edit(
            &source("if x % 2 == 0 { None } else { Some(0) } // even"),
            2,
            "if x % 2 == 0 { Some(x) } else { Some(0) } // even"
        )
        .is_some()
    );
    // The `if` must be alone on its line, nested control flow and any
    // macro in the `if` refuse.
    for (new_line, old_line) in [
        (
            "let _ = x; if x % 2 == 0 { None } else { Some(0) }",
            "let _ = x; if x % 2 == 0 { Some(x) } else { Some(0) }",
        ),
        (
            "if x % 2 == 0 { Some(2) } else { Some(0) }",
            "if x % 2 == 0 { Some(x.checked_add(1)?) } else { Some(0) }",
        ),
        (
            "if x % 2 == 0 { Some(2) } else { Some(column!() as i32) }",
            "if x % 2 == 0 { Some(1000) } else { Some(column!() as i32) }",
        ),
    ] {
        assert!(
            inline_tail_if_arm_edit(&source(new_line), 2, old_line).is_none(),
            "{old_line}"
        );
    }
    let signature_line =
        "pub fn s(x: i32) -> Option<i32> { if x % 2 == 0 { None } else { Some(0) } }\n";
    let old = "pub fn s(x: i32) -> Option<i32> { if x % 2 == 0 { Some(x) } else { Some(0) } }";
    let compact = inline_tail_if_arm_edit(signature_line, 1, old)
        .ok_or("missing the arm in a whole single-line owner")?;
    if compact.changed_arms.len() != 1 || compact.condition_changed {
        return Err("a value-only compact owner must produce just its changed arm".into());
    }
    for other in [
        old.replace("i32) ->", "i64) ->"),
        old.replace("{ if", "{ let _ = x; if"),
    ] {
        if inline_tail_if_arm_edit(signature_line, 1, &other).is_some() {
            return Err(format!(
                "credited a line with a second change outside the tail: {other}"
            ));
        }
    }
    let unit = "pub fn g(x: i32) {\n    if x == 0 { a() } else { b() }\n}\n";
    assert!(inline_tail_if_arm_edit(unit, 2, "if x == 0 { c() } else { b() }").is_none());
    Ok(())
}

fn numbered_lines(count: usize) -> Vec<crate::analysis::diff::ChangedLine> {
    (1..=count)
        .map(|line| crate::analysis::diff::ChangedLine {
            line,
            new_side_line: line,
            text: format!("let x{line} = {line};"),
        })
        .collect()
}

/// #11439: the verdict pass must stop examining lines once the run is
/// cancelled. Counting the lines the verdict closure is handed is
/// deterministic, unlike a wall-clock bound; the old single call over
/// every line would hand it all 1000.
#[test]
fn type_bound_verdicts_stop_after_cancellation() {
    use crate::analysis::cancellation::{AnalysisAbortKind, AnalysisCancellationToken};
    let lines = numbered_lines(1000);
    let token = AnalysisCancellationToken::new();

    // Control: an active token examines every line, in order, with the
    // same verdicts an unchunked call would give.
    let mut examined = 0usize;
    let all = crate::analysis::cancellation::with_token(&token, || {
        verdicts_in_cancellable_chunks(&lines, 100, |chunk| {
            examined += chunk.len();
            chunk.iter().map(|line| line.line % 2 == 0).collect()
        })
    });
    assert_eq!(examined, 1000);
    assert_eq!(all.len(), 1000);
    assert!(
        all.iter()
            .enumerate()
            .all(|(i, v)| *v == ((i + 1) % 2 == 0))
    );

    // Cancel after the third chunk: three chunks examined, no more, and
    // the result still has one entry per line.
    let mut chunks = 0usize;
    let mut examined = 0usize;
    let cancelled = crate::analysis::cancellation::with_token(&token, || {
        verdicts_in_cancellable_chunks(&lines, 100, |chunk| {
            chunks += 1;
            examined += chunk.len();
            if chunks == 3 {
                token.cancel(AnalysisAbortKind::Cancelled);
            }
            vec![true; chunk.len()]
        })
    });
    assert_eq!((chunks, examined), (3, 300));
    assert_eq!(cancelled.len(), 1000);
    assert!(cancelled[..300].iter().all(|v| *v));
    assert!(cancelled[300..].iter().all(|v| !*v));

    // The token is sticky: a run that starts cancelled examines nothing.
    let mut examined = 0usize;
    let none = crate::analysis::cancellation::with_token(&token, || {
        verdicts_in_cancellable_chunks(&lines, 100, |chunk| {
            examined += chunk.len();
            vec![true; chunk.len()]
        })
    });
    assert_eq!(examined, 0);
    assert_eq!(none.len(), 1000);
}

/// #8389: an `impl` header is not a behavior line, but a one-line `impl`,
/// a `fn` signature, an expression that merely contains the word and a
/// function `where` bound stay probed.
#[test]
fn impl_headers_are_item_headers_but_behavior_is_not() {
    for header in [
        "impl Tr for K {",
        "impl<T: Debug> Tr for K<T> where Self: Sized {",
        "impl Tr for K where Self: Sized",
        "impl Tr for K where Self: Sized { // fn go",
        "impl Tr for K where Self: Sized { // x;",
        "impl<T: Fn(u8)> Tr for K<T> where Self: Sized {",
        "impl\tTr for K where Self: Sized {",
        "unsafe\timpl Tr for K where [u8; 4]: Copy {",
        "unsafe impl Send for K {",
        "impl<T: Iterator<Item = u32>> Tr for K<T> {",
        // A rustfmt-wrapped header's first line opens no body yet.
        "impl<T: Debug> Tr for K<T>",
        "impl<Item, const N: usize> Drop",
        "unsafe impl<#[cfg_attr(feature = \"x\", may_dangle)] T> Drop",
        // #9170: type declaration headers with generic bounds.
        "enum Operator<P1, P2, Q: Ord + Copy> {",
        "pub(crate) struct Wrapper<T: Clone + Send> {",
        "pub struct Pair<A, B: Default> where A: Copy {",
        "unsafe trait Marker<T: Sized>: Send {",
        "union Bits<T: Copy> {",
        "pub struct Arr<T> where [u8; 4]: Copy {",
        "enum Op<T> where [([u8; 4], fn()); 3]: Copy {",
        "enum É<T: Copy> {",
        "struct Δ<T: Copy> {",
        "struct r#async<T: Copy> {",
        "struct Callback<T: Fn(fn (u8))> {",
        "struct Wrapper<T> where [u8; 4]: Copy, T: Fn() {",
    ] {
        assert!(is_item_header(header), "`{header}`");
        assert_eq!(
            super::super::lexical::classify_changed_line(header),
            vec![ProbeFamily::StaticUnknown],
            "`{header}` must not classify as a field"
        );
    }
    for behavior in [
        "impl K { fn go(&self) -> u32 { 1 } }",
        "fn go() -> impl Iterator<Item = u32> {",
        "implement(x);",
        "let impl_len = 3;",
        "where T: Debug,",
        "impl Tr for K where Self: Sized;",
        "impl_len += 1",
        "impl<T: Debug> Tr for K<T>; let x = 1",
        "impl Foo<[u8; width()]>",
        "impl Foo<{ width() }> for K",
        "impl Foo<m!()> for K",
        "impl<const N: usize> K { Foo { a: 1 } }",
        "impl K { const A: u32 = 1; }",
        "impl K where Self: Sized { const A: u32 = 1; }",
        "impl K where Self: Sized { Foo { a: 1 } }",
        "T: Debug + Clone,",
        // #9170: one-line bodies, constructions and lookalike words.
        "struct A { x: u8 }",
        "enum E { A = 1 }",
        "let enum_len: usize = 3;",
        "structure.field: Foo {",
        "traitor: Foo {",
        "pub fn enum_of<T: Clone>(t: T) -> T {",
        // Contextual keyword `union` and other non-declaration uses.
        "union = Bits {",
        "union |= Bits {",
        "union => Bits {",
        "union : Foo {",
        "union .map(|x| {",
        // Const-generic defaults and macros are expressions that can
        // call code: they keep their call probe.
        "struct Buffer<const N: usize = { capacity() }> {",
        "struct Buffer<T = [u8; cap()]> {",
        "struct Tagged<const N: usize = { len!() }> {",
        "struct S<T = m!()> {",
        "struct S<T = [[u8; cap()]; 2]> {",
        "struct = Foo {",
        "enum : Foo {",
    ] {
        assert!(!is_item_header(behavior), "`{behavior}`");
    }
}

#[test]
fn array_length_texts_follow_bracket_nesting() {
    fn lengths(text: &str) -> Vec<&str> {
        array_length_texts(text).collect()
    }
    assert_eq!(lengths("[u8; 4]"), [" 4"]);
    assert_eq!(lengths("[([u8; 4], fn()); 3]"), [" 4", " 3"]);
    assert_eq!(lengths("[[u8; cap()]; 2]"), [" cap()", " 2"]);
    assert!(lengths("[u8]").is_empty());
    assert!(lengths("f(a; b)").is_empty());
}

/// #9033: a visibility-qualified `mod name;` declaration has no behavior;
/// inline module bodies, trailing code, and every visibility-qualified
/// `use` (a retargeted re-export changes behavior) stay probed.
#[test]
fn visible_module_declarations_are_ignored_but_behavior_is_not() {
    for ignored in [
        "pub mod new;",
        "pub(crate) mod x;",
        "pub(in crate::a) mod y;",
        "pub ( super ) mod r#raw;",
        "mod new;",
    ] {
        assert!(should_ignore_changed_line(ignored), "`{ignored}`");
    }
    for kept in [
        "pub mod new { fn go() {} }",
        "pub mod new { pub fn go() { 1 } }",
        "pub mod new; fn go() {}",
        "pub fn mod_new() {}",
        "pub const MODE: u8 = 1;",
        "pub modx;",
        "pub mod ;",
        "pub(crate) mod",
        "pub( mod x;",
        "pub(crate) static X: u8 = 1;",
        "pub(crate) use a::b;",
        "pub(crate) use fast::selected;",
        "pub(in crate::a) use slow::selected;",
    ] {
        assert!(!is_visible_module_declaration(kept), "`{kept}`");
    }
    // `pub use` keeps its pre-existing ignore; the new helper must not
    // be what claims it.
    assert!(!is_visible_module_declaration("pub use a::b;"));
}

/// #14429: a one-line `type` item declares a type; its bound only looks
/// like a constructed field. Expressions in the type and trailing code
/// keep their ordinary families.
#[test]
fn type_items_read_as_declarations_not_fields() {
    use crate::analysis::probes::lexical::classify_changed_line;
    for declaration in [
        "type Eq: CmpEq;",
        "type Mask: MoveMask;",
        "type Item;",
        "type Eq = __m128i;",
        "pub type Map<K> = BTreeMap<K, u8>;",
        "default type Output = Self;",
        "type Error: std::error::Error + Send + Sync + 'static;",
        "type F = fn(u8) -> u8;",
    ] {
        assert!(is_type_item_declaration(declaration), "`{declaration}`");
        assert_eq!(
            classify_changed_line(declaration),
            vec![ProbeFamily::StaticUnknown],
            "`{declaration}`"
        );
    }
    for kept in [
        "type Buf = [u8; cap()];",
        "pub(crate) type Buf = [u8; 4];",
        "type Packet<T: Clone> = [T; 4];",
        "type A = u8; f();",
        "type Out = { 1 };",
        "type M = mac!(u8);",
        "type Eq: CmpEq",
        "type = u8;",
        "type 1x = u8;",
        "typed: u8,",
        "type_: Kind,",
        "let ty = Type::new();",
    ] {
        assert!(!is_type_item_declaration(kept), "`{kept}`");
    }
}

/// #14429 producer level: a changed trait associated type yields no
/// field-construction probe, while a changed struct-literal field still
/// does (negative control).
#[test]
fn diff_producer_reads_associated_type_as_declaration() -> Result<(), String> {
    use crate::analysis::diff::{ChangedFile, ChangedLine};
    use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    let source = "pub trait Vector {\n    type Eq: CmpEq;\n}\npub struct S {\n    pub a: u8,\n}\npub fn make() -> S {\n    S {\n        a: 1,\n    }\n}\n";
    let path = PathBuf::from("src/lib.rs");
    let facts = RaRustSyntaxAdapter.summarize_file(&path, source)?;
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(path.clone(), facts)]),
        ..Default::default()
    });
    let families_for = |line: usize| {
        let text = source.lines().nth(line - 1).unwrap_or_default().to_string();
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![ChangedLine {
                line,
                new_side_line: line,
                text,
            }],
            removed_lines: Vec::new(),
        };
        super::super::diff::probes_for_file(std::path::Path::new("."), &changed, &index)
            .into_iter()
            .map(|probe| probe.family)
            .collect::<Vec<_>>()
    };
    let associated = families_for(2);
    assert!(
        !associated.contains(&ProbeFamily::FieldConstruction),
        "`type Eq: CmpEq;` must not read as a constructed field: {associated:?}"
    );
    let field = families_for(9);
    assert!(
        field.contains(&ProbeFamily::FieldConstruction),
        "the struct-literal field `a: 1,` must stay field_construction: {field:?}"
    );
    Ok(())
}

/// #14403: a private plain `extern crate name;` links a crate and has no
/// behavior; a re-export (`pub extern crate x;`), a renaming
/// `extern crate a as b;` and any trailing code stay probed.
#[test]
fn plain_extern_crate_is_ignored_but_a_rename_is_not() {
    for ignored in [
        "extern crate alloc;",
        "extern  crate  std ;",
        "extern crate r#async;",
    ] {
        assert!(should_ignore_changed_line(ignored), "`{ignored}`");
    }
    for kept in [
        "pub extern crate core;",
        "pub(crate) extern crate serde_json;",
        "extern crate core as std;",
        "pub extern crate other as u32;",
        "extern crate self as my_crate;",
        "extern crate self;",
        "extern crate alloc; fn go() {}",
        "extern crate alloc",
        "extern crate;",
        "extern \"C\" fn go();",
        "externcrate alloc;",
        "extern cratex alloc;",
        "extern crate 1alloc;",
    ] {
        assert!(!should_ignore_changed_line(kept), "`{kept}`");
    }
}

/// Producer level: an added `extern crate alloc;` yields no probe, while a
/// renaming `extern crate core as std;` still yields one.
#[test]
fn diff_producer_ignores_plain_extern_crate_but_probes_a_rename() -> Result<(), String> {
    use crate::analysis::diff::{ChangedFile, ChangedLine};
    use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    let source = "extern crate alloc;\nextern crate core as std;\n";
    let path = PathBuf::from("src/lib.rs");
    let facts = RaRustSyntaxAdapter.summarize_file(&path, source)?;
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(path.clone(), facts)]),
        ..Default::default()
    });
    let probes_for = |line: usize| {
        let text = source.lines().nth(line - 1).unwrap_or_default().to_string();
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![ChangedLine {
                line,
                new_side_line: line,
                text,
            }],
            removed_lines: Vec::new(),
        };
        super::super::diff::probes_for_file(std::path::Path::new("."), &changed, &index)
    };
    assert!(
        probes_for(1).is_empty(),
        "`extern crate alloc;` must yield no probe"
    );
    assert!(
        !probes_for(2).is_empty(),
        "a renaming `extern crate core as std;` must still be probed"
    );
    Ok(())
}

/// Producer level: an added `pub mod new;` yields no probe, while a
/// retargeted `pub(crate) use` re-export still yields one.
#[test]
fn diff_producer_ignores_visible_mod_but_probes_retargeted_use() -> Result<(), String> {
    use crate::analysis::diff::{ChangedFile, ChangedLine};
    use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    let source = "pub mod new;\npub(crate) use slow::selected;\n";
    let path = PathBuf::from("src/lib.rs");
    let facts = RaRustSyntaxAdapter.summarize_file(&path, source)?;
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(path.clone(), facts)]),
        ..Default::default()
    });
    let probes_for = |line: usize| {
        let text = source.lines().nth(line - 1).unwrap_or_default().to_string();
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![ChangedLine {
                line,
                new_side_line: line,
                text,
            }],
            removed_lines: Vec::new(),
        };
        super::super::diff::probes_for_file(std::path::Path::new("."), &changed, &index)
    };
    assert!(
        probes_for(1).is_empty(),
        "`pub mod new;` must yield no probe"
    );
    assert!(
        !probes_for(2).is_empty(),
        "a retargeted `pub(crate) use` must still be probed"
    );
    Ok(())
}

#[test]
fn classify_functions_are_callable() {
    assert!(should_ignore_changed_line("// comment"));
    assert!(!should_ignore_changed_line("let x = 5;"));
}

/// #4216 row 5: brace-only and else-only lines are structural; every
/// line that still holds a token of behavior (a tail value, `else if`
/// condition, call, unit value) is not.
#[test]
fn structural_delimiter_lines_are_recognized() {
    for structural in [
        "}", "{", "} else {", "else {", "} else", "});", "},", "};", "]", ")",
    ] {
        assert!(
            is_structural_delimiter_line(structural),
            "`{structural}` is structural"
        );
        assert!(
            !should_ignore_changed_line(structural),
            "`{structural}` is never ignored unconditionally"
        );
    }
    for kept in [
        "amount",
        "} else if amount > 5 {",
        "} else { amount }",
        "}))?;",
        "()",
        "[]",
        "Ok(())",
        "elsewhere",
        "} else_value",
    ] {
        assert!(
            !is_structural_delimiter_line(kept),
            "`{kept}` is not structural"
        );
    }
}

#[test]
fn parser_probe_shapes_use_matching_syntax_shape() {
    let path = PathBuf::from("src/lib.rs");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            path.clone(),
            FileFacts {
                path: path.clone(),
                probe_shapes: vec![
                    ProbeShapeFact {
                        start_line: 3,
                        end_line: 3,
                        start_byte: 0,
                        end_byte: 24,
                        kind: ProbeShapeKind::Predicate,
                        text: "if amount >= threshold {".into(),
                        value_consumed: false,
                        source_lines: None,
                    },
                    ProbeShapeFact {
                        start_line: 7,
                        end_line: 7,
                        start_byte: 20,
                        end_byte: 43,
                        kind: ProbeShapeKind::ErrorPath,
                        text: "Err(AuthError::Revoked)".into(),
                        value_consumed: false,
                        source_lines: None,
                    },
                ],
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });

    let shapes = parser_probe_shapes_for_changed_line(&index, &path, 3, "amount >= threshold;");
    assert_eq!(shapes.len(), 1);
    assert_eq!(shapes[0].family, ProbeFamily::Predicate);
}

#[test]
fn parser_probe_shapes_are_empty_without_matching_shape() {
    let path = PathBuf::from("src/lib.rs");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            path.clone(),
            FileFacts {
                path: path.clone(),
                probe_shapes: vec![ProbeShapeFact {
                    start_line: 3,
                    end_line: 3,
                    start_byte: 0,
                    end_byte: 24,
                    kind: ProbeShapeKind::Predicate,
                    text: "if amount >= threshold {".into(),
                    value_consumed: false,
                    source_lines: None,
                }],
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });

    let shapes = parser_probe_shapes_for_changed_line(&index, &path, 4, "return total");
    assert!(shapes.is_empty());
}

#[test]
fn unsafe_boundaries_match_by_span_and_prefer_the_innermost_boundary() -> Result<(), String> {
    let path = PathBuf::from("src/lib.rs");
    let source = "pub unsafe fn read_raw(value: i32, limit: i32) -> i32 {\n    unsafe {\n        if value < limit { value } else { limit }\n    }\n}\n";
    let function_start = source
        .find("unsafe fn")
        .ok_or_else(|| "missing unsafe function token".to_string())?;
    let block_start = source
        .rfind("unsafe {")
        .ok_or_else(|| "missing unsafe block token".to_string())?;
    let predicate_start = source
        .find("value < limit")
        .ok_or_else(|| "missing predicate".to_string())?;
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            path.clone(),
            FileFacts {
                path: path.clone(),
                source: source.into(),
                probe_shapes: vec![
                    ProbeShapeFact {
                        start_line: 1,
                        end_line: 5,
                        start_byte: crate::analysis::facts::probe_shape_position(function_start),
                        end_byte: crate::analysis::facts::probe_shape_position(function_start + 18),
                        kind: ProbeShapeKind::UnsafeBoundary,
                        text: "unsafe fn read_raw".into(),
                        value_consumed: false,
                        source_lines: None,
                    },
                    ProbeShapeFact {
                        start_line: 2,
                        end_line: 4,
                        start_byte: crate::analysis::facts::probe_shape_position(block_start),
                        end_byte: crate::analysis::facts::probe_shape_position(block_start + 12),
                        kind: ProbeShapeKind::UnsafeBoundary,
                        text: "unsafe block".into(),
                        value_consumed: false,
                        source_lines: None,
                    },
                    ProbeShapeFact {
                        start_line: 3,
                        end_line: 3,
                        start_byte: crate::analysis::facts::probe_shape_position(predicate_start),
                        end_byte: crate::analysis::facts::probe_shape_position(
                            predicate_start + 13,
                        ),
                        kind: ProbeShapeKind::Predicate,
                        text: "value < limit".into(),
                        value_consumed: false,
                        source_lines: None,
                    },
                ],
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });

    let shapes = parser_probe_shapes_for_changed_line(&index, &path, 3, "value < limit");
    assert_eq!(shapes.len(), 2);
    assert!(
        shapes
            .iter()
            .any(|shape| shape.family == ProbeFamily::Predicate)
    );
    let unsafe_shape = shapes
        .iter()
        .find(|shape| shape.family == ProbeFamily::StaticUnknown)
        .ok_or_else(|| "missing unsafe boundary shape".to_string())?;
    assert_eq!(unsafe_shape.start_line, 3);
    assert_eq!(unsafe_shape.start_byte, block_start);
    assert_eq!(unsafe_shape.text, "unsafe block");
    assert!(unsafe_shape.unsafe_boundary.is_some());
    Ok(())
}

#[test]
fn unsafe_boundary_rejects_shared_edge_lines_with_outside_code() -> Result<(), String> {
    let path = PathBuf::from("src/lib.rs");
    let source = "pub fn read(ptr: *const u8) -> u8 { let limit = 2; unsafe { ptr.read() } }\n";
    let block_start = source
        .find("unsafe {")
        .ok_or_else(|| "missing unsafe block token".to_string())?;
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            path.clone(),
            FileFacts {
                path: path.clone(),
                source: source.into(),
                probe_shapes: vec![ProbeShapeFact {
                    start_line: 1,
                    end_line: 1,
                    start_byte: crate::analysis::facts::probe_shape_position(block_start),
                    end_byte: crate::analysis::facts::probe_shape_position(block_start + 12),
                    kind: ProbeShapeKind::UnsafeBoundary,
                    text: "unsafe block".into(),
                    value_consumed: false,
                    source_lines: None,
                }],
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });

    let shapes = parser_probe_shapes_for_changed_line(
        &index,
        &path,
        1,
        "pub fn read(ptr: *const u8) -> u8 { let limit = 3; unsafe { ptr.read() } }",
    );
    assert!(shapes.is_empty());
    Ok(())
}

#[test]
fn unsafe_boundary_accepts_an_edge_line_owned_by_the_boundary() -> Result<(), String> {
    let path = PathBuf::from("src/lib.rs");
    let source = "pub fn read(ptr: *const u8) -> u8 {\n    unsafe { ptr.read() }\n}\n";
    let block_start = source
        .find("unsafe {")
        .ok_or_else(|| "missing unsafe block token".to_string())?;
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            path.clone(),
            FileFacts {
                path: path.clone(),
                source: source.into(),
                probe_shapes: vec![ProbeShapeFact {
                    start_line: 2,
                    end_line: 2,
                    start_byte: crate::analysis::facts::probe_shape_position(block_start),
                    end_byte: crate::analysis::facts::probe_shape_position(block_start + 12),
                    kind: ProbeShapeKind::UnsafeBoundary,
                    text: "unsafe block".into(),
                    value_consumed: false,
                    source_lines: None,
                }],
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });

    let shapes =
        parser_probe_shapes_for_changed_line(&index, &path, 2, "unsafe { ptr.add(1).read() }");
    assert_eq!(shapes.len(), 1);
    assert_eq!(shapes[0].family, ProbeFamily::StaticUnknown);
    Ok(())
}

#[test]
fn parser_call_shapes_preserve_inventory_and_mark_diff_eligibility() -> Result<(), String> {
    let path = PathBuf::from("src/lib.rs");
    let source = "fn demo() {\n    read()?;\n    let value = read()?;\n}\n";
    let first = source
        .find("read()")
        .ok_or_else(|| "missing standalone call".to_string())?;
    let second = source
        .rfind("read()")
        .ok_or_else(|| "missing initializer call".to_string())?;
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            path.clone(),
            FileFacts {
                path: path.clone(),
                source: source.into(),
                probe_shapes: vec![
                    ProbeShapeFact {
                        start_line: 2,
                        end_line: 2,
                        start_byte: crate::analysis::facts::probe_shape_position(first),
                        end_byte: crate::analysis::facts::probe_shape_position(first + 6),
                        kind: ProbeShapeKind::CallDeletion,
                        text: "read()".into(),
                        value_consumed: false,
                        source_lines: None,
                    },
                    ProbeShapeFact {
                        start_line: 3,
                        end_line: 3,
                        start_byte: crate::analysis::facts::probe_shape_position(second),
                        end_byte: crate::analysis::facts::probe_shape_position(second + 6),
                        kind: ProbeShapeKind::CallDeletion,
                        text: "read()".into(),
                        value_consumed: false,
                        source_lines: None,
                    },
                ],
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });

    let standalone = parser_probe_shapes_for_changed_line(&index, &path, 2, "read()?;");
    let initializer =
        parser_probe_shapes_for_changed_line(&index, &path, 3, "let value = read()?;");
    if standalone.len() != 1 || !standalone[0].standalone_call {
        return Err(format!("standalone call was not retained: {standalone:?}"));
    }
    if initializer.len() != 1 || initializer[0].standalone_call {
        return Err(format!("initializer call was promoted: {initializer:?}"));
    }
    Ok(())
}

#[test]
fn parser_expression_resolves_absolute_probe_to_most_specific_shape() -> Result<(), String> {
    let path = PathBuf::from("src/gate_watchdog.rs");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            path,
            FileFacts {
                path: PathBuf::from("src/gate_watchdog.rs"),
                probe_shapes: vec![
                    ProbeShapeFact {
                        start_line: 10,
                        end_line: 13,
                        start_byte: 100,
                        end_byte: 150,
                        kind: ProbeShapeKind::CallDeletion,
                        text: "watchdog_reason(\n    \"run-missing\",\n    receipt,\n)".into(),
                        value_consumed: false,
                        source_lines: None,
                    },
                    ProbeShapeFact {
                        start_line: 10,
                        end_line: 15,
                        start_byte: 90,
                        end_byte: 142,
                        kind: ProbeShapeKind::CallDeletion,
                        text: "with_reason(watchdog_reason(\"run-missing\", receipt))".into(),
                        value_consumed: false,
                        source_lines: None,
                    },
                ],
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });

    let expression = parser_expression_for_probe(
        &index,
        Path::new("/repo/ub-review/src/gate_watchdog.rs"),
        10,
        &ProbeFamily::CallDeletion,
        "watchdog_reason(",
    )
    .ok_or_else(|| "expected parser expression".to_string())?;
    if expression != "watchdog_reason(\n    \"run-missing\",\n    receipt,\n)" {
        return Err(format!("unexpected parser expression: {expression}"));
    }
    let outer = parser_expression_for_probe(
        &index,
        Path::new("/repo/ub-review/src/gate_watchdog.rs"),
        10,
        &ProbeFamily::CallDeletion,
        "with_reason(watchdog_reason(\"run-missing\", receipt))",
    )
    .ok_or_else(|| "expected outer parser expression".to_string())?;
    if outer != "with_reason(watchdog_reason(\"run-missing\", receipt))" {
        return Err(format!("nested shape replaced exact outer call: {outer}"));
    }
    Ok(())
}

fn shape_fact(
    kind: ProbeShapeKind,
    start_byte: usize,
    text: impl Into<crate::analysis::facts::SourceText>,
) -> ProbeShapeFact {
    let text = text.into();
    let end_byte = start_byte.saturating_add(text.len());
    ProbeShapeFact {
        start_line: 1,
        end_line: 1,
        start_byte: crate::analysis::facts::probe_shape_position(start_byte),
        end_byte: crate::analysis::facts::probe_shape_position(end_byte),
        kind,
        text,
        value_consumed: false,
        source_lines: None,
    }
}

fn long_match_line_and_shapes(arms: usize) -> Result<(String, Vec<ProbeShapeFact>), String> {
    let mut inner = String::from("match x {");
    let mut shapes = Vec::with_capacity(arms.saturating_add(4));
    for index in 0..arms {
        let arm = format!("{index}=>{index}");
        let start_byte = inner.len();
        inner.push_str(&arm);
        inner.push(',');
        shapes.push(shape_fact(ProbeShapeKind::MatchArm, start_byte, arm));
    }
    let tail_start = inner.len();
    inner.push_str("_=>0}");
    shapes.push(shape_fact(ProbeShapeKind::MatchArm, tail_start, "_=>0"));
    let prefix = "Id { a: 1, b: 2, x: ";
    let shift = crate::analysis::facts::probe_shape_position(prefix.len());
    for shape in &mut shapes {
        shape.start_byte = shape.start_byte.saturating_add(shift);
        shape.end_byte = shape.end_byte.saturating_add(shift);
    }
    let line = format!("{prefix}{inner} }}");
    let a_at = line
        .find("a: 1")
        .ok_or_else(|| "fixture lost field a: 1".to_string())?;
    let b_at = line
        .find("b: 2")
        .ok_or_else(|| "fixture lost field b: 2".to_string())?;
    shapes.push(shape_fact(ProbeShapeKind::FieldConstruction, a_at, "a: 1"));
    shapes.push(shape_fact(ProbeShapeKind::FieldConstruction, b_at, "b: 2"));
    shapes.push(shape_fact(ProbeShapeKind::MatchArm, 0, line.clone()));
    Ok((line, shapes))
}

fn index_with_shapes(path: PathBuf, source: String, shapes: Vec<ProbeShapeFact>) -> RustIndex {
    RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            path.clone(),
            FileFacts {
                path,
                source: source.into(),
                probe_shapes: shapes,
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    })
}

#[test]
fn shape_match_rank_matches_legacy_contains_categories() -> Result<(), String> {
    let changed = "  Id { a: 1, b: 2 }; ";
    let shapes = [
        "Id { a: 1, b: 2 }",
        "a: 1",
        "b: 2",
        "Id { a: 1, b: 2, c: 3 }",
        "nope",
        "",
        "  a: 1  ",
    ];
    let ranker = ChangedLineRank::build(changed, shapes.into_iter())
        .ok_or_else(|| "changed text should rank".to_string())?;
    for shape in shapes {
        if ranker.rank(shape) != legacy_shape_match_rank(shape, changed) {
            return Err(format!("rank drifted for {shape:?}"));
        }
    }
    if legacy_shape_match_rank("x", "   ;").is_some() {
        return Err("empty trimmed changed must not rank".to_string());
    }
    if ChangedLineRank::build("   ;", std::iter::empty()).is_some() {
        return Err("empty trimmed changed must not build a ranker".to_string());
    }
    Ok(())
}

#[test]
fn long_changed_line_ranking_is_equivalent_and_scans_by_length_not_shape_count()
-> Result<(), String> {
    const ARMS: usize = 2_500;
    let (line, shapes) = long_match_line_and_shapes(ARMS)?;
    let ranker = ChangedLineRank::build(&line, shapes.iter().map(|shape| shape.text.as_str()))
        .ok_or_else(|| "changed text should rank".to_string())?;
    for shape in &shapes {
        if ranker.rank(shape.text.as_str()) != legacy_shape_match_rank(shape.text.as_str(), &line) {
            return Err(format!("rank drifted for {}", shape.text.as_str()));
        }
    }
    RANK_WINDOW_BYTES.with(|bytes| bytes.set(0));
    let path = PathBuf::from("src/lib.rs");
    let index = index_with_shapes(path.clone(), line.clone(), shapes.clone());
    let selected = parser_probe_shapes_for_changed_line_against(
        &index,
        &path,
        1,
        &line,
        Some("Id { a: 1, b: 3, x: old }"),
    );
    let window_bytes = RANK_WINDOW_BYTES.with(std::cell::Cell::get);
    let naive_bytes = shapes.len().saturating_mul(line.len());
    if window_bytes == 0 {
        return Err("the length-class scan must examine the changed line".to_string());
    }
    if window_bytes.saturating_mul(20) >= naive_bytes {
        return Err(format!(
            "window scan {window_bytes} bytes is not bounded vs naive {naive_bytes} for {ARMS} shapes on a {}-byte line",
            line.len()
        ));
    }
    let match_arm = selected
        .iter()
        .find(|shape| shape.family == ProbeFamily::MatchArm)
        .ok_or_else(|| "missing match arm".to_string())?;
    if match_arm.text != line.as_str() {
        return Err(format!(
            "exact whole-line shape must win, got {}",
            match_arm.text
        ));
    }
    let fields: Vec<&str> = selected
        .iter()
        .filter(|shape| shape.family == ProbeFamily::FieldConstruction)
        .map(|shape| shape.text)
        .collect();
    if fields != ["b: 2"] {
        return Err(format!(
            "the #6731 unchanged-field tie-break must still pick the edited field: {selected:?}"
        ));
    }
    Ok(())
}

#[test]
fn token_run_counts_equal_the_per_needle_count() {
    let haystacks = [
        "Id { a: 1, b: 2, c: 20 }",
        "aaaa aaa a_aa aa",
        "let x = foo(1); // foo(1)\nlet y = \"foo(1)\"; foo(1)",
        "S { flag: foo && bar, flag: foo, flag: foo }",
        "caf\u{e9} = \u{e9}; \u{e9}\u{e9}",
        "a && b &&& c && d &&&& e",
        "\u{e9}a\u{e9}a \u{e9}\u{e9}\u{e9}\u{e9} \u{4e2d}\u{6587}\u{4e2d}\u{6587}",
        "f(xxxxxxxxxxxxxxxxxxxxxxxx); f(xxxxxxxxxxxxxxxxxxxxxxxx) // f(xxxxxxxxxxxxxxxxxxxxxxxx)",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "x ",
        "",
    ];
    let needles = [
        "a: 1",
        "b: 2",
        "c: 2",
        "aa",
        "a",
        "foo(1)",
        "flag: foo",
        "\u{e9}",
        "x",
        "a_aa",
        "aaa",
        "&&",
        "&&&",
        "&&&&",
        "a ",
        "a_",
        "x ",
        "\u{e9}a",
        "\u{e9}\u{e9}",
        "\u{4e2d}\u{6587}",
        "f(xxxxxxxxxxxxxxxxxxxxxxxx)",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    ];
    // The mixed set has more length-2 needles than 2, so it exercises the
    // hashed window scan; each needle alone exercises the memmem scan.
    for needle in needles {
        for haystack in haystacks {
            for whole_unit in [false, true] {
                assert_eq!(
                    TokenRunCounts::build(haystack, &[(needle, whole_unit)])
                        .get(needle, whole_unit),
                    token_run_count(haystack, needle, whole_unit),
                    "alone {needle:?} (whole_unit={whole_unit}) in {haystack:?}"
                );
            }
        }
    }
    for haystack in haystacks {
        let counted = needles
            .iter()
            .flat_map(|needle| [(*needle, false), (*needle, true)])
            .collect::<Vec<_>>();
        let counts = TokenRunCounts::build(haystack, &counted);
        for needle in needles {
            for whole_unit in [false, true] {
                assert_eq!(
                    counts.get(needle, whole_unit),
                    token_run_count(haystack, needle, whole_unit),
                    "{needle:?} (whole_unit={whole_unit}) in {haystack:?}"
                );
            }
        }
    }
    assert_eq!(TokenRunCounts::build("a a", &[("", true)]).get("", true), 0);
}

/// The review repro (#9980): one long call shape on a growing line. Hashing
/// a window per position made this `haystack * needle_len`.
#[test]
fn long_needle_work_is_bounded_by_the_haystack_not_its_length() {
    for n in [4_096usize, 8_192, 16_384, 32_768] {
        let present = format!("f(\"{}\")", "a".repeat(n));
        // Same length as `present`, never in either haystack.
        let absent = format!("f(\"{}\")", "z".repeat(n));
        let changed = format!("{present}; g(\"{}\");", "b".repeat(n));
        let removed = changed.replacen('a', "c", 1);
        for (name, haystack) in [("changed", &changed), ("removed", &removed)] {
            for needles in [
                vec![present.as_str()],
                vec![absent.as_str()],
                vec![present.as_str(), absent.as_str()],
            ] {
                let requested = needles
                    .iter()
                    .flat_map(|needle| [(*needle, false), (*needle, true)])
                    .collect::<Vec<_>>();
                TOKEN_RUN_WINDOW_BYTES.with(|bytes| bytes.set(0));
                let counts = TokenRunCounts::build(haystack, &requested);
                let work = TOKEN_RUN_WINDOW_BYTES.with(std::cell::Cell::get);
                let unique = needles.iter().map(|needle| needle.len()).sum::<usize>();
                assert!(
                    work > 0 && work <= 64 * (haystack.len() + unique),
                    "n={n} {name}: work {work} vs budget {}",
                    64 * (haystack.len() + unique)
                );
                for needle in &needles {
                    for whole_unit in [false, true] {
                        assert_eq!(
                            counts.get(needle, whole_unit),
                            token_run_count(haystack, needle, whole_unit),
                            "n={n} {name} whole_unit={whole_unit}"
                        );
                    }
                }
            }
        }
        // The present needle is a real hit in `changed`, not a vacuous zero.
        assert_eq!(
            TokenRunCounts::build(&changed, &[(present.as_str(), false)]).get(&present, false),
            1
        );
        let by_len = BTreeMap::from([(
            present.len(),
            HashSet::from([present.as_str(), absent.as_str()]),
        )]);
        RANK_WINDOW_BYTES.with(|bytes| bytes.set(0));
        let found = needles_in_haystack(&changed, &by_len);
        let rank_work = RANK_WINDOW_BYTES.with(std::cell::Cell::get);
        assert!(found.contains(present.as_str()) && !found.contains(absent.as_str()));
        assert!(rank_work > 0 && rank_work <= 64 * (changed.len() + 2 * present.len()));
    }
}

/// Parser-produced facts for two long calls on one line: the complete
/// selection equals the former per-shape selector built from
/// `legacy_shape_match_rank` and `token_run_count` (#6731 tie-break,
/// standalone call resolution included).
#[test]
fn parser_produced_two_long_calls_select_like_the_former_selector() -> Result<(), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| err.to_string())?
        .as_nanos();
    let root = std::env::temp_dir().join(format!("ripr-9980-{stamp}"));
    std::fs::create_dir_all(root.join("src")).map_err(|err| err.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='t'\nversion='0.1.0'\nedition='2024'\n",
    )
    .map_err(|err| err.to_string())?;
    let n = 2_048;
    let changed = format!(
        "pub fn f(_: &str) {{}} pub fn g(_: &str) {{}} pub fn apply() {{ f(\"{}\"); g(\"{}\"); }}",
        "a".repeat(n),
        "b".repeat(n)
    );
    // Edit the first byte of the first long argument, not the `a` in `apply`.
    let payload_at = changed
        .find("f(\"a")
        .map(|at| at + "f(\"".len())
        .ok_or("fixture lost the first long argument")?;
    let mut removed = changed.clone();
    removed.replace_range(payload_at..=payload_at, "c");
    if removed == changed
        || removed.replace("(\"c", "(\"a") != changed
        || !removed.contains("pub fn apply")
    {
        return Err("removed line must differ from changed only in the payload".to_string());
    }
    let path = PathBuf::from("src/lib.rs");
    std::fs::write(root.join(&path), &changed).map_err(|err| err.to_string())?;
    let index = crate::analysis::facts::build_index(&root, std::slice::from_ref(&path))?;
    let _ = std::fs::remove_dir_all(&root);
    let facts = file_facts(&index, &path).ok_or("no facts")?;
    for removed_text in [Some(removed.as_str()), Some(changed.as_str()), None] {
        let actual =
            parser_probe_shapes_for_changed_line_against(&index, &path, 1, &changed, removed_text);
        // Former selector: per shape rank and token-run counts.
        let mut expected = Vec::<(ParserProbeShape<'_>, Option<(u8, bool, usize)>)>::new();
        for shape in &facts.probe_shapes {
            let family = family_for_probe_shape(shape.kind);
            if shape.kind == ProbeShapeKind::UnsafeBoundary {
                continue;
            }
            let Some((category, distance)) = legacy_shape_match_rank(shape.text.as_str(), &changed)
            else {
                continue;
            };
            let needle = shape.text.trim();
            let whole = family == ProbeFamily::FieldConstruction;
            let unchanged = removed_text.is_some_and(|old| {
                let before = token_run_count(old, needle, whole);
                before > 0 && before >= token_run_count(&changed, needle, whole)
            });
            let key = Some((category, unchanged, distance));
            let candidate = ParserProbeShape {
                family,
                start_line: shape.start_line(),
                start_byte: shape.start_byte(),
                text: shape.text.as_str(),
                standalone_call: true,
                unsafe_boundary: None,
                unsafe_interior: false,
                removed_arm: None,
            };
            if let Some(position) = expected
                .iter()
                .position(|(current, _)| current.family == candidate.family)
            {
                if key < expected[position].1
                    || (key == expected[position].1 && candidate.text < expected[position].0.text)
                {
                    expected[position] = (candidate, key);
                }
            } else {
                expected.push((candidate, key));
            }
        }
        for (shape, _) in &mut expected {
            shape.standalone_call = parser_call_shape_is_standalone(facts, shape);
        }
        expected.sort_by(|(left, _), (right, _)| {
            left.family
                .as_str()
                .cmp(right.family.as_str())
                .then(left.start_byte.cmp(&right.start_byte))
                .then(left.text.cmp(right.text))
        });
        let expected = expected
            .into_iter()
            .map(|(shape, _)| shape)
            .collect::<Vec<_>>();
        if actual.is_empty() || !actual.iter().any(|shape| shape.text.len() > n) {
            return Err(format!(
                "fixture selected no long shape: {} shapes",
                actual.len()
            ));
        }
        let summarize = |shapes: &[ParserProbeShape<'_>]| {
            shapes
                .iter()
                .map(|shape| {
                    (
                        shape.family.as_str(),
                        shape.start_line,
                        shape.start_byte,
                        shape.text.to_string(),
                        shape.standalone_call,
                        shape.unsafe_boundary,
                    )
                })
                .collect::<Vec<_>>()
        };
        if summarize(&actual) != summarize(&expected) {
            return Err("selection drifted from the former selector".to_string());
        }
    }
    Ok(())
}

/// Fixed-size many-shape control: many distinct same-length needles stay
/// one window scan, not one scan per needle.
#[test]
fn many_same_length_needles_stay_one_window_scan() {
    let haystack = (0..2_000)
        .map(|i| format!("v{i:05}: 1,"))
        .collect::<Vec<_>>()
        .join(" ");
    let owned = (0..2_000)
        .map(|i| format!("v{i:05}: 1"))
        .collect::<Vec<_>>();
    let needles = owned
        .iter()
        .map(|n| (n.as_str(), false))
        .collect::<Vec<_>>();
    TOKEN_RUN_WINDOW_BYTES.with(|bytes| bytes.set(0));
    let counts = TokenRunCounts::build(&haystack, &needles);
    let bytes = TOKEN_RUN_WINDOW_BYTES.with(std::cell::Cell::get);
    for needle in &owned {
        assert_eq!(counts.get(needle, false), 1);
    }
    assert!(
        bytes <= haystack.len() * (owned[0].len() + 1),
        "{bytes} bytes for {} needles",
        owned.len()
    );
}

#[test]
fn long_line_unchanged_test_scans_by_length_not_shape_count() -> Result<(), String> {
    const ARMS: usize = 12_000;
    let (line, shapes) = long_match_line_and_shapes(ARMS)?;
    TOKEN_RUN_WINDOW_BYTES.with(|bytes| bytes.set(0));
    let path = PathBuf::from("src/lib.rs");
    let index = index_with_shapes(path.clone(), line.clone(), shapes.clone());
    // Both the removed and the changed line are long, as in a minified or
    // generated file edited in place (#9895).
    let removed = line.replace("b: 2", "b: 3");
    let selected = parser_probe_shapes_for_changed_line_against(
        &index,
        &path,
        1,
        &line,
        Some(removed.as_str()),
    );
    let window_bytes = TOKEN_RUN_WINDOW_BYTES.with(std::cell::Cell::get);
    let naive_bytes = shapes.len().saturating_mul(line.len());
    if window_bytes == 0 {
        return Err("the unchanged test must scan the lines".to_string());
    }
    if window_bytes.saturating_mul(100) >= naive_bytes {
        return Err(format!(
            "token-run scan {window_bytes} bytes is not bounded vs naive {naive_bytes} for {} shapes on a {}-byte line",
            shapes.len(),
            line.len()
        ));
    }
    let fields: Vec<&str> = selected
        .iter()
        .filter(|shape| shape.family == ProbeFamily::FieldConstruction)
        .map(|shape| shape.text)
        .collect();
    if fields != ["b: 2"] {
        return Err(format!(
            "the edited field must still win the #6731 tie-break: {selected:?}"
        ));
    }
    Ok(())
}

/// #14722 review: an operator that continues an operand hides the
/// comparison, and one that ends it (`&&`, `||`, a field `:`, `=>`,
/// `->`, a range, closure parameters, a comment) does not.
#[test]
fn operand_bounded_count_reads_operand_boundaries() {
    let count = |haystack: &str| operand_bounded_token_run_count(haystack, "a > b");
    for extended in [
        "(a > b as u8, c)",
        "(a > b | m, c)",
        "(a > b & m, c)",
        "(a > b ^ m, c)",
        "(a > b << 1, c)",
        "(a > b >> 1, c)",
        "(a > b!(x), c)",
        "(a > b::C, c)",
        "(m | a > b, c)",
        "(m & a > b, c)",
        "(m >> a > b, c)",
        "(m::a > b, c)",
        "(!a > b, c)",
        "(a > b.c, c)",
        "(a > b(c), c)",
        "(a > b[0], c)",
        "(a > b?, c)",
        "(a > b + 1, c)",
        "(a > b - 1, c)",
        "(a > b * 2, c)",
        "(a > b / 2, c)",
        "(a > b % 2, c)",
        "(a > b < c, c)",
        "(m.a > b, c)",
        "(m + a > b, c)",
        "(m - a > b, c)",
        "(m * a > b, c)",
        "(m / a > b, c)",
        "(m % a > b, c)",
        "(m ^ a > b, c)",
        "(m << a > b, c)",
        "(m | n | a > b, c)",
        "(f(x) | a > b, c)",
        "(m, n | k | a > b)",
        "x = m | n | a > b;",
        "{ m | n | a > b }",
        "(remove |x| a > b, c)",
        "(x || y | a > b, c)",
    ] {
        assert_eq!(count(extended), 0, "{extended}");
    }
    for bounded in [
        "(x && a > b, c)",
        "(x || a > b, c)",
        "(a > b && x, c)",
        "(a > b || x, c)",
        "(S { ok: a > b }, c)",
        "x => a > b,",
        "fn f() -> bool { a > b }",
        "(a > b assert, c)",
        "(v.any(|x| a > b), c)",
        "(move |x, y: u8| a > b, c)",
        "let f = |x| a > b;",
        "|x| a > b",
        "(c, |x| a > b)",
        "{ |x| a > b }",
        "(v.any(|x: &Vec<u8>| a > b), c)",
        "(v.any(|[x, _]: [u8; 2]| a > b), c)",
        "(v.any(|x: &'a T| a > b), c)",
        "x => |x| a > b,",
        "return |x| a > b;",
        "(|x| |y| a > b, c)",
        "(x && a > b, c) // note",
        "x && a > b // a / b",
        "(/* why */ a > b, c)",
        "(..a > b, c)",
    ] {
        assert_eq!(count(bounded), 1, "{bounded}");
    }
}

fn bound_lines(source: &str) -> Vec<crate::analysis::diff::ChangedLine> {
    source
        .lines()
        .enumerate()
        .map(|(index, text)| crate::analysis::diff::ChangedLine {
            line: index + 1,
            // The old-side coordinate is authoritative even when the new side differs.
            new_side_line: usize::MAX,
            text: text.to_string(),
        })
        .collect()
}

#[test]
fn type_bound_preparation_is_reused_across_chunks() {
    let source = "struct S<T: Clone>;\nfn f() {}\n".repeat(600);
    let lines = bound_lines(&source);
    let before = declarations::TYPE_BOUND_PREPARATIONS.with(std::cell::Cell::get);
    let verdicts = cancellable_type_bound_lines(&source, &lines);
    assert_eq!(
        verdicts,
        (0..lines.len()).map(|i| i % 2 == 0).collect::<Vec<_>>()
    );
    assert_eq!(
        declarations::TYPE_BOUND_PREPARATIONS.with(std::cell::Cell::get) - before,
        1
    );

    let before = declarations::TYPE_BOUND_PREPARATIONS.with(std::cell::Cell::get);
    assert_eq!(
        cancellable_type_bound_lines("fn {", &lines),
        vec![false; lines.len()]
    );
    assert_eq!(
        declarations::TYPE_BOUND_PREPARATIONS.with(std::cell::Cell::get) - before,
        1
    );

    // A fresh invocation must see the edited source and exact line text.
    let edited = source.replace("struct S<T: Clone>;", "struct S;");
    assert_eq!(
        cancellable_type_bound_lines(&edited, &bound_lines(&edited)),
        vec![false; lines.len()]
    );
    assert_eq!(
        cancellable_type_bound_lines(&edited, &lines),
        vec![false; lines.len()]
    );
}

#[test]
fn type_bound_preparation_stays_lazy_and_cancellable() {
    use crate::analysis::cancellation::{AnalysisAbortKind, AnalysisCancellationToken, with_token};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use std::time::{Duration, Instant};
    let source = "struct S<T: Clone>;\n".repeat(1200);
    let lines = bound_lines(&source);
    let before = declarations::TYPE_BOUND_PREPARATIONS.with(std::cell::Cell::get);
    assert!(cancellable_type_bound_lines(&source, &[]).is_empty());
    let cancelled = AnalysisCancellationToken::new();
    cancelled.cancel(AnalysisAbortKind::Cancelled);
    assert_eq!(
        with_token(&cancelled, || cancellable_type_bound_lines(&source, &lines)),
        vec![false; lines.len()]
    );
    assert_eq!(
        declarations::TYPE_BOUND_PREPARATIONS.with(std::cell::Cell::get),
        before
    );

    let ticks = Arc::new(AtomicUsize::new(0));
    let clock_ticks = Arc::clone(&ticks);
    let started = Instant::now();
    let token = AnalysisCancellationToken::with_budget(
        started,
        Duration::from_millis(3),
        Arc::new(move || {
            started + Duration::from_millis(clock_ticks.fetch_add(1, Ordering::SeqCst) as u64)
        }),
    );
    let verdicts = with_token(&token, || cancellable_type_bound_lines(&source, &lines));
    assert!(
        verdicts[..3 * TYPE_BOUND_CHUNK_LINES]
            .iter()
            .all(|flag| *flag)
    );
    assert!(
        verdicts[3 * TYPE_BOUND_CHUNK_LINES..]
            .iter()
            .all(|flag| !*flag)
    );
    assert_eq!(verdicts.len(), lines.len());
    assert_eq!(
        token.abort_kind(),
        Some(AnalysisAbortKind::DeadlineExceeded)
    );
    assert_eq!(ticks.load(Ordering::SeqCst), 4);
    assert_eq!(
        declarations::TYPE_BOUND_PREPARATIONS.with(std::cell::Cell::get) - before,
        1
    );
}
