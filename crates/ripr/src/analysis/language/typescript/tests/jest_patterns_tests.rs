#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

//! Jest `testMatch` anchoring for rare glob spellings (#21992).

use super::super::runner_test_include::{expand_pattern, jest_patterns};

#[test]
fn unreadable_jest_entries_expand_to_nothing() {
    for raw in [
        "{*/,*/*/}**/src/*/checks.ts",
        "*/@(**|x)/src/*/checks.ts",
        "*/@(a|@(b)|**)/src/*/checks.ts",
        "[*]/**/src/*/checks.ts",
    ] {
        assert_eq!(jest_patterns(raw), Some(Vec::new()), "{raw}");
    }
}

#[test]
fn brace_globstar_after_group_is_not_anchored_to_tail() {
    assert_eq!(
        jest_patterns("{*/,*/*/}**/src/*/checks.ts"),
        Some(Vec::new())
    );
}

#[test]
fn three_leading_star_segments_stay_config_relative() {
    assert_eq!(
        jest_patterns("*/*/*/**/checks.ts"),
        Some(vec!["*/*/*/**/checks.ts".to_string()])
    );
}

#[test]
fn question_mark_segment_pattern_stays_config_relative() {
    assert_eq!(
        jest_patterns("*/?*/**/checks.ts"),
        Some(vec!["*/?*/**/checks.ts".to_string()])
    );
}

#[test]
fn optional_src_directory_branch_keeps_globstar_tail() {
    assert_eq!(
        expand_pattern("**/{src/,}/**/checks.ts"),
        Some(vec![
            "**/src/**/checks.ts".to_string(),
            "**/**/checks.ts".to_string()
        ])
    );
    assert_eq!(
        jest_patterns("**/{src/,}/**/checks.ts"),
        Some(vec![
            "**/src/**/checks.ts".to_string(),
            "**/**/checks.ts".to_string()
        ])
    );
}

#[test]
fn literal_src_after_star_slash_does_not_false_credit() {
    assert_eq!(jest_patterns("*/src/**/tests.ts"), Some(Vec::new()));
    assert_eq!(jest_patterns("**//**/checks.ts"), Some(Vec::new()));
    assert_eq!(jest_patterns("*/?**/checks.ts"), Some(Vec::new()));
}

#[test]
fn leading_star_strip_applies_only_when_entry_starts_with_star_slash() {
    assert_eq!(
        jest_patterns("*/**/src/**/tests.ts"),
        Some(vec!["**/src/**/tests.ts".to_string()])
    );
    assert_eq!(
        jest_patterns("**/src/**/tests.ts"),
        Some(vec!["**/src/**/tests.ts".to_string()])
    );
}
