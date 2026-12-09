#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::related_tests"))]
use super::*;
use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
use std::path::{Path, PathBuf};

const CENTS: &str = "#[derive(Debug, PartialEq)]\npub struct Cents(pub u64);\npub struct Foo(pub u64);\n\
        impl From<u32> for Cents {\n    fn from(v: u32) -> Self { Cents(v as u64 * 100) }\n}\n\
        impl From<&str> for Cents {\n    fn from(v: &str) -> Self { Cents(v.len() as u64 + 3) }\n}\n";

const SCALE: &str = "pub trait Scale<T> { fn scale(&self, by: T) -> u32; }\npub struct Bar(pub u32);\n\
        impl Scale<u8> for Bar {\n    fn scale(&self, by: u8) -> u32 { self.0 * by as u32 + 1 }\n}\n\
        impl Scale<f32> for Bar {\n    fn scale(&self, by: f32) -> u32 { (self.0 as f32 * by) as u32 + 2 }\n}\n";

/// A parser-backed index of `production` followed by one test whose body
/// is `test_body`, so the owner's container, signature and symbol id are
/// the ones the real pipeline produces.
fn parsed_index(production: &str, test_body: &str) -> Result<RustIndex, String> {
    let source = format!(
        "{production}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{ {test_body} }}\n}}\n"
    );
    let path = Path::new("src/lib.rs");
    let facts = RaRustSyntaxAdapter.summarize_file(path, &source)?;
    let mut index = RustIndex::default();
    index.extend_tests(facts.tests.iter().cloned());
    index.extend_functions(facts.functions.iter().cloned());
    index.insert_file_only(PathBuf::from(path), facts);
    Ok(index)
}

/// Whether the full owner-call relation `ripr check` applies credits the
/// fixture's one test as a direct call of the owner whose symbol id ends
/// in `owner_suffix`.
fn direct(production: &str, owner_suffix: &str, test_body: &str) -> Result<bool, String> {
    let index = parsed_index(production, test_body)?;
    let functions = index.functions();
    let mut owners = functions
        .iter()
        .filter(|function| function.id.0.ends_with(owner_suffix));
    let (Some(owner), None) = (owners.next(), owners.next()) else {
        return Err(format!("exactly one owner ends in `{owner_suffix}`"));
    };
    if !matches!(owner.item.container, FunctionContainer::TraitImpl { .. }) {
        return Err(format!("`{owner_suffix}` is a parsed trait-impl method"));
    }
    let tests = index.tests();
    let (Some(test), None) = (tests.iter().next(), tests.iter().nth(1)) else {
        return Err("exactly one test is indexed".to_string());
    };
    if !test.body.contains(owner.name.as_str()) {
        return Err(format!("the test body names `{}`", owner.name));
    }
    Ok(super::super::owner_call_is_direct(test, owner, &index))
}

/// #14074, the issue's repro in both directions: the only call passes a
/// value written as the sibling impl's trait argument.
#[test]
fn a_call_typed_as_the_sibling_argument_is_not_a_direct_call_of_the_owner() -> Result<(), String> {
    for (owner, body) in [
        (
            "impl From<&str> for Cents::from",
            "assert_eq!(Cents::from(2u32), Cents(200));",
        ),
        (
            "impl From<&str> for Cents::from",
            "let n: u32 = 2; assert_eq!(Cents::from(n), Cents(200));",
        ),
        (
            "impl From<&str> for Cents::from",
            "assert_eq!(Cents::from(2u32), Cents(200)); assert_eq!(Cents::from(1u32), Cents(100));",
        ),
        (
            "impl From<u32> for Cents::from",
            r#"assert_eq!(Cents::from("abc"), Cents(6));"#,
        ),
    ] {
        assert!(!direct(CENTS, owner, body)?, "{owner} <- {body}");
    }
    for (owner, body) in [
        (
            "impl Scale<u8> for Bar::scale",
            "let b = Bar(2); assert_eq!(b.scale(2.0f32), 6);",
        ),
        (
            "impl Scale<f32> for Bar::scale",
            "let b = Bar(2); assert_eq!(b.scale(2u8), 5);",
        ),
    ] {
        assert!(!direct(SCALE, owner, body)?, "{owner} <- {body}");
    }
    Ok(())
}

