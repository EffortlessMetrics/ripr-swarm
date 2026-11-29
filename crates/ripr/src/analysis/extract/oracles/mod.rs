mod arguments;
mod bool_local;
pub(crate) use bool_local::{BoolLocals, with_bool_local_inlined};
pub(crate) use classify::OracleClassification;
mod bool_operands;
mod classify;
mod pattern_admission;
mod patterns;
mod placeholder_scope;
pub(crate) use placeholder_scope::PlaceholderScope;
mod reach;
mod scan;

pub(crate) use arguments::{
    assertion_compared_operands, assertion_compares_only_literals, assertion_observed_operand,
    assertion_oracle_text, complete_macro_arguments, equality_assertion_arguments,
    outer_assertion_condition,
};
pub(crate) use classify::{
    assertion_reads_placeholder, classify_assertion, classify_assertion_with,
    is_inequality_assertion, without_unfilled_expected, without_unfilled_expected_parts,
};
pub(crate) use pattern_admission::LazyDecls;
#[cfg(test)]
pub(crate) use pattern_admission::table_builds;
#[cfg(test)]
pub(crate) use patterns::contains_macro_invocation;
pub(crate) use patterns::{
    OracleTextShape, has_oracle_text_shape, inline_unwrap_err_owner_call,
    is_exact_membership_any_assertion, is_inline_unwrap_err_error_assertion,
    is_unwrap_err_bound_error_assertion, transparent_operand,
};
pub(crate) use reach::{lines_touching_unreached, retain_reached_oracles};
pub(crate) use scan::{
    err_return_guard_oracles, err_return_guard_twin, extract_assertions, extract_assertions_in,
    extract_line_scanned_oracles, guarded_result_match_scan_with_shadow_authority,
    terminal_err_return_guard_oracle,
};
pub(crate) use scan::{
    placeholder_bound_variables, uncompared_unwrap_err, unwrap_err_bound_variables,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{OracleKind, OracleStrength};

    fn assert_classification(line: &str, kind: OracleKind, strength: OracleStrength) {
        let classification = classify_assertion(line);
        assert_eq!(classification.kind, kind, "unexpected kind for {line}");
        assert_eq!(
            classification.strength, strength,
            "unexpected strength for {line}"
        );
    }

    #[test]
    fn classify_assertion_distinguishes_error_specificity() {
        assert_classification(
            "assert_matches!(result, Err(ParseError::InvalidDigit));",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        );
        assert_classification(
            "assert!(result.is_err());",
            OracleKind::BroadError,
            OracleStrength::Weak,
        );
        assert_classification(
            "assert_matches!(result, Err(_));",
            OracleKind::BroadError,
            OracleStrength::Weak,
        );
    }

    #[test]
    fn diagnostic_operands_cannot_create_typed_error_oracles() {
        for text in [
            r#"assert_eq!(rdr.len(), 10, "Err(ReadError::Closed)");"#,
            r#"assert_eq!(rdr.len(), 10, "{}", unrelated.is_err());"#,
            r#"assert_eq!(rdr.len(), 10, "{:?}", matches!(unrelated, Err(ReadError::Closed)));"#,
        ] {
            assert_classification(text, OracleKind::ExactValue, OracleStrength::Strong);
        }
        let variables = std::collections::BTreeSet::from(["failure".to_string()]);
        assert!(!is_unwrap_err_bound_error_assertion(
            r#"assert_eq!(rdr.len(), 10, "failure ReadError::Closed");"#,
            &variables,
        ));
        assert!(is_unwrap_err_bound_error_assertion(
            r#"assert_eq!(failure, ReadError::Closed, "context");"#,
            &variables,
        ));
    }

    #[test]
    fn projected_line_comments_preserve_error_payload_and_duplicate_operands() -> Result<(), String>
    {
        use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
        let source = r#"
#[test]
fn pins_error_payload() {
    let failure = read_all(rdr).unwrap_err();
    assert_eq!(failure, "closed" // explanation
    );
}
"#;
        let facts =
            RaRustSyntaxAdapter.summarize_file(std::path::Path::new("src/lib.rs"), source)?;
        assert_eq!(facts.tests.len(), 1);
        assert_eq!(facts.tests[0].assertions.len(), 1);
        assert_eq!(
            facts.tests[0].assertions[0].kind,
            OracleKind::ExactErrorVariant
        );
        assert_classification(
            "assert_eq!(rdr_error // same\n, rdr_error // same\n, \"message\")",
            OracleKind::RelationalCheck,
            OracleStrength::Weak,
        );
        Ok(())
    }

    #[test]
    fn classify_assertion_downgrades_duplicative_equality_even_with_nested_commas() {
        assert_classification(
            r#"assert_eq!(render(vec!["a,b", nested(1, 2)]), render(vec!["a,b", nested(1, 2)]));"#,
            OracleKind::RelationalCheck,
            OracleStrength::Weak,
        );
        assert_classification(
            "assert_eq!(actual.total, expected.total);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        );
    }

    #[test]
    fn classify_assertion_recognizes_snapshot_and_custom_exact_helpers() {
        assert_classification(
            "insta::assert_json_snapshot!(payload);",
            OracleKind::Snapshot,
            OracleStrength::Medium,
        );
        assert_classification(
            "assert_payload_eq(actual, expected_with_commas(\"a,b\"));",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        );
        assert_classification(
            "helpers::assert_equal(actual, expected);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        );
        assert_classification(
            "checker.assert_matches(expected_pattern);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        );
    }

    // #9122: a macro among a helper call's arguments hides what it compares.
    #[test]
    fn helper_call_with_a_macro_argument_is_seen_but_never_graded_exact() {
        for line in [
            "common::assert_matches(snapbox::file![\"../snapshots/a.roff\"], cmd);",
            "assert_payload_eq(vec![1, 2], actual);",
            "checker.assert_matches(format!(\"{expected}\"));",
        ] {
            assert_classification(line, OracleKind::Unknown, OracleStrength::Unknown);
            let facts = extract_assertions(line, 3);
            assert_eq!(facts.len(), 1, "{line} is an assertion line: {facts:?}");
            assert_eq!(facts[0].strength, OracleStrength::Unknown);
        }
    }

    #[test]
    fn helper_call_with_negation_or_inequality_arguments_is_never_graded_exact() {
        for line in [
            "common::assert_matches(a != b, cmd);",
            "common::assert_matches(!x, cmd);",
            "common::assert_matches(!x, snapbox::file![\"a\"]);",
        ] {
            let facts = extract_assertions(line, 3);
            assert_eq!(facts.len(), 1, "{line}: {facts:?}");
            assert_ne!(facts[0].strength, OracleStrength::Strong, "{line}");
            assert!(
                matches!(
                    facts[0].strength,
                    OracleStrength::Unknown | OracleStrength::Weak | OracleStrength::Smoke
                ),
                "{line}: {:?}",
                facts[0].strength
            );
        }
        // A macro among the arguments stays unknown, never exact.
        assert_classification(
            "common::assert_matches(!x, snapbox::file![\"a\"]);",
            OracleKind::Unknown,
            OracleStrength::Unknown,
        );
    }

    #[test]
    fn compile_time_marker_calls_are_not_assertions() {
        // #10091: a zero-argument turbofish call checks a trait bound at
        // compile time and passes no value to observe.
        for line in [
            "assert_send_sync::<Wrapper>();",
            "assert_send::<Vec<u8>>();",
            "common::assert_sync::<Wrapper>();",
            "assert_send_sync::< Wrapper >( );",
            // Known fail-closed over-refusal: refused by shape, not callee.
            "checker.assert_ready::<Wrapper>();",
        ] {
            assert!(
                !patterns::is_custom_assertion_helper(line),
                "{line} must not read as a helper call"
            );
            let facts = extract_assertions(line, 3);
            assert!(facts.is_empty(), "{line} yields no oracle: {facts:?}");
        }
        // Discriminating controls: an argument, a missing turbofish, or a
        // method form keeps the established name-only recognition.
        for line in [
            "assert_send_sync::<Wrapper>(value);",
            "assert_send_sync(value);",
            "assert_payload_eq::<Wrapper>(actual, expected);",
            "checker.assert_ready::<Wrapper>(state);",
        ] {
            assert!(
                patterns::is_custom_assertion_helper(line),
                "{line} must stay a helper call"
            );
            assert_eq!(extract_assertions(line, 3).len(), 1, "{line}");
        }
        // The same body with a real assertion beside the marker keeps it.
        let facts = extract_assertions(
            "assert_send_sync::<Wrapper>();\nassert_eq!(wrapper.read(), 1);",
            3,
        );
        assert_eq!(facts.len(), 1, "{facts:?}");
        assert_eq!(facts[0].kind, OracleKind::ExactValue);
    }

    #[test]
    fn macro_invocations_and_non_helper_lines_are_not_helper_calls() {
        for line in [
            "println!(\"{}\", checker.assert_ok(1));",
            "let rows = vec![1]; rows.assert_len(1);",
            "foo(assert_eq!(1, 1));",
            "log!(common::assert_matches(file, cmd));",
        ] {
            assert!(
                !patterns::is_custom_assertion_helper(line),
                "{line} must not read as a helper call"
            );
        }
        // The unchanged macro-free grade: an equality-named helper is exact.
        assert_classification(
            "common::assert_matches(expected, cmd);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        );
    }

    #[test]
    fn extract_assertions_preserves_line_numbers_and_observed_tokens() {
        let facts = extract_assertions(
            r#"
let value = compute();
assert_eq!(value, expected_count);
assert!(events.contains(&Event::Saved));
"#,
            40,
        );

        assert_eq!(facts.len(), 2);
        assert_eq!(facts[0].line, 42);
        assert_eq!(facts[0].kind, OracleKind::ExactValue);
        assert!(facts[0].observed_tokens.contains(&"value".to_string()));
        assert!(
            facts[0]
                .observed_tokens
                .contains(&"expected_count".to_string())
        );
        assert_eq!(facts[1].line, 43);
        assert_eq!(facts[1].kind, OracleKind::MockExpectation);
        assert_eq!(facts[1].strength, OracleStrength::Medium);
    }

    #[test]
    fn extract_line_scanned_oracles_captures_helpers_without_general_asserts() {
        let facts = extract_line_scanned_oracles(
            r#"
assert_eq!(actual, expected);
mock_writer.verify();
assert_payload_eq(actual, expected);
expect_metric_recorded(counter);
"#,
            7,
        );

        let lines: Vec<usize> = facts.iter().map(|fact| fact.line).collect();
        assert_eq!(lines, vec![9, 10, 11]);
        assert_eq!(facts[0].kind, OracleKind::MockExpectation);
        assert_eq!(facts[1].kind, OracleKind::ExactValue);
        assert_eq!(facts[2].kind, OracleKind::MockExpectation);
    }

    #[test]
    fn contains_macro_invocation_requires_token_boundaries_and_invocation_suffix() {
        assert!(contains_macro_invocation(
            "assert_snapshot!{payload}",
            "assert_snapshot!"
        ));
        assert!(contains_macro_invocation(
            "insta::assert_snapshot![payload]",
            "assert_snapshot!"
        ));
        assert!(!contains_macro_invocation(
            "my_assert_snapshot!(payload)",
            "assert_snapshot!"
        ));
        assert!(!contains_macro_invocation(
            "assert_snapshot_helper(payload)",
            "assert_snapshot!"
        ));
        assert!(!contains_macro_invocation(
            "assert_snapshot!",
            "assert_snapshot!"
        ));
    }

    #[test]
    fn extract_assertions_keeps_line_numbers_and_observed_tokens() {
        let body = "let value = compute();\nassert_eq!(value, expected_total);\nvalue.unwrap();";

        let assertions = extract_assertions(body, 20);

        assert_eq!(assertions.len(), 2);
        assert_eq!(assertions[0].line, 21);
        assert_eq!(assertions[0].kind, OracleKind::ExactValue);
        assert_eq!(assertions[0].strength, OracleStrength::Strong);
        assert_eq!(
            assertions[0].observed_tokens,
            vec!["expected_total", "value"]
        );
        assert_eq!(assertions[1].line, 22);
        assert_eq!(assertions[1].kind, OracleKind::SmokeOnly);
        assert_eq!(assertions[1].strength, OracleStrength::Smoke);
    }

    #[test]
    fn classify_assertion_distinguishes_exact_and_broad_error_oracles() {
        let exact = classify_assertion("assert_matches!(result, Err(ConfigError::MissingPort))");
        let broad = classify_assertion("assert!(result.is_err())");

        assert_eq!(exact.kind, OracleKind::ExactErrorVariant);
        assert_eq!(exact.strength, OracleStrength::Strong);
        assert_eq!(broad.kind, OracleKind::BroadError);
        assert_eq!(broad.strength, OracleStrength::Weak);
    }

    #[test]
    fn classify_assertion_marks_duplicative_equality_as_weak() {
        let classification = classify_assertion("assert_eq!(&actual, actual)");

        assert_eq!(classification.kind, OracleKind::RelationalCheck);
        assert_eq!(classification.strength, OracleStrength::Weak);
    }

    #[test]
    fn classify_assertion_handles_nested_commas_in_custom_exact_helpers() {
        let classification = classify_assertion(
            "crate::helpers::assert_config_matches(actual, Config { ports: [80, 443] })",
        );

        assert_eq!(classification.kind, OracleKind::ExactValue);
        assert_eq!(classification.strength, OracleStrength::Strong);
    }

    #[test]
    fn contains_macro_invocation_requires_identifier_boundary_and_delimiter() {
        assert!(contains_macro_invocation(
            "insta::assert_json_snapshot!({\"ok\": true})",
            "assert_json_snapshot!"
        ));
        assert!(!contains_macro_invocation(
            "my_assert_json_snapshot!({\"ok\": true})",
            "assert_json_snapshot!"
        ));
        assert!(!contains_macro_invocation(
            "assert_json_snapshot_helper({\"ok\": true})",
            "assert_json_snapshot!"
        ));
    }

    #[test]
    fn line_scanned_oracles_include_mock_expectations_without_macro_asserts() {
        let body = "mock_service.expect_publish().times(1);\nlet value = 1;";

        let oracles = extract_line_scanned_oracles(body, 7);

        assert_eq!(oracles.len(), 1);
        assert_eq!(oracles[0].line, 7);
        assert_eq!(oracles[0].kind, OracleKind::MockExpectation);
        assert_eq!(oracles[0].strength, OracleStrength::Medium);
    }
}

#[cfg(test)]
mod relational_tests;

#[cfg(test)]
mod wildcard_tests;

#[cfg(test)]
mod discarded_matches_tests;

#[cfg(test)]
mod reach_tests;
