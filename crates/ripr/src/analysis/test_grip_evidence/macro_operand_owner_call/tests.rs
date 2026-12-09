#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::test_grip_evidence"))]
use super::*;

#[test]
fn only_an_untrusted_macro_holding_every_owner_call_demotes() {
    let local = "macro_rules! check_ok { ($e:expr) => { 1 }; }";
    let cases: &[(&str, Option<&str>, bool)] = &[
        ("assert_eq!(check_ok!(pick(0)), Mode::A)", Some(local), true),
        ("assert_eq!(mystery!(pick(0)), Mode::A);", None, true),
        ("assert_eq!(pick(0), Mode::A)", None, false),
        ("assert_eq!(vec![pick(0)], vec![Mode::A])", None, false),
        ("assert_eq!(format!(\"{:?}\", pick(0)), \"A\")", None, false),
        (
            "assert_eq!(vec![pick(0)], vec![Mode::A])",
            Some("macro_rules! vec { ($($t:tt)*) => { 0 }; }"),
            true,
        ),
        (
            "assert_eq!(check_ok!(pick(0)), pick(1))",
            Some(local),
            false,
        ),
        (
            "assert_eq!(check_ok!(pick(0)), pick::<u8>(1))",
            Some(local),
            false,
        ),
        (
            "assert_eq!(check_ok!(pick(0)), { let _ = pick(0); Mode::A })",
            Some(local),
            true,
        ),
        (
            "assert_eq!(check_ok!(pick(0)), { crate::pick(0); Mode::A })",
            Some(local),
            true,
        ),
        (
            "assert_eq!(check_ok!(pick(0)), { pick(0) })",
            Some(local),
            false,
        ),
        (
            "assert_eq!(check_ok!(pick(0)), { pick(0)?; Mode::A })",
            Some(local),
            false,
        ),
        (
            "assert_eq!(check_ok!(pick(0)), { let v = pick(0); v })",
            Some(local),
            false,
        ),
        (
            "assert_eq!(check_ok!(pick(0)), [0].map(pick))",
            Some(local),
            false,
        ),
        (
            "assert_eq!(check_ok!(pick::<u8>(0)), Mode::A)",
            Some(local),
            false,
        ),
        (
            "assert_eq!(check_ok!(pick(0)), other.pick(0))",
            Some(local),
            true,
        ),
        (
            "assert_eq!(check_ok!(other.pick(0)), Mode::A)",
            Some(local),
            false,
        ),
        (
            "assert_eq!(check_ok!(pick(0)), cfg.pick)",
            Some(local),
            true,
        ),
        (
            "assert_eq!(check_ok!(other(0)), Mode::A)",
            Some(local),
            false,
        ),
        ("assert_eq!(vec![check_ok!(pick(0))], v)", Some(local), true),
        ("assert!(picked)", None, false),
    ];
    let pick = OwnerName {
        name: "pick",
        types: Vec::new(),
    };
    for (text, source, expected) in cases {
        assert_eq!(
            owner_call_only_inside_untrusted_macro(text, &pick, *source),
            *expected,
            "{text}"
        );
    }
}

