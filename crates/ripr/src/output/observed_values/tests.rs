#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::*;

fn fact(line: usize, context: ValueContext) -> ValueFact {
    ValueFact {
        line,
        text: format!("assert_eq!(f({line}), {line});"),
        value: line.to_string(),
        context,
    }
}

#[test]
fn human_value_line_keeps_a_multi_line_string_value_on_one_row() {
    // #9165: a snapshot-style string literal spans lines; the human row
    // collapses it, and the JSON spelling still carries the raw value.
    let mut multi = fact(44, ValueContext::AssertionArgument);
    let multi_file = std::path::PathBuf::from("tests/test_expr.rs");
    multi.value = "\"\n    Expr::Range {\n        limits: HalfOpen,\n    }\n    \"".to_string();

    let human = source_value_evidence_line_with_file(&multi, Some(&multi_file));
    assert!(!human.contains('\n'), "{human:?}");
    assert_eq!(
        human,
        "source assertion argument value \" Expr::Range { limits: HalfOpen, } \" at tests/test_expr.rs:44"
    );
    assert!(source_value_evidence_line(&multi).contains('\n'));

    // Without a recorded file the human row is still one line.
    let bare = source_value_evidence_line_with_file(&multi, None);
    assert!(!bare.contains('\n'), "{bare:?}");
    assert!(bare.ends_with(" at line 44"), "{bare:?}");

    // Negative control: a single-line value is unchanged.
    let mut single = fact(7, ValueContext::AssertionArgument);
    let single_file = std::path::PathBuf::from("tests/pricing.rs");
    single.value = "\"a  b\"".to_string();
    assert_eq!(
        source_value_evidence_line_with_file(&single, Some(&single_file)),
        "source assertion argument value \"a  b\" at tests/pricing.rs:7"
    );
}

#[cfg(unix)]
#[test]
fn human_source_value_line_preserves_literal_backslash_paths() {
    let mut fact = fact(12, ValueContext::AssertionArgument);
    fact.value = "\"not_collected\"".to_string();
    let backslash = std::path::PathBuf::from(r"src/odd\receipt.rs");
    let directory = std::path::PathBuf::from("src/odd/receipt.rs");
    assert_ne!(
        source_value_evidence_line_with_file(&fact, Some(&backslash)),
        source_value_evidence_line_with_file(&fact, Some(&directory))
    );
    assert!(
        source_value_evidence_line_with_file(&fact, Some(&backslash))
            .contains("src/odd%5Creceipt.rs:12")
    );
}

#[test]
fn under_the_cap_every_value_is_kept_in_order() {
    let facts = (1..=MAX_OBSERVED_VALUES_PER_FINDING)
        .map(|line| fact(line, ValueContext::AssertionArgument))
        .collect::<Vec<_>>();

    let bounded = bounded_observed_values(&facts);

    assert_eq!(bounded, facts.iter().collect::<Vec<_>>());
    assert_eq!(elided_observed_values_total(&facts), None);
}

#[test]
fn over_the_cap_input_values_outrank_assertion_arguments_and_keep_order() {
    // 40 assertion arguments first, then 3 call arguments at later lines.
    let mut facts = (1..=40)
        .map(|line| fact(line, ValueContext::AssertionArgument))
        .collect::<Vec<_>>();
    facts.extend([
        fact(50, ValueContext::FunctionArgument),
        fact(51, ValueContext::TableRow),
        fact(52, ValueContext::FunctionArgument),
    ]);

    let bounded = bounded_observed_values(&facts);

    assert_eq!(bounded.len(), MAX_OBSERVED_VALUES_PER_FINDING);
    assert_eq!(elided_observed_values_total(&facts), Some(43));
    // The three input values survive although they come last.
    let lines = bounded.iter().map(|fact| fact.line).collect::<Vec<_>>();
    assert_eq!(&lines[lines.len() - 3..], &[50, 51, 52]);
    // The rest are the earliest assertion arguments, still in source order.
    assert_eq!(
        &lines[..MAX_OBSERVED_VALUES_PER_FINDING - 3],
        (1..=29).collect::<Vec<_>>().as_slice()
    );
}
