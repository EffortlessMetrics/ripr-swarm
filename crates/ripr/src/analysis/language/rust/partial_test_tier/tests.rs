#![cfg(not(ripr_lib_test_skip = "analysis::language::rust"))]
use super::*;

#[test]
fn rust_test_paths_sort_after_production() {
    for (path, tier) in [
        ("src/lib.rs", 0),
        ("crates/a/src/parse.rs", 0),
        ("tests/cli.rs", 1),
        ("crates/a/tests/cli.rs", 1),
        ("src/parse/tests.rs", 1),
        ("src/parse_tests.rs", 1),
        ("src/test_support.rs", 1),
        ("src/contest.rs", 0),
    ] {
        assert_eq!(
            partial_selection_test_tier(Path::new(path), LanguageId::Rust),
            tier,
            "{path}"
        );
    }
}

#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_test_paths_sort_after_production() {
    for (path, language, tier) in [
        ("src/logic/createFormControl.ts", LanguageId::TypeScript, 0),
        ("scripts/rollup/config.js", LanguageId::JavaScript, 0),
        ("src/__tests__/useForm.test.tsx", LanguageId::TypeScript, 1),
        ("src/__tests__/helpers.ts", LanguageId::TypeScript, 1),
        ("e2e/devtool.spec.ts", LanguageId::TypeScript, 1),
        ("test/body-size.js", LanguageId::JavaScript, 1),
    ] {
        assert_eq!(
            partial_selection_test_tier(Path::new(path), language),
            tier,
            "{path}"
        );
    }
}

#[cfg(feature = "lang-python")]
#[test]
fn python_test_paths_sort_after_production() {
    for (path, tier) in [
        ("src/attr/converters.py", 0),
        ("django_filters/widgets.py", 0),
        ("tests/test_widgets.py", 1),
        ("pkg/test_core.py", 1),
        ("pkg/core_test.py", 1),
    ] {
        assert_eq!(
            partial_selection_test_tier(Path::new(path), LanguageId::Python),
            tier,
            "{path}"
        );
    }
}

#[test]
fn other_languages_keep_their_order() {
    assert_eq!(
        partial_selection_test_tier(Path::new("t/basic.t"), LanguageId::Perl),
        0
    );
}

#[cfg(feature = "lang-julia")]
#[test]
fn julia_test_paths_sort_after_production() {
    for (path, tier) in [
        ("src/Stats.jl", 0),
        ("src/testing.jl", 0),
        ("test/runtests.jl", 1),
        ("lib/Sub/test/moments.jl", 1),
    ] {
        assert_eq!(
            partial_selection_test_tier(Path::new(path), LanguageId::Julia),
            tier,
            "{path}"
        );
    }
}
