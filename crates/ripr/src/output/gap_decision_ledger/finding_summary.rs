//! The bounded, display-only reading of a preview finding carried on its gap
//! record (#20331).
use super::{first_missing_discriminator_value, string_at};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const MAX_OWNER_CHARS: usize = 60;
const MAX_CHANGED_CHARS: usize = 80;
const MAX_MAY_MISS_CHARS: usize = 360;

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
/// of the reason `check` reports.
fn may_miss(finding: &Value) -> Option<String> {
    let evidence: Vec<String> = finding["evidence"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|line| line.as_str().map(str::to_string))
        .collect();
    // #17344: a test already calls the changed boundary, so naming the check
    // as missing would ask for a test that exists.
    if let Some(test) = crate::output::human::uncredited_boundary_test(&evidence) {
        let (reason, step) = crate::output::human::uncredited_boundary_reason_and_step(&test);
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
    let reason = finding["missing"].as_array()?.first()?.as_str()?;
    bounded(first_sentence(reason), MAX_MAY_MISS_CHARS)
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
