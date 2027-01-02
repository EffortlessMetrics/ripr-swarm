use super::*;
use crate::core_error::CoreError;

#[test]
fn display_oracle_matches_parser_file_guard() {
    let guard = DiffScopeOversized::parser_at_least_changed_files(5, 6);
    assert_eq!(
        guard.to_string(),
        "diff_scope_oversized: at least 6 changed files exceed the \
         RIPR_MAX_DIFF_INDEX_FILES limit (5); parsing stopped before the \
         remaining file bodies and analysis was not run. Repair route: reduce \
         the diff scope, split the extraction PR, run a narrower diff, or \
         raise the limit via RIPR_MAX_DIFF_INDEX_FILES=<number>."
    );
}

#[test]
fn display_oracle_matches_copied_lines_guard() {
    let guard = DiffScopeOversized::copied_at_least_changed_lines(4, 5);
    assert_eq!(
        guard.to_string(),
        "diff_scope_oversized: at least 5 changed lines, counting every line of the files \
         the diff creates by copy, exceed the RIPR_MAX_DIFF_CHANGED_LINES limit (4); reading \
         stopped before the remaining copied lines and analysis was not run. Repair route: \
         reduce the diff scope, run a narrower diff, or raise the limit via \
         RIPR_MAX_DIFF_CHANGED_LINES=<number>."
    );
    assert_eq!(guard.json_basis(), "rust_diff_scope_budget");
}

#[test]
fn typed_guard_survives_context_without_prefix_matching() {
    let guard = CoreError::from(DiffScopeOversized::changed_lines(LanguageId::Rust, 3, 1, 2));
    let wrapped = guard.with_context("workspace analysis failed");
    assert!(wrapped.is_diff_scope_oversized());
    assert!(
        !wrapped
            .to_string()
            .starts_with(DIFF_SCOPE_OVERSIZED_DISPLAY_PREFIX),
        "wrapped Display must not start with the legacy prefix"
    );
}

#[test]
fn lookalike_message_is_not_typed() {
    let lookalike = CoreError::message("diff_scope_oversized: forged prefix must not match");
    assert!(!lookalike.is_diff_scope_oversized());
}

#[test]
fn a_refusal_over_other_files_names_them_and_the_way_past() {
    let text = DiffScopeOversized::at_least_other_changed_lines(50, 51).to_string();
    for part in [
        "diff_scope_oversized: at least 51 changed lines in files ripr does not analyze",
        "(50, 10 times RIPR_MAX_DIFF_CHANGED_LINES)",
        "`--exclude <glob>`",
        "RIPR_MAX_DIFF_CHANGED_LINES=<number>",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
}
