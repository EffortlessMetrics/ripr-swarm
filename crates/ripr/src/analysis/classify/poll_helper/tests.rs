#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::poll_helper"))]
use super::*;

fn polls(source: &str) -> bool {
    let tokens = drop_std_prefixes(tokenize(&mask_comments_and_strings(source)));
    [IF_LET, MATCH]
        .iter()
        .any(|template| matches_template(&tokens, &tokenize(template)))
}

const HELPER: &str = "fn block_on<F: Future>(fut: F) -> F::Output {
        let mut fut = pin!(fut);
        let mut cx = Context::from_waker(Waker::noop());
        loop {
            if let Poll::Ready(v) = fut.as_mut().poll(&mut cx) {
                return v;
            }
        }
    }";

#[test]
fn the_polling_loop_is_a_helper() {
    assert!(polls(HELPER));
}

#[test]
fn the_match_spelling_and_std_paths_are_a_helper() {
    assert!(polls(
        "fn run<T: Future>(f: T) -> T::Output {
                let mut g = std::pin::pin!(f);
                let mut c = std::task::Context::from_waker(std::task::Waker::noop());
                loop {
                    match g.as_mut().poll(&mut c) {
                        Poll::Ready(out) => return out,
                        Poll::Pending => {}
                    }
                }
            }"
    ));
}

#[test]
fn a_helper_that_changes_the_output_is_not_one() {
    assert!(!polls(&HELPER.replace("return v;", "return v + 1;")));
}

#[test]
fn a_helper_with_a_second_exit_is_not_one() {
    assert!(!polls(
        &HELPER.replace("loop {", "if false { return todo!(); } loop {")
    ));
}

#[test]
fn the_context_must_not_shadow_the_pinned_future() {
    assert!(!polls(
        &HELPER
            .replace("let mut cx =", "let mut fut =")
            .replace("&mut cx", "&mut fut")
    ));
}

#[test]
fn polling_a_different_binding_is_not_a_helper() {
    assert!(!polls(&HELPER.replace("fut.as_mut()", "other.as_mut()")));
}

fn strip(operand: &str) -> Option<&str> {
    let helpers = BTreeSet::from(["block_on".to_string()]);
    strip_helper_call(operand, &helpers)
}

#[test]
fn a_helper_call_reads_as_its_argument() {
    assert_eq!(strip("block_on(add_tax(100))"), Some("add_tax(100)"));
    assert_eq!(strip(" block_on (f(&[1, 2]))"), Some("f(&[1, 2])"));
}

#[test]
fn only_a_complete_call_of_a_verified_name_is_stripped() {
    assert_eq!(strip("block_on(a(1)).unwrap()"), None);
    assert_eq!(strip("block_on(a(1)) + 1"), None);
    assert_eq!(strip("other(a(1))"), None);
    assert_eq!(strip("rt.block_on(a(1))"), None);
    assert_eq!(strip("block_on"), None);
}