/// #14074 residual: a literal whose exact type is left to inference
/// still has a kind, and an unannotated `let` initialised by a literal
/// has the literal's kind. An integer is never `&str`, a float is never
/// `u8`, and a string literal is never `u32`.
#[test]
fn a_literal_kind_outside_the_owner_argument_is_not_a_direct_call() -> Result<(), String> {
    for (owner, body) in [
        (
            "impl From<&str> for Cents::from",
            "assert_eq!(Cents::from(2), Cents(200));",
        ),
        (
            "impl From<&str> for Cents::from",
            "let n = 2; assert_eq!(Cents::from(n), Cents(200));",
        ),
        (
            "impl From<&str> for Cents::from",
            "let n = 2u32; assert_eq!(Cents::from(n), Cents(200));",
        ),
        (
            "impl From<&str> for Cents::from",
            "let mut n = 0x2; n += 1; assert_eq!(Cents::from(n), Cents(300));",
        ),
        (
            "impl From<&str> for Cents::from",
            "assert_eq!(Cents::from( 2), Cents(200));",
        ),
        (
            "impl From<&str> for Cents::from",
            "assert_eq!(Cents::from(\n    2,\n), Cents(200));",
        ),
        (
            "impl From<u32> for Cents::from",
            r#"let s = "abc"; assert_eq!(Cents::from(s), Cents(6));"#,
        ),
    ] {
        assert!(!direct(CENTS, owner, body)?, "{owner} <- {body}");
    }
    for body in [
        "let b = Bar(2); assert_eq!(b.scale(2.0), 6);",
        "let b = Bar(2); assert_eq!(b.scale(1e3), 2002);",
        "let b = Bar(2); let by = 2.0; assert_eq!(b.scale(by), 6);",
    ] {
        assert!(
            !direct(SCALE, "impl Scale<u8> for Bar::scale", body)?,
            "{body}"
        );
    }
    Ok(())
}

