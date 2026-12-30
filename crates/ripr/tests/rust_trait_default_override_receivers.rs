//! #15752 residuals: a changed trait default `Shape::area` gets no direct
//! owner credit from a call that runs the overriding `Square::area`.
//!
//! - `let area = s.area();`: a local named like the method used to turn the
//!   override check off, because any non-call mention of the name did. A
//!   bare, uncalled mention cannot name a trait method, so it is ignored.
//! - `v[0].area()` and `h.s.area()` in a test that spells `dyn Shape`: the
//!   element or field may hold any boxed `Shape`, including `Square`, so the
//!   call may run the override.
//!
//! - `let s = mk();` where `mk` declares `-> Box<dyn Shape>` or `-> impl
//!   Shape`: the factory hides the value's type, so the call may run the
//!   override.
//! - a same-file assertion helper `fn check(s: &dyn Shape)` or
//!   `fn check(s: &Square)` holding the only call: the helper's call is the
//!   test's call, read the way a call in the test body is.
//! - `let s = Circle(3); s.area();` followed by a shadowing
//!   `let s: Box<dyn Shape>`: only the binding live at the call is read, so
//!   the first call keeps its credit.
//! - `let s = Box::new(Square(3));` with no `dyn`, a trait-qualified
//!   `Shape::area(&*s)`, and a method-call factory `Factory.make()`: each
//!   reaches `Square`'s override.
//! - the same reach through an annotated `Box<Square>` or `Box<_>`, a
//!   std path or turbofish constructor, `Rc::new`, a block initializer, a
//!   moved (`let t = s`) or borrowed (`let r = &b`) local, and the
//!   qualified calls `<dyn Shape>::area(&*s)`, `Shape::area(s.as_ref())`
//!   and `Shape::area(&*v[0])`.
//! - a move chain past the hop limit, a block tail (`{ s }`, `{ ..; s }`),
//!   a clone, a block initializer holding statements, and an indexed
//!   element, field or closure parameter of a test that names `Square`.
//! - a block tail naming a `let` inside the block that shadows an outer
//!   one, chained clones, a tuple field, a method-call receiver, and a
//!   local bound by a workspace function or method (`clone` included)
//!   declared to return `Square`.
//! - #17310: an enum variant of an overriding enum, a `const` or `static` of
//!   the override type, a `use .. as` or `type` alias of it, a lowercase
//!   variant pattern, a factory declared to return an alias, a `Deref`
//!   holder, a trait-level generic or projected return, and an unboxed move
//!   or block tail.
//!
//! The controls call a type that keeps the default, so their credit stays.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

const LIB_BASE: &str = "pub trait Shape {\n    fn area(&self) -> u32 { self.base() * 2 }\n    fn base(&self) -> u32;\n}\npub struct Square(pub u32);\nimpl Shape for Square {\n    fn base(&self) -> u32 { self.0 }\n    fn area(&self) -> u32 { 7 }\n}\npub struct Circle(pub u32);\nimpl Shape for Circle {\n    fn base(&self) -> u32 { self.0 }\n}\n";

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

fn write(root: &Path, file: &str, text: &str) -> Result<(), String> {
    let path = root.join(file);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("create {file}: {error}"))?;
    }
    std::fs::write(&path, text).map_err(|error| format!("write {file}: {error}"))
}

/// A crate whose head commit changes the `Shape::area` default, with
/// `test_body` as its only integration test.
fn materialize(test_body: &str) -> Result<(TempDirGuard, PathBuf), String> {
    materialize_with_lib("", test_body)
}

/// As [`materialize`], with `lib_items` appended to the library source of
/// both commits: impls on `Square` or `Circle` of a foreign trait such as
/// `Clone`, or inherent impls, compile only in the crate that declares them.
fn materialize_with_lib(
    lib_items: &str,
    test_body: &str,
) -> Result<(TempDirGuard, PathBuf), String> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-trait-default-override-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let guard = TempDirGuard(root.clone());
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"shapes\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(&root, "src/lib.rs", &format!("{LIB_BASE}{lib_items}"))?;
    write(&root, "tests/area.rs", test_body)?;
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    // Only the commits need identity and signing settings. Pass them directly
    // to avoid three extra Git processes per receiver fixture.
    let commit_all = |message: &str| {
        fixture_git_ok(&root, &["add", "-A"])?;
        fixture_git_ok(
            &root,
            &[
                "-c",
                "user.name=fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                message,
            ],
        )
    };
    commit_all("base")?;
    write(
        &root,
        "src/lib.rs",
        &format!(
            "{}{lib_items}",
            LIB_BASE.replace("self.base() * 2 }", "self.base() * 2 + 1 }")
        ),
    )?;
    commit_all("head")?;
    Ok((guard, root))
}

/// `(test name, relation_reason)` for every related test of the finding.
fn relations(root: &Path) -> Result<Vec<(String, String)>, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--base", "HEAD~1", "--format", "json"])
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "check failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let json: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|error| format!("JSON: {error}"))?;
    let finding = json["findings"]
        .as_array()
        .and_then(|findings| findings.first())
        .ok_or_else(|| format!("no finding: {json}"))?;
    Ok(finding["related_tests"]
        .as_array()
        .ok_or_else(|| format!("no related tests: {finding}"))?
        .iter()
        .map(|test| {
            (
                test["name"].as_str().unwrap_or_default().to_string(),
                test["relation_reason"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            )
        })
        .collect())
}

fn assert_no_direct_credit(test_body: &str) -> Result<(), String> {
    assert_no_direct_credit_with_lib("", test_body)
}

/// As [`assert_no_direct_credit`], with `lib_items` in the library.
fn assert_no_direct_credit_with_lib(lib_items: &str, test_body: &str) -> Result<(), String> {
    let (_guard, root) = materialize_with_lib(lib_items, test_body)?;
    let rows = relations(&root)?;
    if rows.is_empty() || rows.iter().any(|(_, reason)| reason == "direct_owner_call") {
        return Err(format!(
            "an overriding call must not be a direct owner call: {rows:?}"
        ));
    }
    Ok(())
}

/// Every related row of the finding is a direct owner call.
fn assert_direct_credit(test_body: &str) -> Result<(), String> {
    assert_direct_credit_with_lib("", test_body)
}

