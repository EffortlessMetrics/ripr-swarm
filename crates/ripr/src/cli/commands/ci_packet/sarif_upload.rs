//! The diff SARIF the generated workflow uploads to GitHub code scanning.
//!
//! #17422: code scanning turns every uploaded result on a changed line into a
//! pull request review comment, whatever `RIPR_COMMENT_MODE` says. A finding
//! ripr could not judge (a class that must carry a stop reason:
//! `infection_unknown`, `propagation_unknown`, `static_unknown`) is not a
//! verdict and asks for no action, so on a pull request it was a comment per
//! changed line that said only "could not judge". The uploaded file keeps the
//! judged findings and says how many it left out; the unjudged ones stay in
//! `target/ripr/pr/check.json`, the job summary and the `ripr-reports`
//! artifact. `ripr check --format sarif` itself is unchanged.

use crate::domain::ExposureClass;
use serde_json::{Value, json};

/// Run property naming how many results this file left out.
pub(super) const OMITTED_PROPERTY: &str = "ripr_omitted_unjudged_findings";

/// SARIF rule ids of the classes that record a stop reason instead of a
/// verdict, taken from the class profile rather than re-spelled here.
fn unjudged_rule_ids() -> Vec<String> {
    ExposureClass::ALL
        .iter()
        .filter(|class| class.requires_stop_reason())
        .map(|class| format!("ripr.finding.{}", class.as_str()))
        .collect()
}

/// Drop unjudged finding results from every run and record the count on
/// each run's `properties`. Returns the rewritten document and the total
/// left out. A document that is not SARIF-shaped JSON is refused, so the
/// caller never uploads a file it did not understand.
pub(super) fn judged_only(sarif: &str) -> Result<(String, usize), String> {
    let mut document: Value = serde_json::from_str(sarif)
        .map_err(|err| format!("the diff SARIF is not valid JSON: {err}; rerun `ripr check --format sarif` to rewrite it"))?;
    let runs = document
        .get_mut("runs")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| {
            "the diff SARIF has no `runs` array; rerun `ripr check --format sarif` to rewrite it"
                .to_string()
        })?;
    let unjudged = unjudged_rule_ids();
    let mut total = 0;
    for run in runs.iter_mut() {
        let Some(run) = run.as_object_mut() else {
            return Err("a diff SARIF run is not an object; rerun `ripr check --format sarif` to rewrite it".to_string());
        };
        let mut omitted = 0;
        if let Some(results) = run.get_mut("results").and_then(Value::as_array_mut) {
            let before = results.len();
            results.retain(|result| {
                !result
                    .get("ruleId")
                    .and_then(Value::as_str)
                    .is_some_and(|rule| unjudged.iter().any(|id| id == rule))
            });
            omitted = before - results.len();
        }
        total += omitted;
        let properties = run.entry("properties").or_insert_with(|| json!({}));
        let Some(properties) = properties.as_object_mut() else {
            return Err("a diff SARIF run's `properties` is not an object; rerun `ripr check --format sarif` to rewrite it".to_string());
        };
        properties.insert(OMITTED_PROPERTY.to_string(), json!(omitted));
    }
    let mut text = serde_json::to_string_pretty(&document)
        .map_err(|err| format!("cannot serialize the diff SARIF: {err}; rerun `ripr reports ci-packet`, and report it if this repeats"))?;
    text.push('\n');
    Ok((text, total))
}

#[cfg(test)]
#[path = "sarif_upload_tests.rs"]
mod tests;