/// The literal-kind reading keeps the direct call whenever the kind fits
/// the owner's argument, the binding is rebound or shadowed, or the
/// literal is only part of the argument.
#[test]
fn a_literal_kind_that_fits_the_owner_or_is_unread_keeps_the_direct_call() -> Result<(), String> {
    let owner = "impl From<&str> for Cents::from";
    for body in [
        r#"let s = "abc"; assert_eq!(Cents::from(s), Cents(6));"#,
        r#"let n = 2; let n = "ab"; assert_eq!(Cents::from(n), Cents(5));"#,
        r#"let n = 2; let f = |n: &str| Cents::from(n); assert_eq!(f("ab"), Cents(5)); assert_eq!(n, 2);"#,
        r#"let x = 1u32; assert_eq!(Cents::from(2 + x), Cents(300)); assert_eq!(Cents::from("ab"), Cents(5));"#,
        // A destructuring `let` rebinds the name after the plain one.
        r#"let n = 2; let (n,) = ("ab",); assert_eq!(Cents::from(n), Cents(5));"#,
        r#"let n = 2; let [n] = ["ab"]; assert_eq!(Cents::from(n), Cents(5));"#,
    ] {
        assert!(!refused(CENTS, owner, body)?, "{body}");
    }
    for body in [
        "let b = Bar(2); assert_eq!(b.scale(2), 5);",
        "let b = Bar(2); let by = 2; assert_eq!(b.scale(by), 5);",
    ] {
        assert!(
            !refused(SCALE, "impl Scale<u8> for Bar::scale", body)?,
            "{body}"
        );
    }
    // An unsuffixed `2` defaults to `i32`, which is `Count`: the owner
    // may run, so a non-primitive owner argument is not ruled out.
    const ALIASED: &str = "pub type Count = i32;\n#[derive(Debug, PartialEq)]\npub struct Cents(pub i64);\n\
            impl From<Count> for Cents {\n    fn from(v: Count) -> Self { Cents(v as i64 + 1) }\n}\n\
            impl From<u64> for Cents {\n    fn from(v: u64) -> Self { Cents(v as i64) }\n}\n";
    for body in [
        "assert_eq!(Cents::from(2), Cents(3));",
        "let n = 2; assert_eq!(Cents::from(n), Cents(3));",
    ] {
        assert!(
            !refused(ALIASED, "impl From<Count> for Cents::from", body)?,
            "{body}"
        );
    }
    assert!(refused(
        ALIASED,
        "impl From<Count> for Cents::from",
        "assert_eq!(Cents::from(2u64), Cents(2));"
    )?);
    // An imported alias with a primitive's name is not the primitive.
    const IMPORTED: &str = "pub mod aliases { pub type u8 = f64; }\nuse aliases::u8;\npub trait Scale<T> { fn scale(&self, by: T) -> u32; }\npub struct Bar(pub u32);\n\
            impl Scale<u8> for Bar {\n    fn scale(&self, by: u8) -> u32 { (self.0 as f64 * by) as u32 + 1 }\n}\n\
            impl Scale<f32> for Bar {\n    fn scale(&self, by: f32) -> u32 { (self.0 as f32 * by) as u32 + 2 }\n}\n";
    assert!(!refused(
        IMPORTED,
        "impl Scale<u8> for Bar::scale",
        "let b = Bar(2); let by = 2.0; let _: f64 = by; assert_eq!(b.scale(by), 5);"
    )?);
    // A glob import from another file may bring in an alias with a
    // primitive's name, so the name is not read as the primitive.
    const GLOB: &str = "mod aliases;\nuse aliases::*;\npub trait Scale<T> { fn scale(&self, by: T) -> u32; }\npub struct Bar(pub u32);\n\
            impl Scale<u8> for Bar {\n    fn scale(&self, by: u8) -> u32 { (self.0 as f64 * by) as u32 + 1 }\n}\n\
            impl Scale<f32> for Bar {\n    fn scale(&self, by: f32) -> u32 { (self.0 as f32 * by) as u32 + 2 }\n}\n";
    assert!(!refused(
        GLOB,
        "impl Scale<u8> for Bar::scale",
        "let b = Bar(2); let by = 2.0; let _: f64 = by; assert_eq!(b.scale(by), 5);"
    )?);
    // A path spelling a primitive's name is not the primitive.
    const QUALIFIED: &str = "pub mod aliases { pub type u8 = f64; }\npub trait Scale<T> { fn scale(&self, by: T) -> u32; }\npub struct Bar(pub u32);\n\
            impl Scale<aliases::u8> for Bar {\n    fn scale(&self, by: aliases::u8) -> u32 { (self.0 as f64 * by) as u32 + 1 }\n}\n\
            impl Scale<f32> for Bar {\n    fn scale(&self, by: f32) -> u32 { (self.0 as f32 * by) as u32 + 2 }\n}\n";
    assert!(!refused(
        QUALIFIED,
        "impl Scale<aliases::u8> for Bar::scale",
        "let b = Bar(2); let by = 2.0; let _: f64 = by; assert_eq!(b.scale(by), 5);"
    )?);
    Ok(())
}

