//! The `Why capped:` line of the default screen (#23528).
//!
//! `human-full`, `explain`, JSON and the context packet list every capping
//! reason. The digest says the adapter limits once in plain words and leaves
//! out a finding-level reason that the `Why ...:` line under it already gives.

use crate::domain::{ConfidenceCap, Finding};

/// `why_class` is the digest's own `Why no path:` / `Why unknown:` line, or
/// `None` when it prints none.
pub(super) fn digest_line(finding: &Finding, why_class: Option<&str>) -> Option<String> {
    let caps = &finding.confidence_basis;
    if !caps.contains(&ConfidenceCap::SyntaxFirstNoTypeResolution) {
        return crate::domain::why_capped_line(caps, finding.language);
    }
    let language = finding
        .language
        .map_or_else(String::new, |id| format!("{} ", id.display_name()));
    let mut line = format!("Why capped: ripr does not resolve {language}types or imports");
    if caps.contains(&ConfidenceCap::PreviewStagesNotModeled) {
        line.push_str(", or model what the change affects");
    }
    for cap in caps {
        if matches!(
            cap,
            ConfidenceCap::SyntaxFirstNoTypeResolution | ConfidenceCap::PreviewStagesNotModeled
        ) || why_class.is_some_and(|why| gives_reason(why, *cap, finding))
        {
            continue;
        }
        line.push_str("; ");
        line.push_str(&cap.summary(finding.language));
    }
    line.push_str(". Not comparable with a Rust score");
    Some(line)
}

/// Whether the `Why ...:` line states the fact `cap` stands for. "Does not
/// observe" is a stronger claim than the cap's "not confirmed to observe", so
/// that cap always prints.
fn gives_reason(why_class: &str, cap: ConfidenceCap, finding: &Finding) -> bool {
    match cap {
        ConfidenceCap::NoRelatedTest => why_class.ends_with(super::NO_RELATED_TEST_HINT),
        ConfidenceCap::DiscriminatorNotEstablished => {
            why_class.ends_with(super::UNDETERMINED_STATE_HINT)
        }
        ConfidenceCap::BoundaryInputNotEstablished => {
            why_class.ends_with(&cap.summary(finding.language))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests;
