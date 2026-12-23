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
//!
//! #18963: an `exposed` finding (tests appear to notice the change) asks for
//! nothing either, and code scanning comments on its `note` all the same: a
//! well-tested line got an "appears covered" comment, sometimes beside a gap
//! comment from another probe on that line. The uploaded file leaves those
//! out as well, under their own count, so a comment on the pull request
//! always names a gap.

use crate::domain::ExposureClass;
use serde_json::{Value, json};

/// Run property naming how many unjudged results this file left out.
pub(super) const OMITTED_PROPERTY: &str = "ripr_omitted_unjudged_findings";
/// Run property naming how many `exposed` results this file left out.
pub(super) const OMITTED_EXPOSED_PROPERTY: &str = "ripr_omitted_exposed_findings";

/// How many results the uploaded file left out, over all runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Omitted {
    /// Findings ripr could not judge.
    pub(super) unjudged: usize,
    /// Findings whose change tests appear to notice.
    pub(super) exposed: usize,
}

/// SARIF rule ids of the classes that record a stop reason instead of a
/// verdict, taken from the class profile rather than re-spelled here.
fn unjudged_rule_ids() -> Vec<String> {
    ExposureClass::ALL
        .iter()
        .filter(|class| class.requires_stop_reason())
        .map(|class| format!("ripr.finding.{}", class.as_str()))
        .collect()
}

/// SARIF rule id of the class that asks the author for nothing.
fn exposed_rule_id() -> String {
    format!("ripr.finding.{}", ExposureClass::Exposed.as_str())
}

/// Drop unjudged and `exposed` finding results from every run and record
/// both counts on each run's `properties`. Returns the rewritten document and
/// the totals left out. A document that is not SARIF-shaped JSON is refused, so the
/// caller never uploads a file it did not understand.
pub(super) fn judged_only(sarif: &str) -> Result<(String, Omitted), String> {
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
    let exposed = exposed_rule_id();
    let mut total = Omitted::default();
    for run in runs.iter_mut() {
        let Some(run) = run.as_object_mut() else {
            return Err("a diff SARIF run is not an object; rerun `ripr check --format sarif` to rewrite it".to_string());
        };
        let mut omitted = Omitted::default();
        if let Some(results) = run.get_mut("results").and_then(Value::as_array_mut) {
            results.retain(|result| {
                let rule = result.get("ruleId").and_then(Value::as_str);
                if rule.is_some_and(|rule| unjudged.iter().any(|id| id == rule)) {
                    omitted.unjudged += 1;
                    false
                } else if rule == Some(exposed.as_str()) {
                    omitted.exposed += 1;
                    false
                } else {
                    true
                }
            });
        }
        total.unjudged += omitted.unjudged;
        total.exposed += omitted.exposed;
        let properties = run.entry("properties").or_insert_with(|| json!({}));
        let Some(properties) = properties.as_object_mut() else {
            return Err("a diff SARIF run's `properties` is not an object; rerun `ripr check --format sarif` to rewrite it".to_string());
        };
        properties.insert(OMITTED_PROPERTY.to_string(), json!(omitted.unjudged));
        properties.insert(OMITTED_EXPOSED_PROPERTY.to_string(), json!(omitted.exposed));
    }
    let mut text = serde_json::to_string_pretty(&document)
        .map_err(|err| format!("cannot serialize the diff SARIF: {err}; rerun `ripr reports ci-packet`, and report it if this repeats"))?;
    text.push('\n');
    Ok((text, total))
}

#[cfg(test)]
#[path = "sarif_upload_tests.rs"]
mod tests;