#[test]
fn file_rebinds_name_reads_declarations_and_imports() {
    for (source, owner_line, expected) in [
        ("impl Scale<u8> for Bar {}", 1, false),
        ("type u8 = f64;", 1, true),
        ("pub struct str;", 1, true),
        ("use aliases::u8;", 1, true),
        ("use aliases::{u8, i32};", 1, true),
        ("use aliases::f32 as u8;", 1, true),
        ("use aliases::other; fn f(x: u8) {}", 1, false),
        ("// type u8 = f64;\nfn f(x: u8) {}", 2, false),
        ("let s = \"use u8\"; fn f(x: u8) {}", 1, false),
        ("fn u8_count() {}", 1, false),
        ("use aliases::*;\nimpl Scale<u8> for Bar {}", 2, true),
        (
            "use aliases::{*, other};\nimpl Scale<u8> for Bar {}",
            2,
            true,
        ),
        (
            "use aliases::{other, inner::*};\nimpl Scale<u8> for Bar {}",
            2,
            true,
        ),
        // A glob in the owner's own module counts.
        (
            "mod m {\n    use super::*;\n    impl Scale<u8> for Bar {}\n}",
            3,
            true,
        ),
        // A glob in another module, before or after the owner, does not.
        (
            "impl Scale<u8> for Bar {}\nmod tests {\n    use super::*;\n}\n",
            1,
            false,
        ),
        (
            "mod other { use aliases::*; }\nimpl Scale<u8> for Bar {}",
            2,
            false,
        ),
        // A module opened on the owner's line may enclose it.
        (
            "mod m { use aliases::*; impl Scale<u8> for Bar {} }",
            1,
            true,
        ),
        (
            "mod tests { use super::*; }\nimpl Scale<u8> for Bar {}",
            2,
            false,
        ),
        (
            "mod tests;\nuse aliases::*;\nimpl Scale<u8> for Bar {}",
            3,
            true,
        ),
        ("fn f(x: &mut u8, y: u8) { *x = 2 * y; }", 1, false),
        ("fn f(x: &mut u8) { let a = (1, *x); }", 1, false),
    ] {
        assert_eq!(
            file_rebinds_name(source, "u8", owner_line)
                || file_rebinds_name(source, "str", owner_line),
            expected,
            "{source}"
        );
    }
}

#[test]
fn literal_kind_reads_one_whole_literal() {
    for (expr, expected) in [
        ("2", Some(LiteralKind::Integer)),
        ("1_000", Some(LiteralKind::Integer)),
        ("-3", Some(LiteralKind::Integer)),
        ("0xff", Some(LiteralKind::Integer)),
        ("0x1f32", Some(LiteralKind::Integer)),
        ("2u32", Some(LiteralKind::Exact("u32"))),
        ("2.5f32", Some(LiteralKind::Exact("f32"))),
        ("2.0", Some(LiteralKind::Float)),
        ("2.", Some(LiteralKind::Float)),
        ("1e3", Some(LiteralKind::Float)),
        ("1.5e-3", Some(LiteralKind::Float)),
        (" 2 ;", Some(LiteralKind::Integer)),
        ("\"abc\"", Some(LiteralKind::Str)),
        ("\"a\";", Some(LiteralKind::Str)),
        ("\"a\".len()", None),
        ("\"a\" .to_owned() + \"b\"", None),
        ("2.max(1)", None),
        ("2.0.max(1.0)", None),
        ("2 + x", None),
        ("1..3", None),
        ("x", None),
        ("", None),
    ] {
        let masked = mask_comments_and_strings(expr);
        assert_eq!(literal_kind(&masked, expr), expected, "{expr:?}");
    }
}

/// The same fixtures keep the direct call when a call passes the owner's
/// own argument type, alone or beside a sibling call.
#[test]
fn a_call_typed_as_the_owner_argument_stays_a_direct_call() -> Result<(), String> {
    for (owner, body) in [
        (
            "impl From<u32> for Cents::from",
            "assert_eq!(Cents::from(2u32), Cents(200));",
        ),
        (
            "impl From<&str> for Cents::from",
            r#"assert_eq!(Cents::from("abc"), Cents(6));"#,
        ),
        (
            "impl From<u32> for Cents::from",
            r#"assert_eq!(Cents::from("abc"), Cents(6)); assert_eq!(Cents::from(2u32), Cents(200));"#,
        ),
        (
            "impl From<&str> for Cents::from",
            r#"assert_eq!(Cents::from(2u32), Cents(200)); assert_eq!(Cents::from("abc"), Cents(6));"#,
        ),
    ] {
        assert!(direct(CENTS, owner, body)?, "{owner} <- {body}");
    }
    for (owner, body) in [
        (
            "impl Scale<u8> for Bar::scale",
            "let b = Bar(2); assert_eq!(b.scale(2u8), 5);",
        ),
        (
            "impl Scale<f32> for Bar::scale",
            "let b = Bar(2); assert_eq!(b.scale(2.0f32), 6);",
        ),
    ] {
        assert!(direct(SCALE, owner, body)?, "{owner} <- {body}");
    }
    Ok(())
}

