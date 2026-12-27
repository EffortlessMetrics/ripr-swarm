//! The GitHub side of inline-comment publishing (#5409).
//!
//! The generated workflow used to carry two jq programs around its `gh api`
//! calls: one turned the paginated review comments into
//! `existing-comments.json`, the other turned the publish plan into PATCH
//! and review requests. Both live here now, so the workflow holds only the
//! token and the `gh api` loop. Nothing here reads a token or the network.
//!
//! Each function mirrors the retired program's output; the tests below and
//! `tests/generated_review_workflow/main.rs` hold it to that program's results.

use serde_json::{Map, Value, json};

use super::pr_inline_comment_publish_plan::PLACEMENT_RESOLVED_EXISTING;

/// The marker the publish step appends to every card it posts.
const DEDUPE_MARKER: &str = "<!-- ripr:dedupe=";
const COMPACT_MARKER: &str = " presentation=compact-v1 -->";
/// Closes the marker of a comment rewritten because its gap is no longer
/// reported (#17596). The key stays readable, so the comment is found again.
const RESOLVED_MARKER: &str = " presentation=resolved-v1 -->";
const RESOLVED_PRESENTATION: &str = "__ripr_resolved_presentation__";
const CARD_OPEN: &str = "<details><summary>Full RIPR repair card</summary>\n\n";
const CARD_CLOSE: &str = "\n\n</details>";
const LEGACY_PRESENTATION: &str = "__ripr_legacy_presentation__";
const UNREADABLE_PRESENTATION: &str = "__ripr_compact_presentation_unreadable__";
/// The only author whose marked comments count: the workflow posts with
/// `github.token`. Anyone can type the marker.
const WORKFLOW_BOT_LOGIN: &str = "github-actions[bot]";

/// `existing-comments.json` from the pages `gh api --paginate --slurp`
/// returns for a pull request's review comments.
pub(crate) fn existing_comments(pages: &Value) -> Value {
    let comments: Vec<Value> = values(pages)
        .flat_map(values)
        .filter_map(existing_comment)
        .collect();
    json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "kind": "pr_inline_comment_existing_comments",
        "comments": comments,
    })
}

fn existing_comment(comment: &Value) -> Option<Value> {
    let user = comment.get("user");
    let login = user.and_then(|user| user.get("login"));
    let kind = user.and_then(|user| user.get("type"));
    if login != Some(&json!(WORKFLOW_BOT_LOGIN)) || kind != Some(&json!("Bot")) {
        return None;
    }
    let body = match comment.get("body") {
        None | Some(Value::Null) => "",
        Some(Value::String(body)) => body.as_str(),
        Some(_) => return None,
    };
    if !body.contains(DEDUPE_MARKER) {
        return None;
    }
    let dedupe_key = decode_marker_key(dedupe_key(body)?);
    let field = |name: &str| comment.get(name).cloned().unwrap_or(Value::Null);
    let line = match field("line") {
        Value::Null | Value::Bool(false) => field("original_line"),
        line => line,
    };
    let side = match field("side") {
        Value::Null | Value::Bool(false) => json!("RIGHT"),
        side => side,
    };
    // The publisher writes the marker as the last line, so repository text
    // quoted inside a card cannot make a current card read as rewritten.
    let resolved = body.trim_end().ends_with(RESOLVED_MARKER);
    let card = if resolved {
        RESOLVED_PRESENTATION
    } else if body.contains(COMPACT_MARKER) {
        full_card(body).unwrap_or(UNREADABLE_PRESENTATION)
    } else {
        LEGACY_PRESENTATION
    };
    let mut existing = json!({
        "comment_id": field("id"),
        "dedupe_key": dedupe_key,
        "path": field("path"),
        "line": line,
        "side": side,
        "body": card,
        "outdated": field("position").is_null() && field("line").is_null(),
    });
    // Present only on a rewritten comment, so every other entry reads as before.
    if resolved {
        existing["resolved"] = Value::Bool(true);
    }
    Some(existing)
}

/// The key in the first `<!-- ripr:dedupe=KEY[ presentation=P] -->` marker
/// that closes on its own line, as
/// `capture("<!-- ripr:dedupe=(?<key>.*?)(?: presentation=[^ ]+)? -->")`
/// reads it: the shortest key, and a presentation tag is not part of it.
fn dedupe_key(body: &str) -> Option<&str> {
    for (start, _) in body.match_indices(DEDUPE_MARKER) {
        let key_start = start + DEDUPE_MARKER.len();
        let rest = &body[key_start..];
        let line_len = rest.find('\n').unwrap_or(rest.len());
        let ends = rest[..line_len]
            .char_indices()
            .map(|(at, _)| at)
            .chain(std::iter::once(line_len));
        for end in ends {
            if marker_closes(&rest[end..]) {
                return Some(&rest[..end]);
            }
        }
    }
    None
}

