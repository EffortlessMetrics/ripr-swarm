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
    fixture_git_ok(&root, &["config", "commit.gpgsign", "false"])?;
    fixture_git_ok(&root, &["config", "user.name", "fixture"])?;
    fixture_git_ok(&root, &["config", "user.email", "fixture@example.invalid"])?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    write(
        &root,
        "src/lib.rs",
        &format!(
            "{}{lib_items}",
            LIB_BASE.replace("self.base() * 2 }", "self.base() * 2 + 1 }")
        ),
    )?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "head"])?;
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