/// Whether this reading alone refuses the fixture's one test for the
/// owner whose symbol id ends in `owner_suffix`.
fn refused(production: &str, owner_suffix: &str, test_body: &str) -> Result<bool, String> {
    let index = parsed_index(production, test_body)?;
    let functions = index.functions();
    let owner = functions
        .iter()
        .find(|function| function.id.0.ends_with(owner_suffix))
        .ok_or_else(|| format!("owner `{owner_suffix}` indexed"))?;
    let tests = index.tests();
    let test = tests.iter().next().ok_or("test indexed")?;
    Ok(every_call_selects_generic_sibling(test, owner, &index))
}

/// An argument whose type the test does not write and an unnamed route
/// keep the relation the caller already had: nothing here turns an
/// unreadable call into a gap.
#[test]
fn an_unreadable_call_keeps_the_direct_call() -> Result<(), String> {
    for body in [
        // Inferred: an unsuffixed integer literal, bare or bound, may be
        // the owner's own `u32`.
        "assert_eq!(Cents::from(2), Cents(200));",
        "let n = 2; assert_eq!(Cents::from(n), Cents(200));",
        // A binding initialised by a call names no type.
        "let n = u32::default(); assert_eq!(Cents::from(n), Cents(0));",
        // A larger expression that only starts or ends with a literal.
        r#"assert_eq!(Cents::from("abc".len() as u32), Cents(300));"#,
        r#"assert_eq!(Cents::from(if true { "a" } else { "b" }), Cents(4));"#,
        // `into` and `?` run `from` without naming it.
        r#"let c: Cents = 2u32.into(); assert_eq!(c, Cents(200)); assert_eq!(Cents::from("abc"), Cents(6));"#,
        r#"let r: Result<u32, ()> = (|| { let v = Ok::<u32, ()>(2)?; Ok(v) })(); assert_eq!(Cents::from("abc"), Cents(6)); assert!(r.is_ok());"#,
    ] {
        assert!(
            direct(CENTS, "impl From<u32> for Cents::from", body)?,
            "{body}"
        );
    }
    // `Trait::name(value, arg)` puts the receiver first, and a binding
    // of a computed value needs inference.
    for body in [
        "let b = Bar(2); assert_eq!(Scale::scale(&b, 2.0f32), 6);",
        "let b = Bar(2); let by = 1.0 + 1.0; assert_eq!(b.scale(by), 6);",
    ] {
        assert!(
            !refused(SCALE, "impl Scale<u8> for Bar::scale", body)?,
            "{body}"
        );
    }
    Ok(())
}

/// A mention that is not a call in the read spelling leaves the answer to
/// the caller: a function reference, a method spelling of an associated
/// function, a turbofish, a nested `fn` of the name, and no mention at
/// all. The control is the same owner with a readable sibling call.
#[test]
fn a_mention_that_is_not_a_readable_call_is_not_refused() -> Result<(), String> {
    let owner = "impl From<u32> for Cents::from";
    for body in [
        r#"let all: Vec<Cents> = ["a"].into_iter().map(Cents::from).collect(); assert_eq!(all.len(), 1);"#,
        r#"let all: Vec<Cents> = ["a"].into_iter().map(Cents::from).collect(); assert_eq!(Cents::from("abc"), all[0]);"#,
        r#"assert_eq!(Cents(6), "abc".from("abc"));"#,
        r#"assert_eq!(<Cents as From<&str>>::from::<>("abc"), Cents(6));"#,
        r#"fn from(v: &str) -> Cents { Cents(v.len() as u64) } assert_eq!(from("abc"), Cents(3));"#,
        "assert_eq!(Cents(6), Cents(6));",
    ] {
        assert!(!refused(CENTS, owner, body)?, "{body}");
    }
    assert!(refused(
        CENTS,
        owner,
        r#"assert_eq!(Cents::from("abc"), Cents(6));"#
    )?);
    Ok(())
}