/// Characters a dedupe key spells as `%XX` inside its marker. A key holds the
/// repository's file name, and a raw `-->` or line break there would close the
/// marker early and publish the rest of the name as comment text.
const MARKER_ESCAPES: [(char, &str); 4] =
    [('<', "%3C"), ('>', "%3E"), ('\n', "%0A"), ('\r', "%0D")];

/// The key as the marker carries it. A key without one of those characters is
/// unchanged, so comments published earlier are still found.
pub(super) fn encode_marker_key(key: &str) -> String {
    MARKER_ESCAPES
        .iter()
        .fold(key.to_string(), |key, (raw, spelled)| {
            key.replace(*raw, spelled)
        })
}

/// The key [`encode_marker_key`] was given. Keys spell a file name's own `%`
/// as `%25`, so no other `%3C` reaches the marker.
fn decode_marker_key(key: &str) -> String {
    MARKER_ESCAPES
        .iter()
        .fold(key.to_string(), |key, (raw, spelled)| {
            key.replace(spelled, &raw.to_string())
        })
}

/// Whether `text` starts with `(?: presentation=[^ ]+)? -->`.
fn marker_closes(text: &str) -> bool {
    if let Some(tag) = text.strip_prefix(" presentation=") {
        let run = tag.find(' ').unwrap_or(tag.len());
        if run > 0 && tag[run..].starts_with(" -->") {
            return true;
        }
    }
    text.starts_with(" -->")
}

/// The card inside the compact `<details>` block: from the first opening
/// to the last closing, as the retired `(?<card>.*)` with flag `m` did.
fn full_card(body: &str) -> Option<&str> {
    let open = body.find(CARD_OPEN)? + CARD_OPEN.len();
    let close = body.rfind(CARD_CLOSE)?;
    (close >= open).then(|| &body[open..close])
}

/// One `gh api` call the publish step makes.
#[derive(Debug, PartialEq)]
pub(crate) struct PublishRequest {
    pub(crate) method: &'static str,
    /// The endpoint after `repos/OWNER/REPO/`.
    pub(crate) endpoint: String,
    pub(crate) payload: Value,
    /// Printed after the call succeeds.
    pub(crate) message: String,
}

/// What the publish step does with one plan.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct PublishRequests {
    /// Printed before any call: why nothing is published, or which cards
    /// are already current.
    pub(crate) notes: Vec<String>,
    /// PATCHes first, then at most one review POST, in the order the
    /// retired step made them.
    pub(crate) requests: Vec<PublishRequest>,
}

