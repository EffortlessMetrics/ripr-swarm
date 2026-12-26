#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::awaited_wherever_named;

const HELPER: &str = "fn check(q: u32, e: bool) { assert_eq!(over(q).await, e); }";

fn admitted(test_body: &str) -> bool {
    awaited_wherever_named(&format!("fn t() {{ {test_body} }}"), HELPER, "check")
}

#[test]
fn a_helper_awaited_on_the_spot_is_admitted() {
    assert!(admitted("check(10, false).await;"));
    assert!(admitted("check(10, false).await; check(11, true).await;"));
    assert!(admitted("if ready() { check(10, false).await; }"));
}

#[test]
fn a_helper_future_the_test_may_not_poll_is_refused() {
    for body in [
        "check(10, false);",
        "let _ = check(10, false);",
        "let f = check(10, false); f.await;",
        "tokio::spawn(check(10, false));",
        "tokio::spawn(check(10, false)).await.unwrap();",
        "timeout(D, check(10, false)).await;",
        "let f = async { check(10, false).await; };",
        "let f = || async move { check(10, false).await };",
        "fn inner() { check(10, false).await; }",
        "tokio::join!(check(10, false));",
        "check(10, false).await; drop(check);",
        "check(10, false).await; let _ = check(11, true);",
        "m::check(10, false).await;",
        "x.check(10, false).await;",
        "other(10, false).await;",
    ] {
        assert!(!admitted(body), "{body}");
    }
}

#[test]
fn a_helper_that_defers_its_own_code_is_refused() {
    for helper in [
        "fn check(q: u32) { let f = async { assert!(over(q).await) }; }",
        "fn check(q: u32) { let f = || assert!(sync_over(q)); }",
    ] {
        assert!(
            !awaited_wherever_named("fn t() { check(10).await; }", helper, "check"),
            "{helper}"
        );
    }
    assert!(!awaited_wherever_named(
        "fn t() { check(10).await; }",
        "fn check(",
        "check"
    ));
}
