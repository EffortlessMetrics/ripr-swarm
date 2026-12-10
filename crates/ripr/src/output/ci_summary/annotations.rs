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
    let mut lines = Notices::default();
    let comments = each_at(document, "comments").map_err(|Fail| type_error(&lines.text()))?;
    for comment in comments {
        let displaced = crate::output::review_comments::displaced_seam_prefix(comment);
        match annotation(comment, displaced.as_deref()) {
            Ok(Some(line)) if line.starts_with("::notice ") => {
                // A notice says RIPR has nothing to suggest, so the same
                // words once per placed line are enough: a second
                // limitation of the same statement, or a seam on an
                // unchanged line displaced here (#18043), repeat it. The
                // key is the notice without the displacement prefix, and
                // the notice about the placed line itself is the one kept.
                let key = match displaced {
                    Some(_) => annotation(comment, None)
                        .map_err(|Fail| type_error(&lines.text()))?
                        .unwrap_or_else(|| line.clone()),
                    None => line.clone(),
                };
                lines.notice(key, line, displaced.is_some());
            }
            Ok(Some(line)) => lines.warning(line),
            Ok(None) => {}
            Err(Fail) => return Err(type_error(&lines.text())),
        }
    }
    for row in crate::output::review_comments::digest::changed_limitations(document) {
        let notice = serde_json::json!({
            "placement": {"path": row["file"], "line": row["line"]},
            "reason": row["message"], "gap_state": crate::domain::EvidenceState::StaticLimitation.as_str()
        });
        if let Some(line) = annotation(&notice, None).map_err(|Fail| type_error(&lines.text()))? {
            lines.notice(line.clone(), line, false);
        }
    }
    Ok(lines.text())
}

/// Printed lines in order, with notices deduplicated by key.
#[derive(Default)]
struct Notices {
    lines: Vec<String>,
    /// Key -> (index into `lines`, whether the kept line is a displaced one).
    seen: std::collections::BTreeMap<String, (usize, bool)>,
}

impl Notices {
    fn warning(&mut self, line: String) {
        self.lines.push(line);
    }

    fn notice(&mut self, key: String, line: String, displaced: bool) {
        match self.seen.get_mut(&key) {
            None => {
                self.seen.insert(key, (self.lines.len(), displaced));
                self.lines.push(line);
            }
            // The kept notice spoke about another line; this one speaks
            // about the placed line itself, so it takes that slot.
            Some((index, kept_displaced)) if *kept_displaced && !displaced => {
                self.lines[*index] = line;
                *kept_displaced = false;
            }
            Some(_) => {}
        }
    }

    fn text(&self) -> String {
        let mut out = String::new();
        for line in &self.lines {
            out.push_str(line);
            out.push('\n');
        }
        out
    }
}

fn type_error(printed: &str) -> (String, String) {
    (
        printed.to_string(),
        "comments.json holds a value whose type the annotation format cannot encode".to_string(),
    )
}

/// The workflow command for one card, with `displaced` (the gap-line
/// prefix of a card placed on another changed line) before its message.
fn annotation(comment: &Value, displaced: Option<&str>) -> Result<Option<String>, Fail> {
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
    let message = match displaced {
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
