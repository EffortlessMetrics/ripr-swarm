#![cfg(not(ripr_lib_test_skip = "analysis::probes"))]
use super::DeclarationOnlyLines;

const SOURCE: &str = "pub struct X(pub u32);
pub trait Shape {
    fn area(&self) -> u32;
    fn sides(&self) -> u32 {
        4
    }
    const LIMIT: u32 = 3;
}
pub trait Marker {}
impl Marker for X {}
unsafe impl Send for X {}
impl !Unpin for X {}
pub trait Named {
    fn label(&self) -> u32 {
        7
    }
}
impl Named for X {}
impl Drop for X {
    fn drop(&mut self) {}
}
impl Shape for X {
    fn area(&self) -> u32 {
        self.0
    }
}
impl From<u32> for X {}
";

#[test]
fn bodiless_trait_methods_empty_traits_and_marker_impls_are_declaration_only() {
    let lines = DeclarationOnlyLines::of(Some(SOURCE));
    for line in [3, 9, 10, 11, 12] {
        assert!(lines.contains(line), "line {line} declares only");
    }
}

#[test]
fn default_methods_constants_and_impls_that_change_calls_keep_their_lines() {
    let lines = DeclarationOnlyLines::of(Some(SOURCE));
    // Line 1: a struct. 2: a trait with items. 4-6: a default method. 7: an
    // associated constant. 18: an empty impl of a trait with a default
    // method. 19-21: `Drop`. 22-26: an impl with a body. 27: a generic trait.
    for line in [1, 2, 4, 5, 6, 7, 18, 19, 20, 21, 22, 23, 24, 27] {
        assert!(!lines.contains(line), "line {line} keeps its probe");
    }
}

#[test]
fn a_same_named_local_trait_with_items_is_not_the_standard_marker() {
    let source = "pub trait Send {\n    fn go(&self) -> u32 {\n        1\n    }\n}\npub struct Y;\nimpl Send for Y {}\n";
    assert!(!DeclarationOnlyLines::of(Some(source)).contains(7));
}

#[test]
fn a_line_with_other_code_or_an_unclean_parse_keeps_its_probe() {
    let shared = "pub struct X;\nimpl Send for X {} pub fn f() -> u32 { 1 }\n";
    assert!(!DeclarationOnlyLines::of(Some(shared)).contains(2));
    let broken = "pub struct X;\nimpl Send for X {}\nfn (\n";
    assert!(!DeclarationOnlyLines::of(Some(broken)).contains(2));
    assert!(!DeclarationOnlyLines::of(None).contains(1));
}
