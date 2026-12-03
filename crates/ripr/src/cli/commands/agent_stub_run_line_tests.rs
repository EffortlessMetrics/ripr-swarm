use super::run_line;
use crate::app::test_stub::TargetLookup;

#[test]
fn unestablished_target_says_the_file_is_not_a_registered_cargo_target() {
    let none = TargetLookup::NotRegistered;
    let line = run_line(None, true, Some(&none), "tests/discount.rs");
    assert!(line.contains("tests/discount.rs is not a registered cargo test target"));
    assert!(!line.contains("cargo test --"));
    let unresolved = run_line(None, true, Some(&TargetLookup::Unresolved), "tests/d.rs");
    assert!(unresolved.contains("is not established"));
    assert!(!unresolved.contains("not a registered"));
    assert_eq!(
        run_line(Some("cargo test --test x t"), true, None, "tests/x.rs"),
        "Run it: cargo test --test x t"
    );
    assert!(run_line(None, false, None, "tests/x.rs").contains("no Cargo package owns"));
}
