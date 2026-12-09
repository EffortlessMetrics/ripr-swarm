#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::diff_scope_filter"))]
use super::*;
use std::path::Path;

fn filter(include: &[&str], exclude: &[&str]) -> Result<DiffScopeFilter, String> {
    DiffScopeFilter::new(
        include.iter().map(|p| p.to_string()),
        exclude.iter().map(|p| p.to_string()),
    )
}

#[test]
fn an_empty_filter_admits_everything_and_leaves_identity_alone() -> Result<(), String> {
    let open = DiffScopeFilter::default();
    assert!(open.is_unrestricted());
    assert!(open.admits(Path::new("src/lib.rs")));
    assert_eq!(open.identity_suffix(), None);
    assert_eq!(filter(&[], &[])?, open);
    Ok(())
}

#[test]
fn a_literal_pattern_names_a_file_or_a_directory_not_a_prefix() -> Result<(), String> {
    let scope = filter(&["src/lib.rs", "crates/api/"], &[])?;
    assert!(scope.admits(Path::new("src/lib.rs")));
    assert!(scope.admits(Path::new("crates/api/src/main.rs")));
    assert!(!scope.admits(Path::new("src/lib.rs.bak")));
    assert!(!scope.admits(Path::new("crates/api-extra/src/main.rs")));
    Ok(())
}

#[test]
fn glob_patterns_use_the_shared_dialect() -> Result<(), String> {
    let scope = filter(&["src/**/*.rs"], &[])?;
    assert!(scope.admits(Path::new("src/a/b/c.rs")));
    assert!(scope.admits(Path::new("src/c.rs")));
    assert!(!scope.admits(Path::new("tests/c.rs")));
    Ok(())
}

#[test]
fn exclude_wins_over_include_and_works_alone() -> Result<(), String> {
    let both = filter(&["src"], &["src/big.rs"])?;
    assert!(both.admits(Path::new("src/lib.rs")));
    assert!(!both.admits(Path::new("src/big.rs")));
    let only_exclude = filter(&[], &["vendor", "**/*.pb.rs"])?;
    assert!(only_exclude.admits(Path::new("src/lib.rs")));
    assert!(!only_exclude.admits(Path::new("vendor/dep/lib.rs")));
    assert!(!only_exclude.admits(Path::new("src/api.pb.rs")));
    Ok(())
}

#[test]
fn a_pattern_that_cannot_name_a_repository_file_is_refused() {
    for bad in [
        "",
        "  ",
        "/etc/passwd",
        concat!("C", ":/x"),
        "../outside",
        "a/../b",
    ] {
        let refusal = filter(&[bad], &[]).err().unwrap_or_default();
        assert!(refusal.contains("--path pattern"), "{bad:?}: {refusal}");
    }
    let refusal = filter(&[], &[".."]).err().unwrap_or_default();
    assert!(refusal.contains("--exclude pattern"), "{refusal}");
}

#[test]
fn bounded_flags_cap_a_long_pattern_list() -> Result<(), String> {
    let many: Vec<String> = (0..40)
        .map(|index| format!("generated/dir{index}"))
        .collect();
    let scope = DiffScopeFilter::new(Vec::new(), many)?;
    let bounded = scope.flags_bounded();
    assert!(bounded.chars().count() < 160, "{bounded}");
    assert!(bounded.ends_with("(40 pattern(s) in total)"), "{bounded}");
    assert!(scope.flags().chars().count() > 512);
    Ok(())
}

#[test]
fn flags_and_identity_are_order_stable() -> Result<(), String> {
    let a = filter(&["b", "a"], &["z"])?;
    let b = filter(&["a", "b"], &["z"])?;
    assert_eq!(a.identity_suffix(), b.identity_suffix());
    assert_eq!(a.flags(), "--path b --path a --exclude z");
    assert_ne!(
        a.identity_suffix(),
        filter(&["a", "b"], &[])?.identity_suffix()
    );
    Ok(())
}
