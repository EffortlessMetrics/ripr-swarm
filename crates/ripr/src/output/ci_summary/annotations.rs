//! The generated workflow's PR guidance annotations.
//!
//! `ripr init --ci github` used to emit one `::warning` workflow command
//! per placed review card from an inline jq program. `ripr reports
//! ci-packet` prints the same lines from this renderer. The workflow
//! command is encoded here, never through a TSV or shell round-trip, so a
//! backslash, tab, CR, or LF in a path or message reaches GitHub's decoder
//! as the original bytes (#4089). An annotation names the repair start only
//! when that field is present; the literal string "null" stays absent. The
//! brief command is not interpolated: it points at the runner's checkout.

use super::jq::{Fail, add, at, each_at, index, interpolated, truthy};
use crate::output::workflow_escape::{
    escape_data, escape_property, path_is_unplaceable, unplaced_location_prefix,
};
use serde_json::Value;

/// One `::warning` line per placed comment in a `comments.json` document,
/// each ending in a newline. A value whose type breaks the retired jq
/// program stops the output there, as jq did, and returns the lines
/// printed so far with the error.
pub(crate) fn render_workflow_annotations(document: &Value) -> Result<String, (String, String)> {
    let mut out = String::new();
    let mut seen_notices = std::collections::BTreeSet::new();
    let comments = each_at(document, "comments").map_err(|Fail| type_error(&out))?;
    for comment in comments {
        match annotation(comment) {
            Ok(Some(line)) => {
                // Two limitations on one line (a return value and an error
                // path of the same statement) say the same thing; once is
                // enough. Warnings stay one per card.
                if line.starts_with("::notice ") && !seen_notices.insert(line.clone()) {
                    continue;
                }
                out.push_str(&line);
                out.push('\n');
            }
            Ok(None) => {}
            Err(Fail) => return Err(type_error(&out)),
        }
    }
    for row in crate::output::review_comments::digest::changed_limitations(document) {
        let notice = serde_json::json!({
            "placement": {"path": row["file"], "line": row["line"]},
            "reason": crate::output::review_comments::digest::limitation_message(row), "gap_state": crate::domain::EvidenceState::StaticLimitation.as_str()
        });
        if let Some(line) = annotation(&notice).map_err(|Fail| type_error(&out))?
            && seen_notices.insert(line.clone())
        {
            out.push_str(&line);
            out.push('\n');
        }
    }
    Ok(out)
}

fn type_error(printed: &str) -> (String, String) {
    (
        printed.to_string(),
        "comments.json holds a value whose type the annotation format cannot encode".to_string(),
    )
}

fn annotation(comment: &Value) -> Result<Option<String>, Fail> {
    let path = at(comment, "placement.path")?;
    let line = at(comment, "placement.line")?;
    if !(truthy(path) && truthy(line)) {
        return Ok(None);
    }
    let repair = at(comment, "llm_guidance.repair_command")?;
    let repair = if truthy(repair) {
        repair.clone()
    } else {
        Value::String(String::new())
    };
    let reason = index(comment, "reason")?;
    let reason = if truthy(reason) {
        reason.clone()
    } else {
        Value::String("RIPR targeted test guidance".to_string())
    };
    let suffix = if repair != "" && repair != "null" {
        add(Value::from(" Start the repair: "), repair)?
    } else {
        Value::String(String::new())
    };
    let message = add(reason, suffix)?;
    let message = match crate::output::review_comments::displaced_seam_prefix(comment) {
        Some(prefix) => add(Value::from(prefix), message)?,
        None => message,
    };
    // A card that offers no test to add is a note about RIPR's reach, not a
    // warning about the change: it must not turn the check yellow or sit
    // among the findings a reviewer is asked to fix.
    let level = match comment.get("gap_state").and_then(Value::as_str) {
        Some(state) if state != "actionable" => "notice",
        _ => "warning",
    };
    let path_text = string(path)?;
    let line_text = interpolated(line);
    let message_text = string(&message)?;
    if path_is_unplaceable(path_text) {
        // A property cannot carry a control or bidi character: omit the
        // placement and name the escaped location in the message (#6309).
        let prefix = unplaced_location_prefix(path_text, &line_text);
        return Ok(Some(format!(
            "::{level} title=RIPR targeted test guidance::{}",
            escape_data(&format!("{prefix}{message_text}"))
        )));
    }
    let path = escape_property(path_text);
    let line = escape_property(&line_text);
    let message = escape_data(message_text);
    Ok(Some(format!(
        "::{level} file={path},line={line},title=RIPR targeted test guidance::{message}"
    )))
}

/// `gsub` takes strings only.
fn string(value: &Value) -> Result<&str, Fail> {
    value.as_str().ok_or(Fail)
}

#[cfg(test)]
mod tests;