#[test]
fn a_call_qualified_by_another_type_is_not_the_owner() {
    let new = OwnerName {
        name: "new",
        types: vec!["Widget".to_string()],
    };
    let cases: &[(&str, bool)] = &[
        ("assert_eq!(mystery!(Widget::new()), w)", true),
        ("assert_eq!(mystery!(Self::new()), w)", true),
        ("assert_eq!(mystery!(widgets::new()), w)", true),
        ("assert_eq!(mystery!(Other::new()), w)", false),
        ("assert_eq!(mystery!(Other::new()), Widget::new())", false),
        ("assert_eq!(mystery!(Widget::new()), Other::new())", true),
        ("assert_eq!(mystery!(w.new()), w)", true),
        // Without a binding that states its type, `other` is unresolved,
        // so its call keeps the parsed reading; the typed `let other =
        // Other;` case is pinned end to end.
        ("assert_eq!(mystery!(w.new()), other.new())", false),
        ("assert_eq!(mystery!(w.new()), w.new())", false),
        // An unresolved receiver keeps the parsed reading on either side.
        ("assert_eq!(mystery!(w.new()), w.clone().new())", false),
        ("assert_eq!(mystery!(w.clone().new()), Mode::A)", false),
        ("assert_eq!(mystery!(w.clone().new()), other.new())", false),
        ("assert_eq!(mystery!((w).new()), Mode::A)", true),
        // A field receiver is unresolved, so its call stays a free use.
        ("assert_eq!(mystery!(w.new()), holder.w.new())", false),
    ];
    for (text, expected) in cases {
        assert_eq!(
            owner_call_only_inside_untrusted_macro(text, &new, None),
            *expected,
            "{text}"
        );
    }
}