/// The requests for `comment-publish-plan.json` on pull request
/// `pull_request` at `head_sha`.
pub(crate) fn publish_requests(
    plan: &Value,
    pull_request: &str,
    head_sha: &str,
) -> PublishRequests {
    let mut out = PublishRequests::default();
    if plan.pointer("/summary/safe_to_publish") != Some(&Value::Bool(true)) {
        // #17809: a plan with nothing blocked and nothing publishable is not
        // unsafe; it has nothing to post, so say that instead.
        if values_at(plan, "blocked").next().is_none() && summary_count(plan, "publishable") == 0 {
            out.notes.push(fold_lines(&nothing_to_post(plan)));
            return out;
        }
        out.notes.push(
            "RIPR inline comments were not published because the publish plan is not safe."
                .to_string(),
        );
        for blocked in values_at(plan, "blocked") {
            let line = format!(
                "- {}: {}",
                interpolate(blocked.get("blocked_reason")),
                interpolate(blocked.get("message"))
            );
            out.notes.push(fold_lines(&line));
        }
        return out;
    }

    let publishable: Vec<(&Value, String)> = values_at(plan, "operations")
        .filter(|operation| operation.get("safe_to_publish") == Some(&Value::Bool(true)))
        .filter(|operation| {
            matches!(
                operation.get("operation").and_then(Value::as_str),
                Some("create" | "update" | "keep" | "resolve")
            )
        })
        .map(|operation| (operation, compact_body(operation)))
        .collect();
    let with_operation = |name: &'static str| {
        publishable.iter().filter(move |(operation, _)| {
            operation.get("operation").and_then(Value::as_str) == Some(name)
        })
    };
    let create_count = with_operation("create").count();
    let additional = summary_count(plan, "summary_only") + cap_skipped(plan);
    let suppressed = summary_count(plan, "suppressed");

    for (operation, body) in with_operation("update") {
        let Some(comment_id) = operation.get("existing_comment_id").and_then(Value::as_u64) else {
            out.notes.push(format!(
                "Skipped a RIPR inline comment update without a numeric comment id: {}",
                fold_lines(&interpolate(operation.get("dedupe_key")))
            ));
            continue;
        };
        out.requests.push(PublishRequest {
            method: "PATCH",
            endpoint: format!("pulls/comments/{comment_id}"),
            payload: json!({ "body": body }),
            message: format!(
                "Updated RIPR inline comment: {}",
                fold_lines(&interpolate(operation.get("dedupe_key")))
            ),
        });
    }

    // A comment whose gap is no longer reported is rewritten in place to one
    // line (#17596). Nothing is deleted, and the marker keeps its key, so a
    // later run finds it and sends nothing.
    for (operation, _) in with_operation("resolve") {
        let key = fold_lines(&interpolate(operation.get("dedupe_key")));
        let Some(comment_id) = operation.get("existing_comment_id").and_then(Value::as_u64) else {
            out.notes.push(format!(
                "Skipped a RIPR inline comment update without a numeric comment id: {key}"
            ));
            continue;
        };
        out.requests.push(PublishRequest {
            method: "PATCH",
            endpoint: format!("pulls/comments/{comment_id}"),
            payload: json!({ "body": resolved_comment_body(operation, head_sha) }),
            message: format!("Marked RIPR inline comment as no longer reported: {key}"),
        });
    }

    // A review is posted only when it carries new inline comments. An update
    // is a PATCH in place; a count-only review on every push was a new
    // timeline entry and notification while the summary comment already
    // carries those counts (#17654).
    if create_count > 0 {
        let mut payload = Map::new();
        payload.insert(
            "body".to_string(),
            json!(review_body(plan, additional, suppressed)),
        );
        payload.insert("event".to_string(), json!("COMMENT"));
        payload.insert("commit_id".to_string(), json!(head_sha));
        let comments: Vec<Value> = with_operation("create")
            .map(|(operation, body)| {
                let placement = |name: &str| {
                    operation
                        .pointer(&format!("/placement/{name}"))
                        .cloned()
                        .unwrap_or(Value::Null)
                };
                let side = match placement("side") {
                    Value::Null | Value::Bool(false) => json!("RIGHT"),
                    side => side,
                };
                json!({
                    "path": placement("path"),
                    "line": placement("line"),
                    "side": side,
                    "body": body,
                })
            })
            .collect();
        payload.insert("comments".to_string(), Value::Array(comments));
        out.requests.push(PublishRequest {
            method: "POST",
            endpoint: format!("pulls/{pull_request}/reviews"),
            payload: Value::Object(payload),
            message: format!("Created one RIPR review with {create_count} inline comment(s)."),
        });
    }

    for (operation, _) in with_operation("keep") {
        // A comment already marked as no longer reported is not a current
        // card. The plan never marks that keep safe; this holds for a plan
        // written by hand too.
        if operation.pointer("/placement/mode") == Some(&json!(PLACEMENT_RESOLVED_EXISTING)) {
            continue;
        }
        out.notes.push(format!(
            "RIPR inline comment already current: {}",
            fold_lines(&interpolate(operation.get("dedupe_key")))
        ));
    }
    out
}