/// The reading needs the trait argument to be the first parameter's type
/// in a non-generic impl and function, a sibling whose head differs from
/// the owner's, and a method syntax does not run unnamed.
#[test]
fn a_shape_whose_argument_is_not_the_selector_keeps_the_direct_call() -> Result<(), String> {
    // The trait argument is the return type; the first parameter is `u32`
    // in both impls, so the argument selects nothing.
    let returns = "pub trait Convert<T> { fn convert(&self, scale: u32) -> T; }\npub struct Bar(pub u32);\n\
            impl Convert<u32> for Bar {\n    fn convert(&self, scale: u32) -> u32 { self.0 * scale }\n}\n\
            impl Convert<f64> for Bar {\n    fn convert(&self, scale: u32) -> f64 { (self.0 * scale) as f64 }\n}\n";
    assert!(direct(
        returns,
        "impl Convert<f64> for Bar::convert",
        "let b = Bar(2); let f: f64 = b.convert(2u32); assert_eq!(f, 4.0);",
    )?);
    // `From<Foo>` beside `From<&Foo>`: the dropped reference is the only
    // difference.
    let by_ref = "pub struct Foo(pub u64);\npub struct Cents(pub u64);\n\
            impl From<Foo> for Cents {\n    fn from(v: Foo) -> Self { Cents(v.0) }\n}\n\
            impl From<&Foo> for Cents {\n    fn from(v: &Foo) -> Self { Cents(v.0 + 1) }\n}\n";
    assert!(direct(
        by_ref,
        "impl From<&Foo> for Cents::from",
        "assert_eq!(Cents::from(Foo(1)).0, 1);",
    )?);
    // A generic owner impl: `T` is not a type a call-site value names.
    let generic = "pub trait Scale<T> { fn scale(&self, by: T) -> u32; }\npub struct Bar<K>(pub K);\n\
            impl<T: Copy> Scale<T> for Bar<u8> {\n    fn scale(&self, _by: T) -> u32 { 1 }\n}\n\
            impl Scale<f32> for Bar<u16> {\n    fn scale(&self, _by: f32) -> u32 { 2 }\n}\n";
    assert!(direct(
        generic,
        "impl Scale<T> for Bar<u8>::scale",
        "let b = Bar(2u8); assert_eq!(b.scale(2.0f32), 1);",
    )?);
    // A borrowed argument can reach a reference parameter by deref
    // coercion, so it does not name the sibling.
    let coerced = "pub struct Name(pub u64);\n\
            impl From<&str> for Name {\n    fn from(v: &str) -> Self { Name(v.len() as u64) }\n}\n\
            impl From<String> for Name {\n    fn from(v: String) -> Self { Name(v.len() as u64 + 1) }\n}\n";
    assert!(direct(
        coerced,
        "impl From<&str> for Name::from",
        "let s: String = String::new(); assert_eq!(Name::from(&s).0, 0);",
    )?);
    Ok(())
}

const METERS: &str = "use std::ops::{Add, AddAssign};\n#[derive(Debug, PartialEq, Clone, Copy)]\npub struct Meters(pub u32);\n\
        impl Add<u32> for Meters {\n    type Output = Meters;\n    fn add(self, rhs: u32) -> Meters { Meters(self.0 + rhs) }\n}\n\
        impl Add<Meters> for Meters {\n    type Output = Meters;\n    fn add(self, rhs: Meters) -> Meters { Meters(self.0 + rhs.0 + 1) }\n}\n\
        impl AddAssign<u32> for Meters {\n    fn add_assign(&mut self, rhs: u32) { self.0 += rhs; }\n}\n\
        impl AddAssign<Meters> for Meters {\n    fn add_assign(&mut self, rhs: Meters) { self.0 += rhs.0 + 1; }\n}\n";