#[test]
fn a_local_bound_to_the_owner_counts_only_when_every_use_is_held() {
    let pick = OwnerName {
        name: "pick",
        types: Vec::new(),
    };
    let local = "macro_rules! check_ok { ($e:expr) => { 1 }; }";
    let cases: &[(&str, &str, bool)] = &[
        (
            "let r = pick(0);",
            "assert_eq!(check_ok!(r), Mode::A)",
            true,
        ),
        (
            "let mut r = pick(0);",
            "assert_eq!(check_ok!(r), Mode::A)",
            true,
        ),
        ("let r = pick(0);", "assert_eq!(r, Mode::A)", false),
        ("let r = pick(0);", "assert_eq!(check_ok!(r), r)", false),
        // #16220: a call of a function-item alias observes the owner.
        (
            "let r = pick(0); let f = pick;",
            "assert_eq!(check_ok!(r), f(0))",
            false,
        ),
        (
            "let f = pick;",
            "assert_eq!(check_ok!(f(0)), Mode::A)",
            true,
        ),
        (
            "let r = pick(0); let f = pick;",
            "assert_eq!(check_ok!(r), f)",
            true,
        ),
        (
            "let r = pick(0); let s = r.clone();",
            "assert_eq!(check_ok!(r), s)",
            false,
        ),
        (
            "let r = other(0);",
            "assert_eq!(check_ok!(r), Mode::A)",
            false,
        ),
        (
            "let r = pick(0).unwrap();",
            "assert_eq!(check_ok!(r), Mode::A)",
            true,
        ),
        (
            "let r = (pick(0))?.clone();",
            "assert_eq!(check_ok!(r), Mode::A)",
            true,
        ),
        (
            "let r = pick(0).unwrap();",
            "assert_eq!(check_ok!(r), r)",
            false,
        ),
        (
            "let r = pick(0).expect(\"picked\");",
            "assert_eq!(check_ok!(r), Mode::A)",
            true,
        ),
        (
            "let mut seen = Ok(Mode::B); let r = pick(0).inspect(|v| { seen = Ok(v.clone()); });",
            "assert_eq!(check_ok!(r), seen)",
            false,
        ),
        // #16220: a function item cannot capture, so `map(helper)` is
        // transparent and the demotion fires; `unwrap_or` selects rather
        // than invokes, so its path fallback is transparent too.
        (
            "let r = pick(0).map(helper);",
            "assert_eq!(check_ok!(r), Mode::A)",
            true,
        ),
        (
            "let r = pick(0).unwrap_or(fallback);",
            "assert_eq!(check_ok!(r), Mode::A)",
            true,
        ),
        (
            "let r = pick(0).record();",
            "assert_eq!(check_ok!(r), Mode::A)",
            false,
        ),
        (
            "let r = pick(0).unwrap(); let actual = &pick(0);",
            "assert_eq!(check_ok!(r), *actual)",
            false,
        ),
        (
            "let r = pick(0).unwrap(); let a = pick(0); let b = &a;",
            "assert_eq!(check_ok!(r), *b)",
            false,
        ),
        (
            "let r = pick(0).unwrap(); let actual = pick(0).map(helper);",
            "assert_eq!(format!(\"{actual:?}{:?}\", check_ok!(r)), \"\")",
            false,
        ),
        (
            "let r = pick(0).unwrap(); let actual = &pick(0);",
            "assert_eq!(check_ok!(r), Mode::A)",
            true,
        ),
        // #16220: an unrelated method's name token is not a free
        // observation of the free function, so the demotion still holds.
        (
            "let r = pick(0).unwrap(); let actual = Other.pick(0);",
            "assert_eq!(check_ok!(r), actual)",
            true,
        ),
        (
            "let r = other(pick(0));",
            "assert_eq!(check_ok!(r), Mode::A)",
            false,
        ),
        (
            "let r = x.pick(0).unwrap();",
            "assert_eq!(check_ok!(r), Mode::A)",
            false,
        ),
        (
            "let r = x.pick(0);",
            "assert_eq!(check_ok!(r), Mode::A)",
            false,
        ),
        (
            "let r = pick(0); let r = 1;",
            "assert_eq!(check_ok!(r), Mode::A)",
            false,
        ),
        (
            "let r = pick(0);",
            "assert_eq!(vec![r], vec![Mode::A])",
            false,
        ),
        (
            "let r = pick(0);",
            "assert_eq!(check_ok!(r.0), Mode::A)",
            true,
        ),
        (
            "let r = pick(0);",
            "assert_eq!(format!(\"{r:?}{}\", check_ok!(r)), \"Ok(A)\")",
            false,
        ),
        (
            "let r = pick(0);",
            "assert_eq!(format!(\"{{r}}{}\", check_ok!(r)), \"Ok(A)\")",
            true,
        ),
        (
            "let r = pick(0);",
            "assert_eq!(format!(\"{{{r}}}{}\", check_ok!(r)), \"{Ok(A)}\")",
            false,
        ),
        (
            "let r = pick(0);",
            "assert_eq!(format!(\"{:r$}{}\", \"x\", check_ok!(r)), \"x\")",
            false,
        ),
        (
            "let r = pick(0);",
            "assert_eq!(format!(\"{:.r$}{}\", 1.0, check_ok!(r)), \"1\")",
            false,
        ),
        (
            "let r = pick(0);",
            "assert_eq!(format!(\"{:0r$}{}\", \"x\", check_ok!(r)), \"x\")",
            false,
        ),
        (
            "let r = pick(0);",
            "assert_eq!(format!(\"{:pr$}{}\", \"x\", check_ok!(r)), \"x\")",
            true,
        ),
        (
            "let r = pick(0);",
            "assert_eq!(format!(\"{:p1r$}{}\", \"x\", check_ok!(r)), \"x\")",
            true,
        ),
        (
            "",
            "assert_eq!(check_ok!(pick(0)), Holder { pick: 1 })",
            true,
        ),
        (
            "let pick = pick(0);",
            "assert_eq!(check_ok!(pick), Mode::A)",
            true,
        ),
        (
            "let pick = pick(0);",
            "assert_eq!(check_ok!(pick), pick)",
            false,
        ),
        (
            "let r = pick(0); let s = &r;",
            "assert_eq!(check_ok!(Holder { r: r }), *s)",
            false,
        ),
        (
            "let r = pick(0);",
            "assert_eq!(check_ok!(Holder { r: r }), Mode::A)",
            true,
        ),
        (
            "let r = pick(0); let _ = &r;",
            "assert_eq!(check_ok!((pick(0), r)), Mode::A)",
            true,
        ),
        (
            "let r = pick(0); let _ = &r;",
            "assert_eq!(check_ok!(r), Mode::A)",
            false,
        ),
        (
            "let r = pick(0); let _ = fixture.r; let _ = m::r; let _ = S { r: 1 };",
            "assert_eq!(check_ok!(r), Mode::A)",
            true,
        ),
        (
            "let r: Result<Mode, ()> = pick(0); let s = r.clone();",
            "assert_eq!(check_ok!(r), s)",
            false,
        ),
        (
            "let r: Result<Mode, ()> = pick(0);",
            "assert_eq!(check_ok!(r), Mode::A)",
            true,
        ),
        (
            "let r = pick(0); let _ = S { r };",
            "assert_eq!(check_ok!(r), Mode::A)",
            false,
        ),
        (
            "let r = pick(0); println!(\"{r}\");",
            "assert_eq!(check_ok!(r), Mode::A)",
            false,
        ),
    ];
    for (setup, assertion, expected) in cases {
        let body = format!("fn t() {{ {setup} {assertion}; }}");
        let locals = owner_result_locals(&body, &pick, Some(local));
        assert_eq!(
            owner_use_only_inside_untrusted_macro(assertion, &pick, &locals, Some(local), &body),
            *expected,
            "{setup} {assertion}"
        );
    }
}

