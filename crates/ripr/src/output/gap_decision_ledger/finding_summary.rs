//! The bounded, display-only reading of a preview finding carried on its gap
//! record (#20331).
use super::{first_missing_discriminator_value, non_empty, string_at};
use crate::domain::{NO_PYTHON_TESTS, NO_TYPESCRIPT_TESTS, STRONG_CHECK_UNTIED_NEXT_STEP};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const MAX_OWNER_CHARS: usize = 60;
const MAX_CHANGED_CHARS: usize = 80;
const MAX_MAY_MISS_CHARS: usize = 360;
// Summary and comment labels are capped at 600 characters. Leave space
// for the owner, expression and punctuation even at their maximum lengths.
const MAX_UNTIED_CHARS: usize =
    600 - MAX_OWNER_CHARS - MAX_CHANGED_CHARS - "weakly_exposed in : `` - ".len();

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct GapFindingSummary {
    #[serde(default)]
    pub(crate) classification: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) changed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) may_miss: Option<String>,
}

/// `None` for a non-preview finding. An `exposed` one carries its class
/// alone: it has nothing left to name, and the digest reads the class to keep
/// it out of the manual-review count whatever kind of record it became.
pub(super) fn from_preview_finding(finding: &Value) -> Option<GapFindingSummary> {
    if !matches!(
        string_at(finding, &["language"]),
        Some("python" | "typescript" | "javascript")
    ) {
        return None;
    }
    let classification = string_at(finding, &["classification"])?;
    if classification == "exposed" {
        return Some(GapFindingSummary {
            classification: classification.to_string(),
            ..GapFindingSummary::default()
        });
    }
    let owner = string_at(finding, &["typescript_preview_card", "owner"])
        .or_else(|| string_at(finding, &["canonical_gap", "owner"]))
        .or_else(|| string_at(finding, &["probe", "owner"]))
        .map(|owner| owner.rsplit("::").next().unwrap_or(owner))
        .and_then(|owner| bounded(owner, MAX_OWNER_CHARS));
    Some(GapFindingSummary {
        classification: classification.to_string(),
        owner,
        changed: string_at(finding, &["probe", "expression"])
            .and_then(|expression| bounded(expression, MAX_CHANGED_CHARS)),
        may_miss: may_miss(finding),
    })
}

/// The missing check when the producer has one, otherwise the first sentence
/// of the reason `check` reports and its applicable next step.
fn may_miss(finding: &Value) -> Option<String> {
    let evidence: Vec<String> = finding["evidence"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|line| line.as_str().map(str::to_string))
        .collect();
    // #17344: a test already checks the changed line, so naming the check
    // as missing would ask for a test that exists.
    if let Some((reason, step)) =
        crate::output::human::uncredited_assertion_reason_and_step(&evidence)
    {
        return bounded(&format!("{reason}; {step}"), MAX_MAY_MISS_CHARS);
    }
    let discriminator = string_at(
        finding,
        &["typescript_preview_card", "missing_discriminator"],
    )
    .or_else(|| first_missing_discriminator_value(finding))
    .filter(|value| !value.trim().is_empty());
    if let Some(value) = discriminator {
        return bounded(&format!("missing check: {value}"), MAX_MAY_MISS_CHARS);
    }
    let reason = non_empty(finding["missing"].as_array()?.first()?.as_str()?)?;
    reason_with_step(finding, reason)
}

/// Keep the producer's instruction when it clarifies whether to inspect
/// an existing test or write the first one. Do not infer a repair.
fn reason_with_step(finding: &Value, reason: &str) -> Option<String> {
    let step = string_at(finding, &["recommended_next_step"]);
    let first = first_sentence(reason);
    let language = string_at(finding, &["language"])?;
    if finding["classification"] == "no_static_path" {
        // With no tests, check's first recommendation states both the reason
        // and the first test to write. A merely unlinked test is different.
        let no_tests = reason.trim_end_matches('.');
        if matches!(no_tests, NO_PYTHON_TESTS | NO_TYPESCRIPT_TESTS)
            && let Some(step) = step.map(first_sentence).filter(|s| s.contains(no_tests))
        {
            return bounded_guidance(step, MAX_MAY_MISS_CHARS);
        }
        if language == "python"
            && let Some(check) = reason
                .strip_prefix(first)
                .filter(|s| s.starts_with(" Check "))
        {
            return bounded_guidance(
                &format!("{first}{}", first_sentence(check)),
                MAX_MAY_MISS_CHARS,
            );
        }
        return bounded_guidance(first, MAX_MAY_MISS_CHARS);
    }
    if finding["classification"] == "weakly_exposed" {
        // The second sentence in missing can say to add a call even when
        // check found a strong test. Keep the reconciled condition intact.
        if matches!(language, "typescript" | "javascript")
            && step == Some(STRONG_CHECK_UNTIED_NEXT_STEP)
            && let Some((_, action)) =
                first_sentence(STRONG_CHECK_UNTIED_NEXT_STEP).split_once("; ")
        {
            let limit = MAX_UNTIED_CHARS.saturating_sub(action.chars().count() + 2);
            let reason = bounded_guidance(first.trim_end_matches('.'), limit)?;
            return Some(format!("{reason}; {action}"));
        }
        if language == "python"
            && let Some(step) = step
                .map(first_sentence)
                .filter(|s| s.starts_with("Inspect the related test inputs "))
        {
            return bounded_guidance(
                &format!("{}. {step}", first.trim_end_matches('.')),
                MAX_MAY_MISS_CHARS,
            );
        }
    }
    bounded(first, MAX_MAY_MISS_CHARS)
}

/// A quoted owner or operand can fill the row before the instruction.
/// Shorten those spans first, only when the full text would not fit.
fn bounded_guidance(text: &str, limit: usize) -> Option<String> {
    if text.chars().nth(limit).is_none() {
        return bounded(text, limit);
    }
    let mut line = String::new();
    let mut rest = text;
    while let Some((before, quoted)) = rest.split_once('`')
        && let Some((code, after)) = quoted.split_once('`')
    {
        line.push_str(before);
        line.push('`');
        line.push_str(&bounded(code, MAX_OWNER_CHARS).unwrap_or_default());
        line.push('`');
        rest = after;
    }
    line.push_str(rest);
    bounded(&line, limit)
}

fn first_sentence(text: &str) -> &str {
    text.match_indices(". ")
        .find(|(at, _)| {
            text[at + 2..]
                .chars()
                .next()
                .is_some_and(char::is_uppercase)
        })
        .map_or(text, |(at, _)| &text[..=at])
}

/// One line of at most `limit` characters, `None` when blank.
fn bounded(text: &str, limit: usize) -> Option<String> {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return None;
    }
    if line.chars().count() <= limit {
        return Some(line);
    }
    let cut: String = line.chars().take(limit.saturating_sub(3)).collect();
    Some(format!("{}...", cut.trim_end()))
}