/// #14074, operator shape: an operator trait method called by name is
/// read like any trait method when the test has no operator token (or
/// `sum` for `add`) that could run it unnamed.
#[test]
fn a_named_operator_call_typed_as_the_sibling_is_not_a_direct_call() -> Result<(), String> {
    for (owner, body) in [
        (
            "impl Add<u32> for Meters::add",
            "let m = Meters(1); assert_eq!(m.add(Meters(2)), Meters(4));",
        ),
        (
            "impl Add<Meters> for Meters::add",
            "let m = Meters(1); assert_eq!(m.add(2u32), Meters(3));",
        ),
        (
            "impl AddAssign<Meters> for Meters::add_assign",
            "let mut m = Meters(1); m.add_assign(2u32); assert_eq!(m, Meters(3));",
        ),
    ] {
        assert!(!direct(METERS, owner, body)?, "{owner} <- {body}");
    }
    Ok(())
}

/// The operator token, or `sum`, may run the owner unnamed, so the
/// direct call stands; so does a call passing the owner's own type.
#[test]
fn an_operator_reachable_unnamed_or_typed_as_the_owner_keeps_the_direct_call() -> Result<(), String>
{
    for (owner, body) in [
        (
            "impl Add<u32> for Meters::add",
            "let m = Meters(1); assert_eq!(m.add(Meters(2)), m + 3u32);",
        ),
        (
            "impl Add<u32> for Meters::add",
            "let m = Meters(1); let s: Meters = [m].into_iter().sum(); assert_eq!(m.add(Meters(2)), s);",
        ),
        (
            "impl AddAssign<u32> for Meters::add_assign",
            "let mut m = Meters(1); m.add_assign(Meters(2)); m += 1u32; assert_eq!(m, Meters(5));",
        ),
        (
            "impl Add<u32> for Meters::add",
            "let m = Meters(1); assert_eq!(m.add(2u32), Meters(3));",
        ),
    ] {
        assert!(direct(METERS, owner, body)?, "{owner} <- {body}");
    }
    Ok(())
}

/// A same-named impl on another type is not a sibling: this reading has
/// nothing to say about it.
#[test]
fn an_impl_of_the_trait_on_another_type_is_not_a_sibling() -> Result<(), String> {
    let production = "pub struct Cents(pub u64);\npub struct Dollars(pub u64);\n\
            impl From<&str> for Cents {\n    fn from(v: &str) -> Self { Cents(v.len() as u64) }\n}\n\
            impl From<u32> for Dollars {\n    fn from(v: u32) -> Self { Dollars(v as u64) }\n}\n";
    let mut index = parsed_index(production, "assert_eq!(Dollars::from(2u32).0, 2);")?;
    // A second file's `Cents` is another type of the same name: its
    // `From<u32>` is not a sibling of this file's `From<&str>` either.
    let other = "pub struct Cents(pub u64);\n\
            impl From<u32> for Cents {\n    fn from(v: u32) -> Self { Cents(v as u64) }\n}\n";
    let other_path = Path::new("src/other.rs");
    let other_facts = RaRustSyntaxAdapter.summarize_file(other_path, other)?;
    index.extend_functions(other_facts.functions.iter().cloned());
    index.insert_file_only(PathBuf::from(other_path), other_facts);
    let functions = index.functions();
    let owner = functions
        .iter()
        .find(|function| function.id.0.ends_with("impl From<&str> for Cents::from"))
        .ok_or("owner indexed")?;
    let indexed = functions
        .iter()
        .filter(|function| function.name == "from")
        .count();
    assert_eq!(indexed, 3, "all three `from` impls are indexed");
    let tests = index.tests();
    let test = tests.iter().next().ok_or("test indexed")?;
    assert!(!every_call_selects_generic_sibling(test, owner, &index));
    Ok(())
}