#[test]
fn a_function_item_argument_is_transparent_but_a_closure_is_not() {
    // #16220: `map(helper)` invokes a function item, which cannot capture,
    // so the local is evidence and the demotion fires. `inspect(|v| ..)`
    // invokes a closure, which can capture and record, so the local is not
    // evidence and the test keeps its parsed reading. `unwrap_or(fallback)`
    // selects rather than invokes, so its path fallback is transparent.
    let pick = OwnerName {
        name: "pick",
        types: Vec::new(),
    };
    let local = "macro_rules! check_ok { ($e:expr) => { 1 }; }";
    let cases: &[(&str, &str, bool)] = &[
        (
            "let r = pick(0).map(helper);",
            "assert_eq!(check_ok!(r), Mode::A)",
            true,
        ),
        (
            "let r = pick(0).unwrap_or(fallback);",
            "assert_eq!(check_ok!(r), Mode::A)",
            true,
        ),
        (
            "let mut seen = Ok(Mode::B); let r = pick(0).inspect(|v| { seen = Ok(v.clone()); });",
            "assert_eq!(check_ok!(r), seen)",
            false,
        ),
        (
            "let mut seen = Ok(Mode::B); let callback = |v: &Mode| { seen = Ok(v.clone()); }; let r = pick(0).inspect(callback);",
            "assert_eq!(check_ok!(r), seen)",
            false,
        ),
        (
            "let r = pick(0).map(|v| v);",
            "assert_eq!(check_ok!(r), Mode::A)",
            false,
        ),
    ];
    for (setup, assertion, expected) in cases {
        let body = format!("fn t() {{ {setup} {assertion}; }}");
        let locals = owner_result_locals(&body, &pick, Some(local));
        assert_eq!(
            owner_use_only_inside_untrusted_macro(assertion, &pick, &locals, Some(local), &body),
            *expected,
            "{setup} {assertion}"
        );
    }
}

#[test]
fn a_field_label_or_member_does_not_make_an_alias_carry_the_local() {
    // #16220: `Holder { r: .. }.r` names a field, not a read of the local
    // `r`, so `actual` does not carry the owner's result and the demotion
    // still fires. The real borrow control stays tracked.
    let pick = OwnerName {
        name: "pick",
        types: Vec::new(),
    };
    let local = "macro_rules! check_ok { ($e:expr) => { 1 }; }";
    let cases: &[(&str, &str, bool)] = &[
        (
            "let r = pick(0).unwrap(); let actual = Holder { r: Ok(Mode::A) }.r;",
            "assert_eq!(check_ok!(r), actual)",
            true,
        ),
        (
            "let r = pick(0).unwrap(); let actual = Holder { pick: Ok(Mode::A) }.pick;",
            "assert_eq!(check_ok!(r), actual)",
            true,
        ),
        (
            "let r = pick(0).unwrap(); let actual = &pick(0);",
            "assert_eq!(check_ok!(r), *actual)",
            false,
        ),
    ];
    for (setup, assertion, expected) in cases {
        let body = format!("fn t() {{ {setup} {assertion}; }}");
        let locals = owner_result_locals(&body, &pick, Some(local));
        assert_eq!(
            owner_use_only_inside_untrusted_macro(assertion, &pick, &locals, Some(local), &body),
            *expected,
            "{setup} {assertion}"
        );
    }
}