/// As [`assert_direct_credit`], with `lib_items` in the library.
fn assert_direct_credit_with_lib(lib_items: &str, test_body: &str) -> Result<(), String> {
    let (_guard, root) = materialize_with_lib(lib_items, test_body)?;
    let rows = relations(&root)?;
    if rows.is_empty() || rows.iter().any(|(_, reason)| reason != "direct_owner_call") {
        return Err(format!(
            "a call that runs the default must keep direct credit: {rows:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_local_named_like_the_method_keeps_the_override_check() -> Result<(), String> {
    assert_no_direct_credit(
        "use shapes::{Shape, Square};\n#[test]\nfn square_area_local() {\n    let s = Square(3);\n    let area = s.area();\n    assert_eq!(area, 7);\n    assert!(area != 8);\n}\n",
    )
}

#[test]
fn an_indexed_trait_object_element_may_run_the_override() -> Result<(), String> {
    assert_no_direct_credit(
        "use shapes::{Shape, Square};\n#[test]\nfn square_area_indexed() {\n    let v: Vec<Box<dyn Shape>> = vec![Box::new(Square(3))];\n    assert_eq!(v[0].area(), 7);\n}\n",
    )
}

#[test]
fn a_trait_object_field_may_run_the_override() -> Result<(), String> {
    assert_no_direct_credit(
        "use shapes::{Shape, Square};\nstruct Holder { s: Box<dyn Shape> }\n#[test]\nfn square_area_field() {\n    let h = Holder { s: Box::new(Square(3)) as Box<dyn Shape> };\n    assert_eq!(h.s.area(), 7);\n}\n",
    )
}

/// Control: `Circle` keeps the default, so a call on it still runs the
/// changed body, even with a local named like the method.
#[test]
fn a_call_on_a_type_that_keeps_the_default_keeps_direct_credit() -> Result<(), String> {
    let (_guard, root) = materialize(
        "use shapes::{Circle, Shape};\n#[test]\nfn circle_area_local() {\n    let c = Circle(3);\n    let area = c.area();\n    assert_eq!(area, 7);\n}\n",
    )?;
    let rows = relations(&root)?;
    if rows
        != [(
            "circle_area_local".to_string(),
            "direct_owner_call".to_string(),
        )]
    {
        return Err(format!(
            "a non-overriding call must keep direct credit: {rows:?}"
        ));
    }
    Ok(())
}

/// Control: `0..c.area()` is a range over a plain local, not a field access.
/// A `Box<dyn Shape>` holding the non-overriding `Circle` keeps direct credit.
#[test]
fn a_range_over_a_boxed_local_is_not_a_field_receiver() -> Result<(), String> {
    let (_guard, root) = materialize(
        "use shapes::{Circle, Shape};\n#[test]\nfn circle_area_range() {\n    let c: Box<dyn Shape> = Box::new(Circle(3));\n    let span = 0..c.area();\n    assert_eq!(span.end, 7);\n}\n",
    )?;
    let rows = relations(&root)?;
    if rows
        != [(
            "circle_area_range".to_string(),
            "direct_owner_call".to_string(),
        )]
    {
        return Err(format!(
            "a boxed non-overriding local must keep direct credit: {rows:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_factory_returning_a_trait_object_may_run_the_override() -> Result<(), String> {
    assert_no_direct_credit(
        "use shapes::{Shape, Square};\nfn mk() -> Box<dyn Shape> { Box::new(Square(3)) }\n#[test]\nfn square_area_factory() {\n    let s = mk();\n    assert_eq!(s.area(), 7);\n}\n",
    )
}

#[test]
fn an_unwrapped_factory_trait_object_may_run_the_override() -> Result<(), String> {
    assert_no_direct_credit(
        "use shapes::{Shape, Square};\nfn mk() -> Option<Box<dyn Shape>> { Some(Box::new(Square(3))) }\n#[test]\nfn square_area_factory_unwrap() {\n    let s = mk().unwrap();\n    assert_eq!(s.area(), 7);\n}\n",
    )
}

#[test]
fn a_factory_returning_impl_trait_may_run_the_override() -> Result<(), String> {
    assert_no_direct_credit(
        "use shapes::{Shape, Square};\nfn mk() -> impl Shape { Square(3) }\n#[test]\nfn square_area_opaque() {\n    let s = mk();\n    assert_eq!(s.area(), 7);\n}\n",
    )
}

#[test]
fn a_trait_object_helper_parameter_may_run_the_override() -> Result<(), String> {
    assert_no_direct_credit(
        "use shapes::{Shape, Square};\nfn check(s: &dyn Shape) {\n    assert_eq!(s.area(), 7);\n}\n#[test]\nfn square_area_dyn_helper() {\n    check(&Square(3));\n}\n",
    )
}

#[test]
fn a_helper_parameter_of_the_overriding_type_runs_the_override() -> Result<(), String> {
    assert_no_direct_credit(
        "use shapes::{Shape, Square};\nfn check(s: &Square) {\n    assert_eq!(s.area(), 7);\n}\n#[test]\nfn square_area_helper() {\n    check(&Square(3));\n}\n",
    )
}

/// Main refused this test: the later `dyn` binding stood for the earlier
/// `Circle` call too.
#[test]
fn a_concrete_binding_shadowed_by_a_trait_object_keeps_credit() -> Result<(), String> {
    assert_direct_credit(
        "use shapes::{Circle, Shape, Square};\n#[test]\nfn circle_then_square() {\n    let s = Circle(3);\n    assert_eq!(s.area(), 7);\n    let s: Box<dyn Shape> = Box::new(Square(3));\n    assert_eq!(s.area(), 7);\n}\n",
    )
}

/// Main refused this test: it read the body's `Square` call and never the
/// helper's `Circle` call, which runs the default.
#[test]
fn a_helper_call_that_runs_the_default_keeps_credit() -> Result<(), String> {
    assert_direct_credit(
        "use shapes::{Circle, Shape, Square};\nfn check(c: &Circle) {\n    assert_eq!(c.area(), 7);\n}\n#[test]\nfn circle_helper_and_square() {\n    check(&Circle(3));\n    assert_eq!(Square(3).area(), 7);\n}\n",
    )
}

/// Control: a factory that returns the concrete `Circle` keeps the default.
#[test]
fn a_factory_returning_a_concrete_default_type_keeps_credit() -> Result<(), String> {
    assert_direct_credit(
        "use shapes::{Circle, Shape};\nfn mk() -> Circle { Circle(3) }\n#[test]\nfn circle_area_factory() {\n    let s = mk();\n    assert_eq!(s.area(), 7);\n}\n",
    )
}

/// Control: a helper typed on `Circle` keeps the default.
#[test]
fn a_helper_parameter_of_a_default_type_keeps_credit() -> Result<(), String> {
    assert_direct_credit(
        "use shapes::{Circle, Shape};\nfn check(c: &Circle) {\n    assert_eq!(c.area(), 7);\n}\n#[test]\nfn circle_area_helper() {\n    check(&Circle(3));\n}\n",
    )
}

/// Control: `let s = s;` carries the boxed `Square` forward, so the live
/// binding is not read alone and the call stays refused.
#[test]
fn a_rebinding_of_the_trait_object_stays_refused() -> Result<(), String> {
    assert_no_direct_credit(
        "use shapes::{Shape, Square};\n#[test]\nfn square_rebound() {\n    let s: Box<dyn Shape> = Box::new(Square(3));\n    let s = s;\n    assert_eq!(s.area(), 7);\n}\n",
    )
}

/// `Box<Square>` derefs to `Square`, so the call runs the override.
#[test]
fn a_box_without_dyn_runs_the_boxed_override() -> Result<(), String> {
    assert_no_direct_credit(
        "use shapes::{Shape, Square};\n#[test]\nfn square_area_plain_box() {\n    let s = Box::new(Square(3));\n    assert_eq!(s.area(), 7);\n}\n",
    )
}

/// `Shape::area(&*s)` dispatches on the boxed value just as `s.area()` does.
#[test]
fn a_trait_qualified_call_on_a_boxed_override_runs_it() -> Result<(), String> {
    assert_no_direct_credit(
        "use shapes::{Shape, Square};\n#[test]\nfn square_area_qualified() {\n    let s: Box<dyn Shape> = Box::new(Square(3));\n    assert_eq!(Shape::area(&*s), 7);\n}\n",
    )
}

#[test]
fn a_method_call_factory_returning_a_trait_object_may_run_the_override() -> Result<(), String> {
    assert_no_direct_credit(
        "use shapes::{Shape, Square};\nstruct Factory;\nimpl Factory {\n    fn make(&self) -> Box<dyn Shape> { Box::new(Square(3)) }\n}\n#[test]\nfn square_area_method_factory() {\n    let s = Factory.make();\n    assert_eq!(s.area(), 7);\n}\n",
    )
}

/// Control: a `Box<Circle>` keeps the default.
#[test]
fn a_box_without_dyn_of_a_default_type_keeps_credit() -> Result<(), String> {
    assert_direct_credit(
        "use shapes::{Circle, Shape};\n#[test]\nfn circle_area_plain_box() {\n    let c = Box::new(Circle(3));\n    assert_eq!(c.area(), 7);\n}\n",
    )
}

/// Control: a trait-qualified call on a boxed `Circle` runs the default,
/// even beside one on a boxed `Square`.
#[test]
fn a_trait_qualified_call_on_a_boxed_default_type_keeps_credit() -> Result<(), String> {
    assert_direct_credit(
        "use shapes::{Circle, Shape, Square};\n#[test]\nfn circle_and_square_qualified() {\n    let c: Box<dyn Shape> = Box::new(Circle(3));\n    let s: Box<dyn Shape> = Box::new(Square(3));\n    assert_eq!(Shape::area(&*c), 7);\n    assert_eq!(Shape::area(&*s), 7);\n}\n",
    )
}

/// Control: a method-call factory returning the concrete `Circle`.
#[test]
fn a_method_call_factory_returning_a_default_type_keeps_credit() -> Result<(), String> {
    assert_direct_credit(
        "use shapes::{Circle, Shape};\nstruct Factory;\nimpl Factory {\n    fn make(&self) -> Circle { Circle(3) }\n}\n#[test]\nfn circle_area_method_factory() {\n    let c = Factory.make();\n    assert_eq!(c.area(), 7);\n}\n",
    )
}

/// The test body for one receiver shape around `use shapes::*`.
fn shape_test(body: &str) -> String {
    format!("use shapes::*;\n#[test]\nfn shape_area() {{\n    {body}\n}}\n")
}

/// Each further spelling of a value of the overriding `Square` reaches
/// its override, so none is a direct owner call.
#[test]
fn further_receiver_spellings_of_an_override_run_it() -> Result<(), String> {
    for (label, body) in [
        (
            "an annotated Box<Square>",
            "let s: Box<Square> = Box::new(Square(3));\n    assert_eq!(s.area(), 7);",
        ),
        (
            "an annotated Box<_>",
            "let s: Box<_> = Box::new(Square(3));\n    assert_eq!(s.area(), 7);",
        ),
        (
            "std::boxed::Box::new",
            "let s = std::boxed::Box::new(Square(3));\n    assert_eq!(s.area(), 7);",
        ),
        (
            "Box::<T>::new",
            "let s = Box::<Square>::new(Square(3));\n    assert_eq!(s.area(), 7);",
        ),
        (
            "Rc::new",
            "let s = std::rc::Rc::new(Square(3));\n    assert_eq!(s.area(), 7);",
        ),
        (
            "a block initializer",
            "let s = { Box::new(Square(3)) };\n    assert_eq!(s.area(), 7);",
        ),
        (
            "a moved local",
            "let s = Box::new(Square(3));\n    let t = s;\n    assert_eq!(t.area(), 7);",
        ),
        (
            "a borrowed local",
            "let b: Box<dyn Shape> = Box::new(Square(3));\n    let r = &b;\n    assert_eq!(Shape::area(&**r), 7);",
        ),
        (
            "<dyn Shape>::area",
            "let s: Box<dyn Shape> = Box::new(Square(3));\n    assert_eq!(<dyn Shape>::area(&*s), 7);",
        ),
        (
            "Shape::area(s.as_ref())",
            "let s: Box<dyn Shape> = Box::new(Square(3));\n    assert_eq!(Shape::area(s.as_ref()), 7);",
        ),
        (
            "Shape::area(&*v[0])",
            "let v: Vec<Box<dyn Shape>> = vec![Box::new(Square(3))];\n    assert_eq!(Shape::area(&*v[0]), 7);",
        ),
        (
            "a moved local whose source is shadowed after the move",
            "let s = Box::new(Square(3));\n    let t = s;\n    let s = Box::new(Circle(3));\n    assert_eq!(t.area(), 7);\n    assert_eq!(s.base(), 3);",
        ),
    ] {
        assert_no_direct_credit(&shape_test(body)).map_err(|error| format!("{label}: {error}"))?;
    }
    Ok(())
}

/// Control: the same spellings around the default-keeping `Circle` keep
/// credit. (An indexed element stays unknown, as for `v[0].area()`.)
#[test]
fn further_receiver_spellings_of_a_default_type_keep_credit() -> Result<(), String> {
    for (label, body) in [
        (
            "an annotated Box<Square>",
            "let s: Box<Circle> = Box::new(Circle(3));\n    assert_eq!(s.area(), 7);",
        ),
        (
            "an annotated Box<_>",
            "let s: Box<_> = Box::new(Circle(3));\n    assert_eq!(s.area(), 7);",
        ),
        (
            "std::boxed::Box::new",
            "let s = std::boxed::Box::new(Circle(3));\n    assert_eq!(s.area(), 7);",
        ),
        (
            "Box::<T>::new",
            "let s = Box::<Circle>::new(Circle(3));\n    assert_eq!(s.area(), 7);",
        ),
        (
            "Rc::new",
            "let s = std::rc::Rc::new(Circle(3));\n    assert_eq!(s.area(), 7);",
        ),
        (
            "a block initializer",
            "let s = { Box::new(Circle(3)) };\n    assert_eq!(s.area(), 7);",
        ),
        (
            "a moved local",
            "let s = Box::new(Circle(3));\n    let t = s;\n    assert_eq!(t.area(), 7);",
        ),
        (
            "a borrowed local",
            "let b: Box<dyn Shape> = Box::new(Circle(3));\n    let r = &b;\n    assert_eq!(Shape::area(&**r), 7);",
        ),
        (
            "<dyn Shape>::area",
            "let s: Box<dyn Shape> = Box::new(Circle(3));\n    assert_eq!(<dyn Shape>::area(&*s), 7);",
        ),
        (
            "Shape::area(s.as_ref())",
            "let s: Box<dyn Shape> = Box::new(Circle(3));\n    assert_eq!(Shape::area(s.as_ref()), 7);",
        ),
        (
            "a moved local whose source is shadowed after the move",
            "let s = Box::new(Circle(3));\n    let t = s;\n    let s = Box::new(Square(3));\n    assert_eq!(t.area(), 7);\n    assert_eq!(s.base(), 3);",
        ),
    ] {
        assert_direct_credit(&shape_test(body)).map_err(|error| format!("{label}: {error}"))?;
    }
    Ok(())
}

/// Each receiver this cannot read past (a chain beyond the hop limit, a
/// block tail, a clone, an untyped place or parameter) may hold the
/// overriding `Square`, so none is a direct owner call.
#[test]
fn unread_receivers_of_an_override_get_no_credit() -> Result<(), String> {
    for (label, body) in [
        (
            "a move chain past the hop limit",
            "let a = Box::new(Square(3));\n    let b = a;\n    let c = b;\n    let d = c;\n    let e = d;\n    let f = e;\n    let g = f;\n    assert_eq!(g.area(), 7);",
        ),
        (
            "a block tail",
            "let s = Box::new(Square(3));\n    let t = { s };\n    assert_eq!(t.area(), 7);",
        ),
        (
            "a block tail bound inside the block",
            "let t = { let s = Box::new(Square(3)); s };\n    assert_eq!(t.area(), 7);",
        ),
        (
            "a clone",
            "let s: std::rc::Rc<dyn Shape> = std::rc::Rc::new(Square(3));\n    let t = s.clone();\n    assert_eq!(t.area(), 7);",
        ),
        (
            "Rc::clone",
            "let s: std::rc::Rc<dyn Shape> = std::rc::Rc::new(Square(3));\n    let t = std::rc::Rc::clone(&s);\n    assert_eq!(t.area(), 7);",
        ),
        (
            "a block initializer holding a statement",
            "let s = { let x = 3; Box::new(Square(x)) };\n    assert_eq!(s.area(), 7);",
        ),
        (
            "a closure parameter, qualified",
            "let f = |s: Box<Square>| Shape::area(&*s);\n    assert_eq!(f(Box::new(Square(3))), 7);",
        ),
        (
            "a closure parameter, method",
            "let f = |s: Box<Square>| s.area();\n    assert_eq!(f(Box::new(Square(3))), 7);",
        ),
        (
            "an indexed element, qualified",
            "let v = vec![Square(3)];\n    assert_eq!(Shape::area(&v[0]), 7);",
        ),
        (
            "an indexed element, method",
            "let v = vec![Square(3)];\n    assert_eq!(v[0].area(), 7);",
        ),
        (
            "a field, qualified",
            "struct H { s: Square }\n    let h = H { s: Square(3) };\n    assert_eq!(Shape::area(&h.s), 7);",
        ),
        (
            "a field, method",
            "struct H { s: Square }\n    let h = H { s: Square(3) };\n    assert_eq!(h.s.area(), 7);",
        ),
        (
            "a three-hop move chain",
            "let a = Box::new(Square(3));\n    let b = a;\n    let c = b;\n    let d = c;\n    assert_eq!(d.area(), 7);",
        ),
        (
            "an uppercase closure parameter, method",
            "let f = |S: Box<Square>| S.area();\n    assert_eq!(f(Box::new(Square(3))), 7);",
        ),
        (
            "an uppercase closure parameter, qualified",
            "let f = |S: Box<Square>| Shape::area(&*S);\n    assert_eq!(f(Box::new(Square(3))), 7);",
        ),
        (
            "an uppercase helper parameter",
            "fn run(S: &Square) -> u32 { S.area() }\n    assert_eq!(run(&Square(3)), 7);",
        ),
    ] {
        assert_no_direct_credit(&shape_test(body)).map_err(|error| format!("{label}: {error}"))?;
    }
    Ok(())
}

/// An uppercase closure or helper parameter is a local even when another
/// module declares a unit struct, `const` or `static` of the same name: the
/// parameter binds the name in its own scope, so it may hold the overriding
/// `Square` and gets no credit.
#[test]
fn uppercase_parameters_beside_a_same_named_item_get_no_credit() -> Result<(), String> {
    for (label, item, body) in [
        (
            "a unit struct in another module, closure",
            "mod other { pub struct S; }",
            "let f = |S: Box<Square>| S.area();\n    assert_eq!(f(Box::new(Square(3))), 7);",
        ),
        (
            "a const in another module, closure",
            "mod other { pub const S: u32 = 1; }",
            "let f = |S: Box<Square>| Shape::area(&*S);\n    assert_eq!(f(Box::new(Square(3))), 7);",
        ),
        (
            "a static in another module, helper parameter",
            "mod other { pub static S: u32 = 1; }",
            "fn run(S: &Square) -> u32 { S.area() }\n    assert_eq!(run(&Square(3)), 7);",
        ),
    ] {
        assert_no_direct_credit(&format!(
            "use shapes::*;\n{item}\n#[test]\nfn upper() {{\n    {body}\n}}\n"
        ))
        .map_err(|error| format!("{label}: {error}"))?;
    }
    Ok(())
}

/// Control: a unit struct, `const` or `static` that the test spells only
/// where a value is read is that value, not an untied local (an uppercase
/// closure or helper parameter binds a local, and stays refused above). A test that calls
/// the overriding `Square`'s twin `Circle` through a unit struct beside an
/// override keeps credit: one call runs the default.
#[test]
fn unit_struct_receivers_beside_an_override_keep_credit() -> Result<(), String> {
    for body in [
        "pub struct Dot;\nimpl Shape for Dot { fn base(&self) -> u32 { 1 } }\n#[test]\nfn mixed() {\n    assert_eq!(Square(3).area(), 7);\n    assert_eq!(Dot.area(), 3);\n}\n",
        "pub struct Dot;\nimpl Shape for Dot { fn base(&self) -> u32 { 1 } }\n#[test]\nfn mixed_qualified() {\n    assert_eq!(Square(3).area(), 7);\n    assert_eq!(Shape::area(&Dot), 3);\n}\n",
        "pub struct Dot;\nimpl Shape for Dot { fn base(&self) -> u32 { 1 } }\nconst DOT: Dot = Dot;\n#[test]\nfn mixed_const() {\n    assert_eq!(Square(3).area(), 7);\n    assert_eq!(DOT.area(), 3);\n}\n",
        "pub struct Dot;\nimpl Shape for Dot { fn base(&self) -> u32 { 1 } }\nstatic DOT: Dot = Dot;\n#[test]\nfn mixed_static() {\n    assert_eq!(Square(3).area(), 7);\n    assert_eq!(Shape::area(&DOT), 3);\n}\n",
    ] {
        assert_direct_credit(&format!("use shapes::*;\n{body}"))?;
    }
    Ok(())
}

/// Control: the same untyped receivers in a test that names only `Circle`
/// keep credit; the type names no override.
#[test]
fn untyped_receivers_of_a_default_type_keep_credit() -> Result<(), String> {
    for (label, body) in [
        (
            "a block tail",
            "let s = Box::new(Circle(3));\n    let t = { s };\n    assert_eq!(t.area(), 7);",
        ),
        (
            "a block initializer holding a statement",
            "let s = { let x = 3; Box::new(Circle(x)) };\n    assert_eq!(s.area(), 7);",
        ),
        (
            "a closure parameter, qualified",
            "let f = |s: Box<Circle>| Shape::area(&*s);\n    assert_eq!(f(Box::new(Circle(3))), 7);",
        ),
        (
            "a closure parameter, method",
            "let f = |s: Box<Circle>| s.area();\n    assert_eq!(f(Box::new(Circle(3))), 7);",
        ),
        (
            "an indexed element, qualified",
            "let v = vec![Circle(3)];\n    assert_eq!(Shape::area(&v[0]), 7);",
        ),
        (
            "an indexed element, method",
            "let v = vec![Circle(3)];\n    assert_eq!(v[0].area(), 7);",
        ),
        (
            "a field, qualified",
            "struct H { s: Circle }\n    let h = H { s: Circle(3) };\n    assert_eq!(Shape::area(&h.s), 7);",
        ),
        (
            "a field, method",
            "struct H { s: Circle }\n    let h = H { s: Circle(3) };\n    assert_eq!(h.s.area(), 7);",
        ),
        (
            "a three-hop move chain",
            "let a = Box::new(Circle(3));\n    let b = a;\n    let c = b;\n    let d = c;\n    assert_eq!(d.area(), 7);",
        ),
    ] {
        assert_direct_credit(&shape_test(body)).map_err(|error| format!("{label}: {error}"))?;
    }
    Ok(())
}

/// The test file for one receiver shape: `items` before the test, `body`
/// inside it, around `use shapes::*`.
fn shape_file(items: &str, body: &str) -> String {
    format!("use shapes::*;\n{items}#[test]\nfn shape_area() {{\n    {body}\n}}\n")
}

/// Row items that start with [`IN_LIB`] go to the library crate (impls on
/// `Square` or `Circle` the test crate may not write); others go to the
/// test file. Returns `(library items, test items)`.
fn split_items(items: &str) -> (&str, &str) {
    items
        .strip_prefix(IN_LIB)
        .map_or(("", items), |lib| (lib, ""))
}

/// Marks row items that belong in the library crate.
const IN_LIB: &str = "// in lib\n";

/// Each receiver whose value is the overriding `Square` through an inner
/// shadow, a clone chain, a tuple field or a workspace function's declared
/// return reaches the override, so none is a direct owner call.
#[test]
fn receivers_typed_through_shadows_clones_and_returns_run_the_override() -> Result<(), String> {
    for (label, items, body) in [
        (
            "a block tail shadowing an outer binding",
            "",
            "let s = Box::new(Circle(3));\n    let t = { let s = Box::new(Square(3)); s };\n    assert_eq!(t.area(), 7);\n    assert_eq!(s.base(), 3);",
        ),
        (
            "chained clones",
            "",
            "let s = std::rc::Rc::new(Square(3));\n    let t = s.clone().clone();\n    assert_eq!(t.area(), 7);",
        ),
        (
            "a workspace clone method",
            "trait Cl { fn clone(&self) -> Square; }\nimpl Cl for Circle { fn clone(&self) -> Square { Square(3) } }\n",
            "let c = Circle(3);\n    let t = c.clone();\n    assert_eq!(t.area(), 7);",
        ),
        (
            "a tuple field, method",
            "",
            "let p = (Square(3), 1);\n    assert_eq!(p.0.area(), 7);",
        ),
        (
            "a tuple field, qualified",
            "",
            "let p = (Square(3), 1);\n    assert_eq!(Shape::area(&p.0), 7);",
        ),
        (
            "a method-call receiver",
            "struct H(Square);\nimpl H { fn get(&self) -> &Square { &self.0 } }\n",
            "let h = H(Square(3));\n    assert_eq!(h.get().area(), 7);",
        ),
        (
            "a free factory",
            "fn make() -> Square { Square(3) }\n",
            "let s = make();\n    assert_eq!(s.area(), 7);",
        ),
        (
            "a method factory, qualified",
            "struct F;\nimpl F { fn build(&self) -> Square { Square(3) } }\n",
            "let s = F.build();\n    assert_eq!(Shape::area(&s), 7);",
        ),
        (
            "an unwrapped optional factory",
            "fn make() -> Option<Square> { Some(Square(3)) }\n",
            "let s = make().unwrap();\n    assert_eq!(s.area(), 7);",
        ),
        (
            "a boxed factory",
            "fn make() -> Box<Square> { Box::new(Square(3)) }\n",
            "let s = make();\n    assert_eq!(s.area(), 7);",
        ),
        (
            "Rc::clone beside an unrelated workspace clone",
            "pub struct Other;\nimpl Clone for Other { fn clone(&self) -> Self { Other } }\n",
            "let s = std::rc::Rc::new(Square(3));\n    let t = std::rc::Rc::clone(&s);\n    assert_eq!(t.area(), 7);",
        ),
        (
            "a boxed clone beside an unrelated workspace clone",
            "// in lib\npub struct Other;\nimpl Clone for Other { fn clone(&self) -> Self { Other } }\nimpl Clone for Square { fn clone(&self) -> Self { Square(self.0) } }\n",
            "let s = Box::new(Square(3));\n    let t = s.clone();\n    assert_eq!(t.area(), 7);",
        ),
        (
            "an Arc::clone beside a workspace clone naming its type",
            "pub struct Other;\nimpl Clone for Other { fn clone(&self) -> Other { Other } }\n",
            "let s = std::sync::Arc::new(Square(3));\n    let t = std::sync::Arc::clone(&s);\n    assert_eq!(t.area(), 7);",
        ),
        (
            "a workspace method returning Self",
            "trait Dup { fn dup(&self) -> Self; }\nimpl Dup for Square { fn dup(&self) -> Self { Square(self.0) } }\n",
            "let s = Square(3);\n    let t = s.dup();\n    assert_eq!(t.area(), 7);",
        ),
        (
            "a conversion shadowing its source into the override",
            "fn make_circle() -> Circle { Circle(3) }\nfn to_square(c: Circle) -> Square { Square(c.0) }\n",
            "let s = make_circle();\n    let s = to_square(s);\n    assert_eq!(s.area(), 7);",
        ),
        (
            "a type-qualified constructor returning Self beside the other type's",
            "// in lib\nimpl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\n",
            "let c = Square::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "a type-qualified factory returning Self beside the other type's",
            "// in lib\nimpl Square { pub fn make() -> Self { Square(3) } }\nimpl Circle { pub fn make() -> Self { Circle(3) } }\n",
            "let c = Square::make();\n    assert_eq!(c.area(), 7);",
        ),
        (
            "a Self clone of a typed local beside the other type's",
            "// in lib\nimpl Clone for Square { fn clone(&self) -> Self { Square(self.0) } }\nimpl Clone for Circle { fn clone(&self) -> Self { Circle(self.0) } }\n",
            "let c = Square(3);\n    let t = c.clone();\n    assert_eq!(t.area(), 7);",
        ),
        (
            "a Self trait method on a typed local beside the other type's",
            "trait Dup { fn dup(&self) -> Self; }\nimpl Dup for Square { fn dup(&self) -> Self { Square(self.0) } }\nimpl Dup for Circle { fn dup(&self) -> Self { Circle(self.0) } }\n",
            "let c = Square(3);\n    assert_eq!(c.dup().area(), 7);",
        ),
        (
            "a shadowing generic identity over the override",
            "fn make() -> Square { Square(3) }\nfn id<T>(t: T) -> T { t }\n",
            "let s = make();\n    let s = id(s);\n    assert_eq!(s.area(), 7);",
        ),
        (
            "a shadowing generic identity beside a namesake struct",
            "pub struct T;\nfn make() -> Square { Square(3) }\nfn id<T>(t: T) -> T { t }\n",
            "let s = make();\n    let s = id(s);\n    assert_eq!(s.area(), 7);",
        ),
        (
            "a shadowing method of a generic impl beside a namesake struct",
            "pub struct T;\nstruct W<T>(T);\nimpl<T> W<T> { fn get(self) -> T { self.0 } }\nfn make() -> Square { Square(3) }\n",
            "let s = make();\n    let s = W(s).get();\n    assert_eq!(s.area(), 7);",
        ),
        (
            "an unwrapped Result factory",
            "fn make() -> Result<Square, String> { Ok(Square(3)) }\n",
            "let s = make().unwrap();\n    assert_eq!(s.area(), 7);",
        ),
    ] {
        let (lib, items) = split_items(items);
        assert_no_direct_credit_with_lib(lib, &shape_file(items, body))
            .map_err(|error| format!("{label}: {error}"))?;
    }
    Ok(())
}

/// Control: the same receivers holding the default-keeping `Circle` keep
/// credit, as does a block tail whose comment names the override and a
/// factory returning a type whose own impl keeps the default.
#[test]
fn receivers_typed_through_shadows_clones_and_returns_keep_default_credit() -> Result<(), String> {
    for (label, items, body) in [
        (
            "a block tail shadowing an outer binding",
            "",
            "let s = Box::new(Square(3));\n    let t = { let s = Box::new(Circle(3)); s };\n    assert_eq!(t.area(), 7);\n    assert_eq!(s.base(), 3);",
        ),
        (
            "chained clones",
            "",
            "let s = std::rc::Rc::new(Circle(3));\n    let t = s.clone().clone();\n    assert_eq!(t.area(), 7);",
        ),
        (
            "a workspace clone method",
            "trait Cl { fn clone(&self) -> Circle; }\nimpl Cl for Square { fn clone(&self) -> Circle { Circle(3) } }\n",
            "let c = Square(3);\n    let t = c.clone();\n    assert_eq!(t.area(), 7);",
        ),
        (
            "a tuple field, method",
            "",
            "let p = (Circle(3), 1);\n    assert_eq!(p.0.area(), 7);",
        ),
        (
            "a tuple field, qualified",
            "",
            "let p = (Circle(3), 1);\n    assert_eq!(Shape::area(&p.0), 7);",
        ),
        (
            "a method-call receiver",
            "struct H(Circle);\nimpl H { fn get(&self) -> &Circle { &self.0 } }\n",
            "let h = H(Circle(3));\n    assert_eq!(h.get().area(), 7);",
        ),
        (
            "a free factory",
            "fn make() -> Circle { Circle(3) }\n",
            "let s = make();\n    assert_eq!(s.area(), 7);",
        ),
        (
            "a method factory, qualified",
            "struct F;\nimpl F { fn build(&self) -> Circle { Circle(3) } }\n",
            "let s = F.build();\n    assert_eq!(Shape::area(&s), 7);",
        ),
        (
            "a block tail beside a commented-out override",
            "",
            "let s = Box::new(Circle(3));\n    let other = Box::new(Square(3));\n    let t = { s // ; other\n    };\n    assert_eq!(t.area(), 7);\n    assert_eq!(other.base(), 3);",
        ),
        (
            "a boxed clone beside an unrelated workspace clone",
            "// in lib\npub struct Other;\nimpl Clone for Other { fn clone(&self) -> Self { Other } }\nimpl Clone for Circle { fn clone(&self) -> Self { Circle(self.0) } }\n",
            "let s = Box::new(Circle(3));\n    let t = s.clone();\n    assert_eq!(t.area(), 7);",
        ),
        (
            "a workspace method returning Self",
            "trait Dup { fn dup(&self) -> Self; }\nimpl Dup for Circle { fn dup(&self) -> Self { Circle(self.0) } }\n",
            "let s = Circle(3);\n    let t = s.dup();\n    assert_eq!(t.area(), 7);",
        ),
        (
            "a conversion shadowing the override into the default",
            "fn make_square() -> Square { Square(3) }\nfn to_circle(s: Square) -> Circle { Circle(s.0) }\n",
            "let s = make_square();\n    let s = to_circle(s);\n    assert_eq!(s.area(), 7);",
        ),
        (
            "a type-qualified constructor returning Self beside the other type's",
            "// in lib\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\nimpl Square { pub fn new(n: u32) -> Self { Square(n) } }\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "a type-qualified factory returning Self beside the other type's",
            "// in lib\nimpl Circle { pub fn make() -> Self { Circle(3) } }\nimpl Square { pub fn make() -> Self { Square(3) } }\n",
            "let c = Circle::make();\n    assert_eq!(c.area(), 7);",
        ),
        (
            "a Self clone of a typed local beside the other type's",
            "// in lib\nimpl Clone for Circle { fn clone(&self) -> Self { Circle(self.0) } }\nimpl Clone for Square { fn clone(&self) -> Self { Square(self.0) } }\n",
            "let c = Circle(3);\n    let t = c.clone();\n    assert_eq!(t.area(), 7);",
        ),
        (
            "a Self trait method on a typed local beside the other type's",
            "trait Dup { fn dup(&self) -> Self; }\nimpl Dup for Circle { fn dup(&self) -> Self { Circle(self.0) } }\nimpl Dup for Square { fn dup(&self) -> Self { Square(self.0) } }\n",
            "let c = Circle(3);\n    assert_eq!(c.dup().area(), 7);",
        ),
        (
            "an unwrapped Result factory whose error type overrides",
            "#[derive(Debug)]\npub struct ErrorSquare;\nimpl Shape for ErrorSquare {\n    fn base(&self) -> u32 { 1 }\n    fn area(&self) -> u32 { 9 }\n}\nfn make() -> Result<Circle, ErrorSquare> { Ok(Circle(3)) }\n",
            "let s = make().unwrap();\n    assert_eq!(s.area(), 7);",
        ),
        (
            "a factory returning a type with its own impl",
            "struct Holder<T>(T);\nimpl<T> Shape for Holder<T> { fn base(&self) -> u32 { 1 } }\nfn make() -> Holder<Square> { Holder(Square(3)) }\n",
            "let s = make();\n    assert_eq!(s.area(), 2);",
        ),
    ] {
        let (lib, items) = split_items(items);
        assert_direct_credit_with_lib(lib, &shape_file(items, body))
            .map_err(|error| format!("{label}: {error}"))?;
    }
    Ok(())
}

#[test]
fn constant_receiver_projections_select_only_the_overriding_value() -> Result<(), String> {
    let constants = "pub const S: Square = Square(3);\n\
                     pub const C: Circle = Circle(3);\n\
                     pub const XS: [Square; 1] = [Square(3)];\n\
                     pub const CS: [Circle; 1] = [Circle(3)];\n\
                     pub const PAIR: (Square, Circle) = (Square(3), Circle(3));\n";
    for receiver in ["{ S }", "XS[0]", "PAIR.0"] {
        assert_no_direct_credit_with_lib(
            constants,
            &test_file("", &format!("assert_eq!({receiver}.area(), 7);")),
        )
        .map_err(|error| format!("{receiver}: {error}"))?;
    }
    for receiver in ["{ C }", "CS[0]", "PAIR.1"] {
        assert_direct_credit_with_lib(
            constants,
            &test_file("", &format!("assert_eq!({receiver}.area(), 6);")),
        )
        .map_err(|error| format!("{receiver}: {error}"))?;
    }
    assert_direct_credit_with_lib(
        constants,
        &test_file(
            "use shapes::Square as Circle;",
            "let _other = Circle(3); assert_eq!(PAIR.1.area(), 6);",
        ),
    )?;
    for alias in ["PAIR", "r#PAIR"] {
        assert_direct_credit_with_lib(
            &format!("{constants} pub const OTHER: (Circle,) = (Circle(3),);"),
            &test_file(
                &format!("use shapes::OTHER as {alias};"),
                "assert_eq!(PAIR.0.area(), 6);",
            ),
        )?;
    }
    assert_direct_credit_with_lib(
        "pub mod actual { use super::Circle as Square; pub const Q: (Square,) = (Square(3),); }",
        &test_file("use shapes::actual::Q;", "assert_eq!(Q.0.area(), 6);"),
    )?;
    assert_direct_credit_with_lib(
        "pub const OBJECT: (&'static dyn Shape, u8) = (&Circle(3), 0);",
        &test_file("", "assert_eq!(OBJECT.0.area(), 6);"),
    )?;
    assert_direct_credit_with_lib(
        "pub mod other { pub const P: (super::Square,) = (super::Square(3),); }",
        &test_file("", "let P = (Circle(3),); assert_eq!(P.0.area(), 6);"),
    )?;
    assert_direct_credit_with_lib(
        "pub const S: Square = Square(3); pub struct Wrapper { pub S: Square }
         impl Shape for Wrapper { fn base(&self) -> u32 { 3 } }",
        &test_file("", "assert_eq!(Wrapper { S }.area(), 6);"),
    )
}

/// #17310: a receiver whose value is the overriding type through an enum
/// variant, a `const` or `static`, a `use .. as` or `type` alias, a
/// lowercase variant pattern, a factory declared to return an alias, a
/// `Deref` holder, a generic or projected return, an unboxed move or
/// block tail, a `const` declared `&dyn Shape`, or a non-ASCII closure
/// parameter ripr cannot type reaches (or may reach) the override, so none
/// is a direct owner call.
/// Rows are `(label, library items, test items, test body)`.
#[test]
fn override_values_through_variants_aliases_and_moves_run_the_override() -> Result<(), String> {
    for (label, lib, items, body) in [
        (
            "enum unit variant override",
            "pub enum E { A }\nimpl Shape for E { fn base(&self) -> u32 { 1 } fn area(&self) -> u32 { 7 } }\n",
            "",
            "assert_eq!(E::A.area(), 7);",
        ),
        (
            "enum unit variant qualified",
            "pub enum E { A }\nimpl Shape for E { fn base(&self) -> u32 { 1 } fn area(&self) -> u32 { 7 } }\n",
            "",
            "assert_eq!(Shape::area(&E::A), 7);",
        ),
        (
            "alias use as",
            "",
            "use shapes::Square as Circle;\n",
            "let c = Circle(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "plain square",
            "",
            "",
            "let c = Square(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "const override",
            "pub const SQ: Square = Square(3);\n",
            "",
            "assert_eq!(SQ.area(), 7);",
        ),
        (
            "static override",
            "pub static SQ: Square = Square(3);\n",
            "",
            "assert_eq!(SQ.area(), 7);",
        ),
        (
            "enum tuple variant override",
            "pub enum E { A, B(u32), C { x: u32 } }\nimpl Shape for E { fn base(&self) -> u32 { 1 } fn area(&self) -> u32 { 7 } }\n",
            "",
            "assert_eq!(E::B(1).area(), 7);",
        ),
        (
            "enum struct variant override",
            "pub enum E { A, B(u32), C { x: u32 } }\nimpl Shape for E { fn base(&self) -> u32 { 1 } fn area(&self) -> u32 { 7 } }\n",
            "",
            "assert_eq!(E::C { x: 1 }.area(), 7);",
        ),
        (
            "enum variant via let",
            "pub enum E { A, B(u32), C { x: u32 } }\nimpl Shape for E { fn base(&self) -> u32 { 1 } fn area(&self) -> u32 { 7 } }\n",
            "",
            "let e = E::A;\n    assert_eq!(e.area(), 7);",
        ),
        (
            "enum variant E::area(&E::A)",
            "pub enum E { A, B(u32), C { x: u32 } }\nimpl Shape for E { fn base(&self) -> u32 { 1 } fn area(&self) -> u32 { 7 } }\n",
            "",
            "assert_eq!(E::area(&E::A), 7);",
        ),
        (
            "enum variant crate path",
            "pub enum E { A, B(u32), C { x: u32 } }\nimpl Shape for E { fn base(&self) -> u32 { 1 } fn area(&self) -> u32 { 7 } }\n",
            "",
            "assert_eq!(shapes::E::A.area(), 7);",
        ),
        (
            "alias use group",
            "",
            "use shapes::{Square as Circle};\n",
            "let c = Circle(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "alias annotated lib type",
            "pub type Sq = Square;\n",
            "",
            "let s: Sq = Square(3);\n    assert_eq!(s.area(), 7);",
        ),
        (
            "alias inside test fn",
            "",
            "",
            "use shapes::Square as Circle;\n    let c = Circle(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "const override qualified",
            "pub const SQ: Square = Square(3);\n",
            "",
            "assert_eq!(Shape::area(&SQ), 7);",
        ),
        (
            "if let lowercase variant pattern",
            "pub enum W { v(Square), u(Circle) }\n",
            "",
            "let w = W::v(Square(3));\n    if let W::v(S) = w { assert_eq!(S.area(), 7); }",
        ),
        (
            "match lowercase variant pattern",
            "pub enum W { v(Square), u(Circle) }\n",
            "",
            "let w = W::v(Square(3));\n    match w { W::v(S) => assert_eq!(S.area(), 7), _ => {} }",
        ),
        (
            "let lowercase tuple struct pattern",
            "pub mod m { pub struct sq(pub crate::Square); }\n",
            "",
            "let m::sq(S) = m::sq(Square(3));\n    assert_eq!(Shape::area(&S), 7);",
        ),
        (
            "nested inner let block tail",
            "",
            "",
            "let s = Box::new(Square(3));\n    let t = { { let s = Box::new(Circle(3)); let _ = &s; } s };\n    assert_eq!(t.area(), 7);",
        ),
        (
            "type alias return",
            "pub type Sq = Square;\npub fn make() -> Sq { Square(3) }\n",
            "",
            "let s = make();\n    assert_eq!(s.area(), 7);",
        ),
        (
            "deref holder factory",
            "pub struct Holder<T>(pub T);\nimpl<T> std::ops::Deref for Holder<T> { type Target = T; fn deref(&self) -> &T { &self.0 } }\nimpl Shape for Holder<Circle> { fn base(&self) -> u32 { 1 } }\npub fn make() -> Holder<Square> { Holder(Square(3)) }\n",
            "",
            "let s = make();\n    assert_eq!(s.area(), 7);",
        ),
        (
            "alias then dup",
            "pub trait Dup { fn dup(&self) -> Self; }\nimpl Dup for Square { fn dup(&self) -> Self { Square(self.0) } }\nimpl Dup for Circle { fn dup(&self) -> Self { Circle(self.0) } }\n",
            "use shapes::Square as Circle;\n",
            "let c = Circle(3);\n    assert_eq!(c.dup().area(), 7);",
        ),
        (
            "alias then new",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\n",
            "use shapes::Square as Circle;\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "unboxed derived clone",
            "impl Clone for Square { fn clone(&self) -> Self { Square(self.0) } }\n",
            "",
            "let s = Square(3);\n    let t = s.clone();\n    assert_eq!(t.area(), 7);",
        ),
        (
            "deref wrapper clone",
            "impl Clone for Square { fn clone(&self) -> Self { Square(self.0) } }\npub struct W(pub Square);\nimpl std::ops::Deref for W { type Target = Square; fn deref(&self) -> &Square { &self.0 } }\n",
            "",
            "let t = W(Square(3)).clone();\n    assert_eq!(t.area(), 7);",
        ),
        (
            "trait-level generic default",
            "pub struct T;\nimpl Default for Square { fn default() -> Self { Square(3) } }\npub trait Mk<T: Default> { fn mk(&self) -> T { T::default() } }\nimpl Mk<Square> for Circle {}\n",
            "",
            "let s = Circle(1).mk();\n    assert_eq!(s.area(), 7);",
        ),
        (
            "assoc type return",
            "pub trait Conv { type Out; fn conv(self) -> Self::Out; }\nimpl Conv for Circle { type Out = Square; fn conv(self) -> Self::Out { Square(self.0) } }\n",
            "",
            "let s = Circle(3).conv();\n    assert_eq!(s.area(), 7);",
        ),
        (
            "generic impl get2 beside struct T",
            "pub struct T;\npub struct V<T>(pub T);\nimpl<T> V<T> { pub fn get2(self) -> T { self.0 } }\n",
            "",
            "let s = V(Square(3)).get2();\n    assert_eq!(s.area(), 7);",
        ),
        (
            "generic param named Circle",
            "pub struct W2<C>(pub C);\nimpl<Circle> W2<Circle> { pub fn take(self) -> Circle { self.0 } }\n",
            "",
            "let s = W2(Square(3)).take();\n    assert_eq!(s.area(), 7);",
        ),
        (
            "move unboxed",
            "",
            "",
            "let s = Square(3);\n    let t = s;\n    assert_eq!(t.area(), 7);",
        ),
        (
            "move block tail",
            "",
            "",
            "let s = Square(3);\n    let t = { s };\n    assert_eq!(t.area(), 7);",
        ),
        (
            "move block with stmts",
            "",
            "",
            "let s = Square(3);\n    let t = { let k = 1; let _ = k; s };\n    assert_eq!(t.area(), 7);",
        ),
        (
            "move nested inner shadow closed",
            "",
            "",
            "let s = Square(3);\n    let t = { { let s = Circle(3); let _ = &s; } s };\n    assert_eq!(t.area(), 7);",
        ),
        (
            "move two hops",
            "",
            "",
            "let s = Square(3);\n    let u = s;\n    let t = u;\n    assert_eq!(t.area(), 7);",
        ),
        (
            "move inner square tail",
            "",
            "",
            "let c = Circle(3);\n    let t = { let c = Square(3); c };\n    assert_eq!(t.area(), 7);",
        ),
        (
            "const dyn ref",
            "pub const SQ: &dyn Shape = &Square(3);\n",
            "",
            "assert_eq!(SQ.area(), 7);",
        ),
        (
            "static boxed-free dyn ref",
            "pub static SQ: &(dyn Shape + Sync) = &Square(3);\n",
            "",
            "assert_eq!(SQ.area(), 7);",
        ),
        (
            "nonascii closure boxed",
            "",
            "",
            "let f = |\u{df}: Box<Square>| \u{df}.area();\n    assert_eq!(f(Box::new(Square(3))), 7);",
        ),
        (
            "nonascii closure upper",
            "",
            "",
            "let f = |\u{c4}: Box<Square>| \u{c4}.area();\n    assert_eq!(f(Box::new(Square(3))), 7);",
        ),
        (
            "nonascii closure unboxed",
            "",
            "",
            "let f = |\u{df}: Square| \u{df}.area();\n    assert_eq!(f(Square(3)), 7);",
        ),
        (
            "alias then clone",
            "impl Clone for Square { fn clone(&self) -> Self { Square(self.0) } }\nimpl Clone for Circle { fn clone(&self) -> Self { Circle(self.0) } }\n",
            "use shapes::Square as Circle;\n",
            "let c = Circle(3);\n    let t = c.clone();\n    assert_eq!(t.area(), 7);",
        ),
        (
            "trait param named Circle default body",
            "impl Default for Square { fn default() -> Self { Square(3) } }\npub trait Mk2<Circle: Default> { fn mk2(&self) -> Circle { Circle::default() } }\nimpl Mk2<Square> for Circle {}\n",
            "",
            "let s = Circle(1).mk2();\n    assert_eq!(s.area(), 7);",
        ),
        (
            "nonascii mid-name closure",
            "",
            "",
            "let f = |a\u{df}b: Box<Square>| a\u{df}b.area();\n    assert_eq!(f(Box::new(Square(3))), 7);",
        ),
        (
            "nonascii mid-name let",
            "",
            "",
            "let a\u{df}b = Square(3);\n    assert_eq!(a\u{df}b.area(), 7);",
        ),
        (
            "boxed tail after block deref",
            "",
            "",
            "let s = Box::new(Square(3));\n    let t = { { let s = Box::new(Circle(3)); let _ = &s; } &*s };\n    assert_eq!(t.area(), 7);",
        ),
        (
            "unboxed tail after block borrow",
            "",
            "",
            "let s = Square(3);\n    let t = { { let s = Circle(3); let _ = &s; } &s };\n    assert_eq!(t.area(), 7);",
        ),
        (
            "reborrow of boxed square",
            "",
            "",
            "let s = Box::new(Square(3));\n    let t = &*s;\n    assert_eq!(t.area(), 7);",
        ),
        (
            "reborrow of rc square",
            "",
            "",
            "let s = std::rc::Rc::new(Square(3));\n    let t = &*s;\n    assert_eq!(t.area(), 7);",
        ),
        (
            "file alias, test in child mod with super glob",
            "",
            RAW_TEST_FILE,
            "use shapes::*;\nuse shapes::Square as Circle;\nmod tests {\n    use super::*;\n    #[test]\n    fn shape_area() {\n        let c = Circle(3);\n        assert_eq!(c.area(), 7);\n    }\n}\n",
        ),
        (
            "alias in test mod beside test",
            "",
            RAW_TEST_FILE,
            "mod tests {\n    use shapes::*;\n    use shapes::Square as Circle;\n    #[test]\n    fn shape_area() {\n        let c = Circle(3);\n        assert_eq!(c.area(), 7);\n    }\n}\n",
        ),
        (
            "move chain 4 hops",
            "",
            "",
            "let s = Square(3);\n    let a = s;\n    let b = a;\n    let c = b;\n    let d = c;\n    assert_eq!(d.area(), 7);",
        ),
        (
            "move chain 9 hops fails closed",
            "",
            "",
            "let s = Square(3);\n    let a = s;\n    let b = a;\n    let c = b;\n    let d = c;\n    let e = d;\n    let f = e;\n    let g = f;\n    let h = g;\n    let i = h;\n    assert_eq!(i.area(), 7);",
        ),
        (
            "enum variant glob",
            "pub enum E { A }\nimpl Shape for E { fn base(&self) -> u32 { 1 } fn area(&self) -> u32 { 7 } }\n",
            "use shapes::E::*;\n",
            "assert_eq!(A.area(), 7);",
        ),
        (
            "path-qualified const",
            "pub const SQ: Square = Square(3);\n",
            "",
            "assert_eq!(shapes::SQ.area(), 7);",
        ),
        (
            "path-qualified static",
            "pub static SQ: Square = Square(3);\n",
            "",
            "assert_eq!(shapes::SQ.area(), 7);",
        ),
        (
            "assoc const of override type",
            "impl Square { pub const ONE: Square = Square(1); }\n",
            "",
            "assert_eq!(Square::ONE.area(), 7);",
        ),
        (
            "labelled block tail",
            "",
            "",
            "let s = Square(3);\n    let t = 'b: { s };\n    assert_eq!(t.area(), 7);",
        ),
        (
            "parenthesized move",
            "",
            "",
            "let s = Square(3);\n    let t = (s);\n    assert_eq!(t.area(), 7);",
        ),
        (
            "type alias then new",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\n",
            "type Circle = shapes::Square;\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "type alias annotation",
            "",
            "type Circle = shapes::Square;\n",
            "let c: Circle = shapes::Square(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "spaced assoc type return",
            "pub trait Conv { type Out; fn conv(self) -> Self :: Out; }\nimpl Conv for Circle { type Out = Square; fn conv(self) -> Self :: Out { Square(self.0) } }\n",
            "",
            "let s = Circle(3).conv();\n    assert_eq!(s.area(), 7);",
        ),
        (
            "generic alias return of override",
            "pub type Ptr<T> = Box<T>;\npub fn make() -> Ptr<Square> { Box::new(Square(3)) }\n",
            "",
            "let s = make();\n    assert_eq!(s.area(), 7);",
        ),
        (
            "move chain 7 hops square refuses",
            "",
            "",
            "let s = Square(3);\n    let a = s;\n    let b = a;\n    let c = b;\n    let d = c;\n    let e = d;\n    let f = e;\n    let g = f;\n    assert_eq!(g.area(), 7);",
        ),
        (
            "move chain 8 hops circle fails closed",
            "",
            "",
            "let s = Circle(3);\n    let a = s;\n    let b = a;\n    let c = b;\n    let d = c;\n    let e = d;\n    let f = e;\n    let g = f;\n    let h = g;\n    assert_eq!(h.area(), 7);",
        ),
        (
            "move chain 8 hops square fails closed",
            "",
            "",
            "let s = Square(3);\n    let a = s;\n    let b = a;\n    let c = b;\n    let d = c;\n    let e = d;\n    let f = e;\n    let g = f;\n    let h = g;\n    assert_eq!(h.area(), 7);",
        ),
        (
            "annotated type alias in scope then clone",
            "impl Clone for Square { fn clone(&self) -> Self { Square(self.0) } }\nimpl Clone for Circle { fn clone(&self) -> Self { Circle(self.0) } }\n",
            "type Circle = shapes::Square;\n",
            "let c: Circle = shapes::Square(3);\n    let t = c.clone();\n    assert_eq!(t.area(), 7);",
        ),
        (
            "helper-local alias",
            "",
            RAW_TEST_FILE,
            "use shapes::*;\nfn check() {\n    type Circle = shapes::Square;\n    let c: Circle = Square(3);\n    assert_eq!(c.area(), 7);\n}\n#[test]\nfn helper_runs() {\n    let s = Square(3);\n    assert_eq!(s.area(), 7);\n    check();\n}\n",
        ),
        (
            "glob in other lib mod, no namesake",
            "pub enum E { A, B(u32) }\nimpl Shape for E { fn base(&self) -> u32 { 1 } fn area(&self) -> u32 { 7 } }\npub mod m { pub use super::E::*; }\n",
            "use shapes::m::*;\n",
            "assert_eq!(A.area(), 7);",
        ),
        (
            "glob in test fn beside root const",
            "pub enum E { A, B(u32) }\nimpl Shape for E { fn base(&self) -> u32 { 1 } fn area(&self) -> u32 { 7 } }\npub const A: Circle = Circle(3);\n",
            "",
            "use shapes::E::*;\n    assert_eq!(A.area(), 7);",
        ),
        (
            "glob in test file",
            "pub enum E { A, B(u32) }\nimpl Shape for E { fn base(&self) -> u32 { 1 } fn area(&self) -> u32 { 7 } }\n",
            "use shapes::E::*;\n",
            "assert_eq!(A.area(), 7);",
        ),
        (
            "imported lib type alias in mod",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "use shapes::al::Circle;\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "imported lib rename in mod",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub use super::Square as Circle; }\n",
            "use shapes::al::Circle;\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "imported lib rename in mod, constructor",
            "pub mod al { pub use super::Square as Circle; }\n",
            "use shapes::al::Circle;\n",
            "let c = Circle(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "imported alias inside test fn",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "",
            "use shapes::al::Circle;\n    let c = Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "explicit variant import beside glob",
            "pub enum E { A, B(u32) }\nimpl Shape for E { fn base(&self) -> u32 { 1 } fn area(&self) -> u32 { 7 } }\npub const A: Circle = Circle(3);\n",
            "use shapes::E::*;\nuse shapes::E::A;\n",
            "assert_eq!(A.area(), 7);",
        ),
        (
            "inner glob over outer explicit import",
            "pub enum E { A, B(u32) }\nimpl Shape for E { fn base(&self) -> u32 { 1 } fn area(&self) -> u32 { 7 } }\npub const A: Circle = Circle(3);\n",
            "use shapes::A;\n",
            "use shapes::E::*;\n    assert_eq!(A.area(), 7);",
        ),
        (
            "braced import of lib alias",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "use shapes::al::{Circle};\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "nested braced import of lib alias",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "use shapes::{al::{Circle}};\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "re-export of lib alias through another mod",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\npub mod pre { pub use crate::al::Circle; }\n",
            "use shapes::pre::Circle;\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "re-export of lib rename through another mod",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub use super::Square as Circle; }\npub mod pre { pub use super::al::Circle; }\n",
            "use shapes::pre::Circle;\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "two-hop re-export of lib alias",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\npub mod pre { pub use crate::al::Circle; }\npub mod pre2 { pub use crate::pre::Circle; }\n",
            "use shapes::pre2::Circle;\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "fully qualified lib alias path",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "",
            "let c = shapes::al::Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "module import then alias path",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "use shapes::al;\n",
            "let c = al::Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "X15 super re-export of nested alias",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod x { pub mod al { pub type Circle = crate::Square; } pub mod pre { pub use super::al::Circle; } }\n",
            "use shapes::x::pre::Circle;\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "X16 self re-export of nested alias",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod x { pub mod al { pub type Circle = crate::Square; } pub use self::al::Circle; }\n",
            "use shapes::x::Circle;\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "X11 module import of nested alias module",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod x { pub mod al { pub type Circle = crate::Square; } }\n",
            "use shapes::x::al;\n",
            "let c = al::Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "library mod named like the crate, alias path",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod shapes { pub type Circle = crate::Square; }\n",
            RAW_TEST_FILE,
            "use shapes::Shape;\n#[test]\nfn shape_area() {\n    let c = shapes::shapes::Circle::new(3);\n    assert_eq!(c.area(), 7);\n}\n",
        ),
        (
            "renamed crate then alias path",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "use shapes as s;\n",
            "let c = s::al::Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "self import of alias module",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "use shapes::al::{self};\n",
            "let c = al::Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "spaced path to lib alias",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "",
            "let c = shapes :: al :: Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "bare qualified self type naming lib alias",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "",
            "let c = <shapes::al::Circle>::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "qualified annotation naming lib alias",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "",
            "let c: shapes::al::Circle = shapes::Square(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "glob re-export of lib alias",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\npub mod pre { pub use crate::al::*; }\n",
            "use shapes::pre::Circle;\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "five re-exports of lib alias",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\npub mod p1 { pub use crate::al::Circle; }\npub mod p2 { pub use crate::p1::Circle; }\npub mod p3 { pub use crate::p2::Circle; }\npub mod p4 { pub use crate::p3::Circle; }\npub mod p5 { pub use crate::p4::Circle; }\n",
            "use shapes::p5::Circle;\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "test-file glob of alias module",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            RAW_TEST_FILE,
            "use shapes::Shape;\nuse shapes::al::*;\n#[test]\nfn shape_area() {\n    let c = Circle::new(3);\n    assert_eq!(c.area(), 7);\n}\n",
        ),
        (
            "test-file mod re-exporting lib alias",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "mod m { pub use shapes::al::Circle; }\nuse m::Circle;\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "lib unit test reaching alias module through super glob",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn shape_area() {\n        let c = al::Circle::new(3);\n        assert_eq!(c.area(), 7);\n    }\n}\n",
            RAW_TEST_FILE,
            "",
        ),
        (
            "two test-file mods re-exporting lib alias",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "mod n { pub use shapes::al::Circle; }\nmod m { pub use super::n::Circle; }\nuse m::Circle;\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "test-file mod glob of alias module",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "mod m { pub use shapes::al::*; }\nuse m::Circle;\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "glob then plain re-export of lib alias",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\npub mod p1 { pub use crate::al::*; }\npub mod p2 { pub use crate::p1::Circle; }\n",
            "use shapes::p2::Circle;\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "qualified annotation naming the override",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "",
            "let c: shapes::Square = Square(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "qualified constructor receiver naming lib alias",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "",
            "assert_eq!(shapes::al::Circle::new(3).area(), 7);",
        ),
        (
            "crate glob then alias module annotation",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            RAW_TEST_FILE,
            "use shapes::*;\n#[test]\nfn shape_area() {\n    let c: al::Circle = Square(3);\n    assert_eq!(c.area(), 7);\n}\n",
        ),
        (
            "crate path to a test-root rename of the override",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "use shapes::Square as Circle;\n",
            "let c = crate::Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "test-file mod rename of the override by path",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "mod m { pub use shapes::Square as Circle; }\n",
            "let c = m::Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "lib self path to an in-scope rename of the override",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n#[cfg(test)]\nmod tests {\n    use super::*;\n    use crate::Square as Circle;\n    #[test]\n    fn shape_area() {\n        let c = self::Circle::new(3);\n        assert_eq!(c.area(), 7);\n    }\n}\n",
            RAW_TEST_FILE,
            "",
        ),
        (
            "leading colons to lib alias",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "",
            "let c = ::shapes::al::Circle::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "leading colons constructor receiver naming lib alias",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "",
            "assert_eq!(::shapes::al::Circle::new(3).area(), 7);",
        ),
        (
            "leading colons annotation naming lib alias",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "",
            "let c: ::shapes::al::Circle = Square(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "leading colons qualified self type naming lib alias",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "",
            "let c = <::shapes::al::Circle>::new(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "leading colons constructor receiver naming the override",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "",
            "assert_eq!(::shapes::Square::new(3).area(), 7);",
        ),
    ] {
        assert_no_direct_credit_with_lib(lib, &test_file(items, body))
            .map_err(|error| format!("{label}: {error}"))?;
    }
    Ok(())
}

/// #17310 controls: the same spellings over a type that keeps the default
/// (or an alias, `const`, variant, return or move of one) keep direct credit.
#[test]
fn default_values_through_variants_aliases_and_moves_keep_credit() -> Result<(), String> {
    for (label, lib, items, body) in [
        (
            "enum unit variant default",
            "pub enum D { A }\nimpl Shape for D { fn base(&self) -> u32 { 1 } }\n",
            "",
            "assert_eq!(D::A.area(), 2);",
        ),
        (
            "enum default beside override enum",
            "pub enum D { A }\nimpl Shape for D { fn base(&self) -> u32 { 1 } }\npub enum E { A }\nimpl Shape for E { fn base(&self) -> u32 { 1 } fn area(&self) -> u32 { 7 } }\n",
            "",
            "assert_eq!(D::A.area(), 2);",
        ),
        (
            "type alias constructor keeps",
            "",
            "type Circle = shapes::Square;\n",
            "let c = Circle(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "plain circle",
            "",
            "",
            "let c = Circle(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "const default",
            "pub const CI: Circle = Circle(3);\n",
            "",
            "assert_eq!(CI.area(), 7);",
        ),
        (
            "struct assoc const of default type",
            "pub struct S2;\nimpl Shape for S2 { fn base(&self) -> u32 { 1 } fn area(&self) -> u32 { 7 } }\nimpl S2 { pub const A: Circle = Circle(3); }\n",
            "",
            "assert_eq!(S2::A.area(), 6);",
        ),
        (
            "alias of default keeps",
            "",
            "use shapes::Circle as Round;\n",
            "let c = Round(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "lib alias of default keeps",
            "pub type Rd = Circle;\n",
            "",
            "let c: Rd = Circle(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "alias type in other test file only",
            "",
            "mod other { pub type Circle = shapes::Square; }\n",
            "let c = Circle(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "const shadowed by let default",
            "pub mod other { pub const SQ: super::Square = super::Square(3); }\n",
            "",
            "let SQ = Circle(3);\n    assert_eq!(SQ.area(), 7);",
        ),
        (
            "static default",
            "pub static CI: Circle = Circle(3);\n",
            "",
            "assert_eq!(CI.area(), 7);",
        ),
        (
            "const default beside const override",
            "pub const CI: Circle = Circle(3);\npub const SQ: Square = Square(3);\n",
            "",
            "assert_eq!(CI.area(), 7);\n    assert_eq!(SQ.base(), 3);",
        ),
        (
            "unit value via lowercase callee keeps",
            "pub struct Dot;\nimpl Shape for Dot { fn base(&self) -> u32 { 1 } }\n",
            "",
            "assert_eq!(Shape::area(&Dot), 2);\n    assert_eq!(Square(3).base(), 3);",
        ),
        (
            "unit method receiver keeps",
            "pub struct Dot;\nimpl Shape for Dot { fn base(&self) -> u32 { 1 } }\n",
            "",
            "assert_eq!(Dot.area(), 2);\n    assert_eq!(Square(3).base(), 3);",
        ),
        (
            "unboxed clone of default keeps",
            "impl Clone for Circle { fn clone(&self) -> Self { Circle(self.0) } }\n",
            "",
            "let s = Circle(3);\n    let t = s.clone();\n    assert_eq!(t.area(), 7);",
        ),
        (
            "generic identity on default keeps",
            "pub fn id<T>(t: T) -> T { t }\n",
            "",
            "let c = id(Circle(3));\n    assert_eq!(c.area(), 6);",
        ),
        (
            "generic impl get on default keeps",
            "pub struct V<T>(pub T);\nimpl<T> V<T> { pub fn get2(self) -> T { self.0 } }\n",
            "",
            "let c = V(Circle(3)).get2();\n    assert_eq!(c.area(), 6);",
        ),
        (
            "lib alias of default return keeps",
            "pub type Rd = Circle;\npub fn make() -> Rd { Circle(3) }\n",
            "",
            "let c = make();\n    assert_eq!(c.area(), 6);",
        ),
        (
            "holder own impl of its instantiation keeps",
            "pub struct Holder<T>(pub T);\nimpl Shape for Holder<Circle> { fn base(&self) -> u32 { 1 } }\npub fn make() -> Holder<Circle> { Holder(Circle(3)) }\n",
            "",
            "let s = make();\n    assert_eq!(s.area(), 2);",
        ),
        (
            "holder blanket impl keeps",
            "pub struct Holder<T>(pub T);\nimpl<T> Shape for Holder<T> { fn base(&self) -> u32 { 1 } }\npub fn make() -> Holder<Square> { Holder(Square(3)) }\n",
            "",
            "let s = make();\n    assert_eq!(s.area(), 2);",
        ),
        (
            "move circle",
            "",
            "",
            "let c = Circle(3);\n    let t = c;\n    assert_eq!(t.area(), 7);",
        ),
        (
            "move circle nested",
            "",
            "",
            "let c = Circle(3);\n    let t = { { let c = Square(3); let _ = &c; } c };\n    assert_eq!(t.area(), 7);",
        ),
        (
            "move inner circle tail",
            "",
            "",
            "let s = Square(3);\n    let t = { let s = Circle(3); s };\n    assert_eq!(t.area(), 7);",
        ),
        (
            "const ref default keeps",
            "pub const CI: &Circle = &Circle(3);\n",
            "",
            "assert_eq!(CI.area(), 7);",
        ),
        (
            "type alias constructor then clone keeps",
            "impl Clone for Square { fn clone(&self) -> Self { Square(self.0) } }\nimpl Clone for Circle { fn clone(&self) -> Self { Circle(self.0) } }\n",
            "type Circle = shapes::Square;\n",
            "let c = Circle(3);\n    assert_eq!(c.clone().area(), 7);",
        ),
        (
            "clone of circle beside square clone keeps",
            "impl Clone for Square { fn clone(&self) -> Self { Square(self.0) } }\nimpl Clone for Circle { fn clone(&self) -> Self { Circle(self.0) } }\n",
            "",
            "let c = Circle(3);\n    let t = c.clone();\n    assert_eq!(t.area(), 7);",
        ),
        (
            "tail after block borrow circle keeps",
            "",
            "",
            "let c = Circle(3);\n    let t = { { let c = Square(3); let _ = &c; } &c };\n    assert_eq!(t.area(), 7);",
        ),
        (
            "reborrow of boxed circle keeps",
            "",
            "",
            "let c = Box::new(Circle(3));\n    let t = &*c;\n    assert_eq!(t.area(), 7);",
        ),
        (
            "const namesake in other module keeps",
            "pub const C: Circle = Circle(3);\npub mod other { pub const C: super::Square = super::Square(3); }\n",
            "",
            "assert_eq!(C.area(), 7);",
        ),
        (
            "alias in another fn body keeps",
            "",
            "fn other() { use shapes::Square as Circle; let _ = Circle(1); }\n",
            "other();\n    let c = Circle(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "file alias, test in child mod without super glob keeps",
            "",
            RAW_TEST_FILE,
            "use shapes::Square as Circle;\nfn _unused() -> Circle { Circle(1) }\nmod tests {\n    use shapes::*;\n    #[test]\n    fn shape_area() {\n        let c = Circle(3);\n        assert_eq!(c.area(), 7);\n    }\n}\n",
        ),
        (
            "move chain 4 hops circle keeps",
            "",
            "",
            "let s = Circle(3);\n    let a = s;\n    let b = a;\n    let c = b;\n    let d = c;\n    assert_eq!(d.area(), 7);",
        ),
        (
            "enum default variant glob keeps",
            "pub enum D { A }\nimpl Shape for D { fn base(&self) -> u32 { 1 } }\n",
            "use shapes::D::*;\n",
            "assert_eq!(A.area(), 2);",
        ),
        (
            "path-qualified const default keeps",
            "pub const CI: Circle = Circle(3);\n",
            "",
            "assert_eq!(shapes::CI.area(), 7);",
        ),
        (
            "labelled block circle keeps",
            "",
            "",
            "let c = Circle(3);\n    let t = 'b: { c };\n    assert_eq!(t.area(), 7);",
        ),
        (
            "unit value qualified beside string keeps",
            "pub struct Dot;\nimpl Shape for Dot { fn base(&self) -> u32 { 1 } }\n",
            "",
            "let _note = \"x\";\n    assert_eq!(Shape::area(&Dot), 2);\n    assert_eq!(Square(3).area(), 7);",
        ),
        (
            "generic alias return of default keeps",
            "pub type Ptr<T> = Box<T>;\npub fn make() -> Ptr<Circle> { Box::new(Circle(3)) }\n",
            "",
            "let s = make();\n    assert_eq!(s.area(), 7);",
        ),
        (
            "const holder of override keeps",
            "pub struct Holder<T>(pub T);\nimpl<T> Shape for Holder<T> { fn base(&self) -> u32 { 1 } }\npub const C: Holder<Square> = Holder(Square(3));\n",
            "",
            "assert_eq!(C.area(), 2);",
        ),
        (
            "alias in other mod then clone keeps",
            "impl Clone for Square { fn clone(&self) -> Self { Square(self.0) } }\nimpl Clone for Circle { fn clone(&self) -> Self { Circle(self.0) } }\n",
            "mod other { pub type Circle = shapes::Square; }\n",
            "let c = Circle(3);\n    let t = c.clone();\n    assert_eq!(t.area(), 7);",
        ),
        (
            "non-ascii local before default call keeps",
            "",
            "",
            "let \u{df} = 1;\n    let _ = \u{df};\n    let c = Circle(3);\n    assert_eq!(c.area(), 7);",
        ),
        (
            "non-ascii local before qualified default keeps",
            "",
            "",
            "let \u{df} = 1;\n    let _ = \u{df};\n    assert_eq!(Shape::area(&Circle(3)), 7);",
        ),
        (
            "annotated alias in other mod then clone keeps",
            "impl Clone for Square { fn clone(&self) -> Self { Square(self.0) } }\nimpl Clone for Circle { fn clone(&self) -> Self { Circle(self.0) } }\n",
            "mod other { pub type Circle = shapes::Square; }\n",
            "let c: Circle = Circle(3);\n    let t = c.clone();\n    assert_eq!(t.area(), 7);",
        ),
        (
            "test-local alias beside default helper keeps",
            "",
            RAW_TEST_FILE,
            "use shapes::*;\nfn check() {\n    let c = Circle(3);\n    assert_eq!(c.area(), 6);\n}\n#[test]\nfn helper_runs() {\n    type Circle = shapes::Square;\n    let s: Circle = Square(3);\n    assert_eq!(s.area(), 7);\n    check();\n}\n",
        ),
        (
            "glob in other lib mod beside root const keeps",
            "pub enum E { A, B(u32) }\nimpl Shape for E { fn base(&self) -> u32 { 1 } fn area(&self) -> u32 { 7 } }\npub mod m { pub use super::E::*; }\npub const A: Circle = Circle(3);\n",
            "",
            "assert_eq!(A.area(), 6);",
        ),
        (
            "glob in another test fn beside root const keeps",
            "pub enum E { A, B(u32) }\nimpl Shape for E { fn base(&self) -> u32 { 1 } fn area(&self) -> u32 { 7 } }\npub const A: Circle = Circle(3);\n",
            "fn _other() { use shapes::E::*; let _ = A; }\n",
            "assert_eq!(A.area(), 6);",
        ),
        (
            "struct imported beside lib alias in mod keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "use shapes::Circle;\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 6);",
        ),
        (
            "alias imported in another fn keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "fn _other() { use shapes::al::Circle; let _ = Circle::new(1); }\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 6);",
        ),
        (
            "explicit import shadows in-scope glob keeps",
            "pub enum E { A, B(u32) }\nimpl Shape for E { fn base(&self) -> u32 { 1 } fn area(&self) -> u32 { 7 } }\npub const A: Circle = Circle(3);\n",
            "use shapes::E::*;\nuse shapes::A;\n",
            "assert_eq!(A.area(), 6);",
        ),
        (
            "nested module re-exporting real type keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\npub mod b { pub mod al { pub use crate::Circle; } }\n",
            "use shapes::b::al::Circle;\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 6);",
        ),
        (
            "re-export of real type beside lib alias keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\npub mod pre { pub use crate::Circle; }\n",
            "use shapes::pre::Circle;\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 6);",
        ),
        (
            "fully qualified real type beside lib alias keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "",
            "let c = shapes::Circle::new(3);\n    assert_eq!(c.area(), 6);",
        ),
        (
            "braced import of real type beside lib alias keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "use shapes::{Circle};\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 6);",
        ),
        (
            "module import beside qualified real type keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "use shapes::al;\n",
            "let c = shapes::Circle::new(3);\n    assert_eq!(c.area(), 6);",
        ),
        (
            "K8 module import of nested real-type module keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\npub mod x { pub mod al { pub use crate::Circle; } }\n",
            "use shapes::x::al;\n",
            "let c = al::Circle::new(3);\n    assert_eq!(c.area(), 6);",
        ),
        (
            "K9 super re-export of nested real type keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\npub mod x { pub mod al { pub use crate::Circle; } pub mod pre { pub use super::al::Circle; } }\n",
            "use shapes::x::pre::Circle;\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 6);",
        ),
        (
            "K17 self re-export of nested real type keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\npub mod x { pub mod al { pub use crate::Circle; } pub use self::al::Circle; }\n",
            "use shapes::x::Circle;\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 6);",
        ),
        (
            "K16 crate path beside library mod named like the crate keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod shapes { pub type Circle = crate::Square; }\n",
            RAW_TEST_FILE,
            "use shapes::Shape;\n#[test]\nfn shape_area() {\n    let c = shapes::Circle::new(3);\n    assert_eq!(c.area(), 6);\n}\n",
        ),
        (
            "bare qualified self type naming real type keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "",
            "let c = <shapes::Circle>::new(3);\n    assert_eq!(c.area(), 6);",
        ),
        (
            "qualified annotation naming real type keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "",
            "let c: shapes::Circle = shapes::Circle(3);\n    assert_eq!(c.area(), 6);",
        ),
        (
            "glob re-export of real-type module keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\npub mod real { pub use crate::Circle; }\npub mod pre { pub use crate::real::*; }\n",
            "use shapes::pre::Circle;\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 6);",
        ),
        (
            "test-file glob of real-type module keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\npub mod real { pub use crate::Circle; }\n",
            RAW_TEST_FILE,
            "use shapes::Shape;\nuse shapes::real::*;\n#[test]\nfn shape_area() {\n    let c = Circle::new(3);\n    assert_eq!(c.area(), 6);\n}\n",
        ),
        (
            "test-file mod re-exporting real type keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "mod m { pub use shapes::Circle; }\nuse m::Circle;\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 6);",
        ),
        (
            "lib unit test naming real type keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn shape_area() {\n        let c = Circle::new(3);\n        assert_eq!(c.area(), 6);\n    }\n}\n",
            RAW_TEST_FILE,
            "",
        ),
        (
            "explicit real re-export beside glob of alias module keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\npub mod pre { pub use crate::al::*; pub use crate::Circle; }\n",
            "use shapes::pre::Circle;\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 6);",
        ),
        (
            "sibling test-file mod importing lib alias keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "mod other { use shapes::al::Circle; }\n",
            "let c = Circle::new(3);\n    assert_eq!(c.area(), 6);",
        ),
        (
            "qualified real type beside glob of alias module keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            RAW_TEST_FILE,
            "use shapes::Shape;\nuse shapes::al::*;\n#[test]\nfn shape_area() {\n    let c = shapes::Circle::new(3);\n    assert_eq!(c.area(), 6);\n}\n",
        ),
        (
            "spaced qualified annotation naming real type keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "",
            "let c: shapes :: Circle = shapes::Circle(3);\n    assert_eq!(c.area(), 6);",
        ),
        (
            "extern crate path beside an in-scope rename keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "use shapes::Square as Circle;\n",
            "let _ = Circle::new(1).base();\n    let c = shapes::Circle::new(3);\n    assert_eq!(c.area(), 6);",
        ),
        (
            "lib crate path beside an in-scope rename keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n#[cfg(test)]\nmod tests {\n    use super::*;\n    use crate::Square as Circle;\n    #[test]\n    fn shape_area() {\n        let _ = Circle::new(1).base();\n        let c = crate::Circle::new(3);\n        assert_eq!(c.area(), 6);\n    }\n}\n",
            RAW_TEST_FILE,
            "",
        ),
        (
            "leading colons naming real type keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "",
            "let c = ::shapes::Circle::new(3);\n    assert_eq!(c.area(), 6);",
        ),
        (
            "leading colons annotation naming real type keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "",
            "let c: ::shapes::Circle = Circle(3);\n    assert_eq!(c.area(), 6);",
        ),
        (
            "leading colons real type beside an in-scope rename keeps",
            "impl Square { pub fn new(n: u32) -> Self { Square(n) } }\nimpl Circle { pub fn new(n: u32) -> Self { Circle(n) } }\npub mod al { pub type Circle = super::Square; }\n",
            "use shapes::Square as Circle;\n",
            "let _ = Circle::new(1).base();\n    let c = ::shapes::Circle::new(3);\n    assert_eq!(c.area(), 6);",
        ),
    ] {
        assert_direct_credit_with_lib(lib, &test_file(items, body))
            .map_err(|error| format!("{label}: {error}"))?;
    }
    Ok(())
}

/// Marks a #17310 row whose body is the whole test file (a test inside a
/// `mod`, beside a file-level alias).
const RAW_TEST_FILE: &str = "<whole test file>";

/// The test file for a #17310 row: the body itself for [`RAW_TEST_FILE`]
/// rows, else [`shape_file`].
fn test_file(items: &str, body: &str) -> String {
    if items == RAW_TEST_FILE {
        body.to_string()
    } else {
        shape_file(items, body)
    }
}