#[test]
fn sole_trait_argument_reads_exactly_one_type_argument() {
    for (path, expected) in [
        ("From<u32>", Some("u32")),
        ("From< &'a str >", Some("&'a str")),
        ("convert::From<Vec<u8>>", Some("Vec<u8>")),
        ("Scale<(u8, u8)>", Some("(u8, u8)")),
        ("Render", None),
        ("Pair<u8, u16>", None),
        ("Iterator<Item = u8>", None),
        ("From<u32", None),
    ] {
        assert_eq!(sole_trait_argument(path), expected, "{path}");
    }
}

#[test]
fn selecting_type_head_reads_only_a_plain_path_behind_one_reference() {
    for (ty, expected) in [
        ("u32", Some("u32")),
        ("&str", Some("str")),
        ("&'static str", Some("str")),
        ("&'a mut Meters", Some("Meters")),
        ("& mut Meters", Some("Meters")),
        ("units::Meters", Some("Meters")),
        ("Vec<u8>", None),
        ("&&str", None),
        ("(u8, u8)", None),
        ("[u8]", None),
        ("&[u8]", None),
        ("*const u8", None),
        ("dyn Shape", None),
        ("&dyn Shape", None),
        ("impl Shape", None),
        ("", None),
    ] {
        assert_eq!(selecting_type_head(ty).as_deref(), expected, "{ty}");
    }
}

#[test]
fn unnamed_routes_are_read_per_method_name() {
    assert!(has_unnamed_route("from", "let c: Cents = 2u32.into();"));
    assert!(has_unnamed_route("from", "let c = parse(x)?;"));
    assert!(!has_unnamed_route("from", "let c = Cents::from(2u32);"));
    // `into` inside a longer identifier is not the conversion.
    assert!(!has_unnamed_route(
        "from",
        "let c = Cents::from(into_cents);"
    ));
    assert!(has_unnamed_route(
        "try_from",
        "let c: Cents = 2u32.try_into().unwrap();"
    ));
    assert!(!has_unnamed_route(
        "try_from",
        "let c = Cents::try_from(2u32);"
    ));
    // A method syntax runs unnamed is never read here.
    assert!(has_unnamed_route("eq", "assert!(a.eq(&b));"));
    assert!(has_unnamed_route("neg", "let m = a.neg();"));
    assert!(has_unnamed_route("index", "let m = a.index(0u8);"));
    assert!(!has_unnamed_route("scale", "let m = a.scale(2u8);"));
}

#[test]
fn a_binary_operator_is_reached_unnamed_only_through_its_token() {
    for (name, by_name, unnamed) in [
        ("add", "let m = a.add(2u32);", "let m = a + b;"),
        (
            "add",
            "let m = a.add(2u32);",
            "let m: Meters = all.into_iter().sum();",
        ),
        ("add_assign", "a.add_assign(2u32);", "a += b;"),
        ("sub", "let m = a.sub(2u32);", "let m = a - b;"),
        ("sub", "let m = a.sub(2u32);", "let m = a.sub(-2i32);"),
        (
            "mul",
            "let m = a.mul(2u32);",
            "let m: Meters = all.iter().copied().product();",
        ),
        ("div", "let m = a.div(2u32);", "let m = a / b;"),
        ("rem", "let m = a.rem(2u32);", "let m = a % b;"),
        ("bitand", "let m = a.bitand(2u32);", "let m = a.bitand(&b);"),
        ("bitor", "let m = a.bitor(2u32);", "let f = |x| x;"),
        ("bitxor", "let m = a.bitxor(2u32);", "let m = a ^ b;"),
        ("shl", "let m = a.shl(2u32);", "let m = a << 2u32;"),
        (
            "shr",
            "let m = a.shr(2u32);",
            "let v: Vec<Vec<u8>> = Vec::new();",
        ),
    ] {
        assert!(!has_unnamed_route(name, by_name), "{name}: {by_name}");
        assert!(has_unnamed_route(name, unnamed), "{name}: {unnamed}");
    }
    // `sum` inside a longer identifier is not the iterator method.
    assert!(!has_unnamed_route("add", "let checksum = a.add(2u32);"));
}