/// The review's top-level text.
fn review_body(plan: &Value, additional: u64, suppressed: u64) -> String {
    let inline = summary_count(plan, "publishable");
    let plural = |count: u64| if count == 1 { "" } else { "s" };
    let mut body = format!(
        "RIPR surfaced {inline} line-placed recommendation{}.",
        plural(inline)
    );
    // The paths inside the uploaded artifact: a reader of the pull request
    // cannot open the runner's `target/` directory (#20325).
    let artifacts = "`ripr/review/comments.json` and `ripr/review/comments.md` in this run's `ripr-reports` artifact";
    if additional > 0 {
        body.push_str(&format!(
            "\n\n{additional} additional recommendation{} {} in {artifacts}.",
            plural(additional),
            if additional == 1 { "remains" } else { "remain" }
        ));
    }
    if suppressed > 0 {
        // "there" needs the artifacts sentence above; name them otherwise.
        let place = if additional > 0 {
            "there".to_string()
        } else {
            format!("in {artifacts}")
        };
        body.push_str(&format!(
            "\n\n{suppressed} suppressed recommendation{} {} listed {place} with reasons.",
            plural(suppressed),
            if suppressed == 1 { "is" } else { "are" }
        ));
    }
    // No artifact lists these, so they are never folded into the counts
    // above (#20325).
    let omitted = summary_count(plan, "cap_omitted_seams");
    let unevaluated = summary_count(plan, "unevaluated_seams");
    let cap_scope = cap_omitted_scope_from_plan(plan);
    if omitted > 0 && super::cap_omitted_scope::cap_may_hide_changed_lines(&cap_scope) {
        let least = if unevaluated > 0 { "at least " } else { "" };
        body.push_str(&format!(
            "\n\nRIPR reached its item limit: {least}{omitted} more finding{} {} in no report. Fix the listed ones and rerun to see more.",
            plural(omitted),
            if omitted == 1 { "is" } else { "are" }
        ));
    } else if unevaluated > 0 {
        body.push_str(
            "\n\nRIPR stopped before checking all the analyzed code (an item limit or time budget), so there may be more findings than these.",
        );
    }
    body.push_str("\n\nAdvisory static evidence only; gate authority remains separate.");
    body
}

/// The body of a comment whose gap is no longer reported: the plan's line,
/// the head commit that run checked, and the marker with the same key.
fn resolved_comment_body(operation: &Value, head_sha: &str) -> String {
    let line = operation
        .get("body")
        .and_then(Value::as_str)
        .filter(|line| !line.is_empty())
        .unwrap_or("~~**ripr gap**~~ No longer reported.");
    let short_sha: String = head_sha.chars().take(7).collect();
    let dedupe_key = encode_marker_key(&interpolate(operation.get("dedupe_key")));
    format!(
        "{line} Checked at commit `{short_sha}`.\n\n<!-- ripr:dedupe={dedupe_key}{RESOLVED_MARKER}"
    )
}

/// The lines of the card's `Test to add` section, closed by a blank line, or
/// nothing. They are already rendered code spans, so they are copied as is.
/// A reader who cannot run ripr acts on them without opening the card
/// (#20324).
fn test_facts(full: &str) -> String {
    let heading = format!(
        "\n{}:\n",
        super::pr_inline_comment_publish_plan::TEST_TO_ADD
    );
    full.rfind(&heading)
        .map(|at| &full[at + heading.len()..])
        .map(|rest| &rest[..rest.find("\n\n").unwrap_or(rest.len())])
        .filter(|section| section.lines().all(|line| line.starts_with("- ")))
        .map(|section| format!("{section}\n\n"))
        .unwrap_or_default()
}

/// The published body: a one-line lead, the test facts, the next command, the full card
/// folded under `<details>`, and the dedupe marker the capture reads back.
fn compact_body(operation: &Value) -> String {
    let full = operation
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let dedupe_key = encode_marker_key(&interpolate(operation.get("dedupe_key")));
    let gap = full
        .strip_prefix("### ripr gap: ")
        .and_then(|rest| non_empty_line(rest))
        .unwrap_or("repairable gap");
    let repair = full
        .match_indices("\nRepair:\n")
        .find_map(|(at, heading)| non_empty_line(&full[at + heading.len()..]))
        .unwrap_or("Follow the bounded repair route in the RIPR artifact.");
    let next = match code_span_line(full, "Start the repair") {
        _ if full.ends_with(super::pr_inline_comment_publish_plan::VERIFY_IN_ARTIFACT) => {
            super::pr_inline_comment_publish_plan::VERIFY_IN_ARTIFACT.to_string()
        }
        Some(start) => format!("Start the repair: {start}"),
        None => format!(
            "Verify: {}",
            code_span_line(full, "Verify").unwrap_or("`ripr agent verify`")
        ),
    };
    // A card placed on another changed line names the gap's own line under
    // its heading (#14303); the lead carries it too, since the full card is
    // folded away.
    let displaced = full
        .split("\n\n")
        .nth(1)
        .filter(|paragraph| paragraph.starts_with("Gap at line "))
        .map(|paragraph| format!("{paragraph}\n\n"))
        .unwrap_or_default();
    let test_facts = test_facts(full);
    format!(
        "**ripr: {gap}** — {repair}\n\n{displaced}{test_facts}{next}\n\n<details><summary>Full RIPR repair card</summary>\n\n{full}\n\n</details>\n\n<!-- ripr:dedupe={dedupe_key} presentation=compact-v1 -->"
    )
}