#[test]
fn a_method_owner_field_access_is_not_a_call() {
    // #16220: with a method owner, `Holder { pick: .. }.pick` is a field
    // access, not a call of the owner, so `actual` does not carry the
    // owner's result and the demotion still fires. The method call
    // `picker.pick(0)` and the real borrow control stay tracked.
    let pick = OwnerName {
        name: "pick",
        types: vec!["Picker".to_string()],
    };
    let local = "macro_rules! check_ok { ($e:expr) => { 1 }; }";
    let cases: &[(&str, &str, bool)] = &[
        (
            "let r = picker.pick(0).unwrap(); let actual = Holder { pick: Ok(Mode::A) }.pick;",
            "assert_eq!(check_ok!(r), actual)",
            true,
        ),
        (
            "let r = picker.pick(0).unwrap(); let actual = &picker.pick(0);",
            "assert_eq!(check_ok!(r), *actual)",
            false,
        ),
        (
            "let r = picker.pick(0).unwrap(); let m = cfg.pick;",
            "assert_eq!(check_ok!(r), m)",
            true,
        ),
    ];
    for (setup, assertion, expected) in cases {
        let body = format!("fn t() {{ {setup} {assertion}; }}");
        let locals = owner_result_locals(&body, &pick, Some(local));
        assert_eq!(
            owner_use_only_inside_untrusted_macro(assertion, &pick, &locals, Some(local), &body),
            *expected,
            "{setup} {assertion}"
        );
    }
}

#[test]
fn macro_rules_declarations_come_from_syntax() {
    let names = |source: &str| {
        read_file_shadow_names(source)
            .macro_rules
            .into_iter()
            .collect::<Vec<_>>()
    };
    assert_eq!(names("macro_rules! vec { () => {} }"), ["vec"]);
    assert_eq!(names("macro_rules!vec{}"), ["vec"]);
    assert_eq!(
        names("macro_rules /* shadow */ ! vec { () => {} }"),
        ["vec"]
    );
    assert_eq!(
        names("mod t { fn f() { macro_rules! vec { () => {} } } }"),
        ["vec"]
    );
    assert_eq!(names("macro_rules! vec2 { () => {} }"), ["vec2"]);
    assert!(names("// macro_rules! vec is not needed\nfn f() {}").is_empty());
    assert!(names("const S: &str = \"macro_rules! vec {}\";").is_empty());
    assert!(names("let vec = 1;").is_empty());
}

/// #13577: the shadow names of one file text are read once per thread, also
/// for a file over the parse memo's 16 KiB cap, and an edited text (same
/// length, an LSP session) is read again rather than served the old names.
#[test]
fn file_shadow_names_are_read_once_per_file_text() {
    let reads = || FILE_SHADOW_NAME_READS.with(std::cell::Cell::get);
    let filler = "fn filler() { let _ = 1; }\n".repeat(1_000);
    let source = format!("type Alias = u8;\nmacro_rules! check_ok {{ () => {{}} }}\n{filler}");
    assert!(
        source.len() > 16 * 1024,
        "the file must exceed the parse memo cap"
    );
    let before = reads();
    let first = file_shadow_names(Some(&source));
    let second = file_shadow_names(Some(&source.clone()));
    assert_eq!(
        reads() - before,
        1,
        "one read for two asks of the same text"
    );
    assert!(Rc::ptr_eq(&first, &second));
    assert_eq!(first.type_aliases.iter().collect::<Vec<_>>(), ["Alias"]);
    assert_eq!(first.macro_rules.iter().collect::<Vec<_>>(), ["check_ok"]);

    let edited = source.replacen("type Alias", "type Other", 1);
    assert_eq!(edited.len(), source.len());
    let reread = file_shadow_names(Some(&edited));
    assert_eq!(reads() - before, 2, "an edited text is read again");
    assert_eq!(reread.type_aliases.iter().collect::<Vec<_>>(), ["Other"]);
    assert!(file_shadow_names(None).type_aliases.is_empty());
}

