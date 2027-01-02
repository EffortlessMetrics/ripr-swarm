#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::*;

/// Whether `source` may leave before its first call, and how many macro
/// arguments were read for that.
fn read(source: &str) -> (bool, usize) {
    let file = ra_ap_syntax::SourceFile::parse(source, ra_ap_syntax::Edition::CURRENT).tree();
    let call = file.syntax().descendants().find_map(ast::CallExpr::cast);
    MACRO_ARGUMENT_SCANS.with(|count| count.set(0));
    let leaves = macro_argument_may_leave(file.syntax(), call.as_ref().map(AstNode::syntax));
    (leaves, MACRO_ARGUMENT_SCANS.with(std::cell::Cell::get))
}

/// Each brace group read the whole outer argument again (#23486).
#[test]
fn an_argument_with_many_groups_is_read_at_most_once() {
    let groups = |inner: &str| format!("P {{ n: {inner} }}.n + ").repeat(200);
    let test = |inner: &str| format!("fn t() {{ m!({}0); f(1); }}", groups(inner));
    assert_eq!(read(&test("1")), (false, 0));
    assert_eq!(read(&test("g()?")), (true, 1));
    assert_eq!(read(&test("v.map(|x| x?)")), (false, 1));
}

/// The kept answer belongs to one argument: the next macro is read afresh.
#[test]
fn a_kept_answer_is_not_used_for_another_argument() {
    let closure = "m!({ v.map(|x| x?) });";
    let leaves = "m!({ g()? });";
    assert_eq!(
        read(&format!("fn t() {{ {closure} {leaves} f(1); }}")),
        (true, 2)
    );
    assert_eq!(
        read(&format!("fn t() {{ {closure} {closure} f(1); }}")),
        (false, 2)
    );
}

#[test]
fn only_what_runs_before_the_call_leaves() {
    assert!(read("fn t() { m!({ return }); f(1); }").0);
    assert!(!read("fn t() { f(1); m!({ return }); }").0);
    assert!(!read("fn t() { macro_rules! m { () => { return } } f(1); }").0);
}
