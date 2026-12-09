#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::*;
use crate::domain::{ValueContext, ValueFact};

fn fact(line: usize, value: &str, text: &str) -> ValueFact {
    ValueFact {
        line,
        text: text.to_string(),
        value: value.to_string(),
        context: ValueContext::FunctionArgument,
    }
}

fn render(facts: &[ValueFact]) -> Vec<serde_json::Value> {
    let shared = shared_assertion_text_map(facts);
    let mut out = String::new();
    value_facts_array_json(&mut out, "observed_values", facts, 0, &shared);
    serde_json::from_str::<serde_json::Value>(&format!("{{{out}}}"))
        .map_err(|error| error.to_string())
        .and_then(|value| {
            value
                .get("observed_values")
                .cloned()
                .ok_or_else(|| "missing observed_values key".to_string())
        })
        .and_then(|value| serde_json::from_value(value).map_err(|error| error.to_string()))
        .unwrap_or_default()
}

// The deferred #3295 follow-up: a computed fact whose text differs
// from the line's shared assertion source carries per-value
// provenance; a plain assertion-source fact stays deduped.
#[test]
fn provenance_appears_only_for_non_shared_fact_text() -> Result<(), String> {
    let facts = [
        fact(
            5,
            "\"matched\"",
            "assert_eq!(body_of(\"pre-fix\"), \"matched\");",
        ),
        fact(
            5,
            "body == \"fix\"",
            "assert_eq!(body_of(\"pre-fix\"), \"matched\"); | body = \"fix\" via strip_prefix -> map_or",
        ),
    ];
    let parsed = render(&facts);
    if parsed.len() != 2 {
        let shared = shared_assertion_text_map(&facts);
        let mut raw = String::new();
        value_facts_array_json(&mut raw, "observed_values", &facts, 0, &shared);
        return Err(format!("expected 2 facts, got {}: {raw}", parsed.len()));
    }
    assert!(
        parsed[0].get("provenance").is_none(),
        "shared-source fact must stay deduped: {parsed:?}"
    );
    let provenance = parsed[1]
        .get("provenance")
        .and_then(|value| value.as_str())
        .ok_or_else(|| format!("computed fact must carry provenance: {parsed:?}"))?;
    assert!(
        provenance.contains("via strip_prefix"),
        "provenance must carry the evaluation chain: {provenance}"
    );
    Ok(())
}

#[test]
fn all_shared_facts_omit_provenance() -> Result<(), String> {
    let facts = [fact(9, "50", "assert_eq!(score(50), 50);")];
    let parsed = render(&facts);
    assert_eq!(
        parsed.len(),
        1,
        "one fact in, one fact out (and the render must parse)"
    );
    assert!(
        parsed[0].get("provenance").is_none(),
        "deduped fact must not carry provenance: {parsed:?}"
    );
    Ok(())
}