/// `[^\n]+` at the start of `text`.
fn non_empty_line(text: &str) -> Option<&str> {
    let line = &text[..text.find('\n').unwrap_or(text.len())];
    (!line.is_empty()).then_some(line)
}

/// The first `\nLABEL:\n` line that is one code span: a fence of N
/// backticks, content that neither starts nor ends with a backtick, and
/// the same N-backtick fence closing the line.
fn code_span_line<'a>(text: &'a str, label: &str) -> Option<&'a str> {
    let heading = format!("\n{label}:\n");
    text.match_indices(&heading).find_map(|(at, _)| {
        let rest = &text[at + heading.len()..];
        let line = &rest[..rest.find('\n').unwrap_or(rest.len())];
        is_code_span(line).then_some(line)
    })
}

fn is_code_span(line: &str) -> bool {
    let fence = line.len() - line.trim_start_matches('`').len();
    let tail = line.len() - line.trim_end_matches('`').len();
    // The content is at least one character, so the fences cannot overlap.
    fence > 0 && tail == fence && line.len() > 2 * fence
}

fn values(value: &Value) -> Box<dyn Iterator<Item = &Value> + '_> {
    match value {
        Value::Array(items) => Box::new(items.iter()),
        Value::Object(map) => Box::new(map.values()),
        _ => Box::new(std::iter::empty()),
    }
}

fn values_at<'a>(value: &'a Value, key: &str) -> Box<dyn Iterator<Item = &'a Value> + 'a> {
    value.get(key).map_or_else(
        || Box::new(std::iter::empty()) as Box<dyn Iterator<Item = &Value>>,
        values,
    )
}

fn summary_count(plan: &Value, name: &str) -> u64 {
    plan.pointer(&format!("/summary/{name}"))
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

/// The cap-omission fields the publish plan copies from `analysis_scope` (#21295).
fn cap_omitted_scope_from_plan(plan: &Value) -> Value {
    let summary = plan.get("summary").unwrap_or(plan);
    let mut scope = Map::new();
    if let Some(count) = summary.get("cap_omitted_seams") {
        scope.insert("cap_omitted_seams".to_string(), count.clone());
    }
    if let Some(flag) = summary.get("cap_omitted_seams_may_include_changed_lines") {
        scope.insert(
            "cap_omitted_seams_may_include_changed_lines".to_string(),
            flag.clone(),
        );
    }
    Value::Object(scope)
}

/// Comments the plan skipped for the inline cap or body size: they stay
/// in the artifacts and count as additional recommendations.
fn cap_skipped(plan: &Value) -> u64 {
    values_at(plan, "skipped")
        .filter(|skipped| {
            matches!(
                skipped.get("skip_reason").and_then(Value::as_str),
                Some("inline_comment_cap_reached" | "comment_body_too_large")
            )
        })
        .count() as u64
}

/// The note for an unsafe plan with nothing blocked and nothing publishable:
/// how many recommendations were skipped, counted by skip reason.
fn nothing_to_post(plan: &Value) -> String {
    let mut reasons: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for skipped in values_at(plan, "skipped") {
        let reason = skipped
            .get("skip_reason")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        *reasons.entry(reason.to_string()).or_default() += 1;
    }
    let skipped: usize = reasons.values().sum();
    if skipped == 0 {
        return "No RIPR inline comments to post: the publish plan has no recommendations; \
                see comment-publish-plan.md."
            .to_string();
    }
    let counts = reasons
        .iter()
        .map(|(reason, count)| format!("{count} {reason}"))
        .collect::<Vec<_>>()
        .join(", ");
    let verb = if skipped == 1 { "was" } else { "were" };
    format!(
        "No RIPR inline comments to post: {} {verb} skipped ({counts}); see comment-publish-plan.md.",
        crate::output::count_noun::count_noun(skipped, "recommendation", "recommendations")
    )
}

/// A value as jq's `"\(.)"` prints it: strings raw, anything else as JSON.
fn interpolate(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
        None => "null".to_string(),
    }
}

/// Folds CR and LF to spaces, so a repository path or key cannot start a
/// line that GitHub reads as a workflow command, and spells what the shared
/// terminal escape does: these lines go to the job log.
fn fold_lines(text: &str) -> String {
    crate::terminal_text::terminal_safe(text.replace(['\r', '\n'], " "))
}

#[cfg(test)]
mod tests;