/// The one-walk read matches the two separate walks it replaced: `type`
/// aliases plus renames, and `macro_rules!` items plus renames.
#[test]
fn file_shadow_names_match_the_separate_alias_and_macro_walks() {
    fn separate(source: &str) -> FileShadowNames {
        let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
            return FileShadowNames::default();
        };
        let tree = parse.tree();
        let renames = || {
            tree.syntax()
                .descendants()
                .filter_map(ast::Rename::cast)
                .filter_map(|rename| rename.name())
                .map(|name| name.text().to_string())
        };
        FileShadowNames {
            type_aliases: tree
                .syntax()
                .descendants()
                .filter_map(ast::TypeAlias::cast)
                .filter_map(|alias| alias.name())
                .map(|name| name.text().to_string())
                .chain(renames())
                .collect(),
            macro_rules: tree
                .syntax()
                .descendants()
                .filter_map(ast::MacroRules::cast)
                .filter_map(|rules| rules.name())
                .map(|name| name.text().to_string())
                .chain(renames())
                .collect(),
        }
    }
    for source in [
        "",
        "type A = u8; macro_rules! m { () => {} } use std::stringify as assert_eq;",
        "use a::B as C; use d::{E as F, G}; type H<T> = Vec<T>;",
        "impl X { type Out = u8; } mod t { fn f() { macro_rules! vec { () => {} } } }",
        "use x as _; type = ;",
        "fn broken( {",
    ] {
        assert_eq!(read_file_shadow_names(source), separate(source), "{source}");
    }
    let names = read_file_shadow_names(
        "type A = u8; macro_rules! m { () => {} } use std::stringify as assert_eq;",
    );
    assert_eq!(
        names.type_aliases.iter().collect::<Vec<_>>(),
        ["A", "assert_eq"]
    );
    assert_eq!(
        names.macro_rules.iter().collect::<Vec<_>>(),
        ["assert_eq", "m"]
    );
}

/// A source at the key budget is cached; one byte over is answered without
/// being retained, so one file cannot hold more than the budget resident.
#[test]
fn file_shadow_names_retain_no_source_over_the_key_budget() {
    let retained = || FILE_SHADOW_NAMES.with(|memo| memo.borrow().key_bytes);
    let reads = || FILE_SHADOW_NAME_READS.with(std::cell::Cell::get);
    let sized = |len: usize| {
        let head = "type Alias = u8;\n";
        format!("{head}{}", " ".repeat(len - head.len()))
    };
    for (len, cached) in [(MAX_KEY_BYTES, true), (MAX_KEY_BYTES + 1, false)] {
        FILE_SHADOW_NAMES.with(|memo| *memo.borrow_mut() = FileShadowNameMemo::default());
        let source = sized(len);
        assert_eq!(source.len(), len);
        let before = reads();
        for _ in 0..2 {
            let names = file_shadow_names(Some(&source));
            assert_eq!(names.type_aliases.iter().collect::<Vec<_>>(), ["Alias"]);
        }
        assert_eq!(retained(), if cached { len } else { 0 }, "{len}");
        assert_eq!(reads() - before, if cached { 1 } else { 2 }, "{len}");
    }
}
