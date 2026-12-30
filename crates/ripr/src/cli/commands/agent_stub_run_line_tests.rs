#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::run_line;
use crate::app::test_stub::TargetLookup;

#[test]
fn unestablished_target_says_the_file_is_not_a_registered_cargo_target() {
    let none = TargetLookup::NotRegistered;
    let line = run_line(None, true, Some(&none), "tests/discount.rs", None);
    assert!(line.contains("tests/discount.rs is not a registered cargo test target"));
    assert!(!line.contains("cargo test --"));
    let unresolved = run_line(
        None,
        true,
        Some(&TargetLookup::Unresolved),
        "tests/d.rs",
        None,
    );
    assert!(unresolved.contains("is not established"));
    assert!(!unresolved.contains("not a registered"));
    assert_eq!(
        run_line(
            Some("cargo test --test x t"),
            true,
            None,
            "tests/x.rs",
            None
        ),
        "Run it: cargo test --test x t"
    );
    assert!(run_line(None, false, None, "tests/x.rs", None).contains("no Cargo package owns"));
}

/// #16061: with discovery off, the line names the exact `[[test]]` entry and
/// the command that runs the stub once it is registered.
#[test]
fn unregistered_target_with_a_registration_names_the_entry_and_the_run() {
    let hint = super::RegistrationHint {
        manifest: "pkg/Cargo.toml".to_string(),
        entry: crate::app::test_stub::TestTargetRegistration {
            name: "discount_boundary".to_string(),
            path: "tests/discount_boundary.rs".to_string(),
        },
        run_after: Some(
            "cargo test --manifest-path pkg/Cargo.toml --test discount_boundary t".to_string(),
        ),
    };
    let line = run_line(
        None,
        true,
        Some(&TargetLookup::NotRegistered),
        "pkg/tests/discount_boundary.rs",
        Some(&hint),
    );
    assert_eq!(
        line,
        "Run it: pkg/tests/discount_boundary.rs is not a registered cargo test target because test auto-discovery is off for this package, so no command is offered. Register it by adding these lines to pkg/Cargo.toml:\n  [[test]]\n  name = \"discount_boundary\"\n  path = \"tests/discount_boundary.rs\"\nThen run it: cargo test --manifest-path pkg/Cargo.toml --test discount_boundary t"
    );
    // An unresolved lookup never borrows the registration text.
    let unresolved = run_line(
        None,
        true,
        Some(&TargetLookup::Unresolved),
        "tests/d.rs",
        Some(&hint),
    );
    assert!(!unresolved.contains("[[test]]"), "{unresolved}");
}

/// Target names and manifest paths are repository text: none adds a line.
#[test]
fn repository_text_cannot_add_lines_to_the_run_line() {
    let run = run_line(Some("cargo test\nrm x"), true, None, "t.rs", None);
    assert_eq!(run.lines().count(), 1, "{run}");
    let none = run_line(None, false, None, "a\nb\u{1b}.rs", None);
    assert_eq!(none.lines().count(), 1, "{none}");
    assert!(!none.contains('\u{1b}'));
    let hint = super::RegistrationHint {
        manifest: "p\nq/Cargo.toml".to_string(),
        entry: crate::app::test_stub::TestTargetRegistration {
            name: "t".to_string(),
            path: "tests/t.rs".to_string(),
        },
        run_after: Some("cargo test\nx".to_string()),
    };
    let registered = run_line(
        None,
        true,
        Some(&TargetLookup::NotRegistered),
        "t.rs",
        Some(&hint),
    );
    assert_eq!(registered.lines().count(), 5, "{registered}");
}
