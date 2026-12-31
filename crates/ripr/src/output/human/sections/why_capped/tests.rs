#![cfg(not(ripr_lib_test_skip = "output"))]
use super::digest_line;
use crate::domain::{ConfidenceCap, Finding, LanguageId};

fn capped(caps: &[ConfidenceCap]) -> Finding {
    let mut finding = crate::output::human::tests::sample_finding();
    finding.language = Some(LanguageId::Python);
    finding.confidence_basis = caps.to_vec();
    finding
}

const ADAPTER: [ConfidenceCap; 2] = [
    ConfidenceCap::PreviewStagesNotModeled,
    ConfidenceCap::SyntaxFirstNoTypeResolution,
];

fn line(third: ConfidenceCap, why: Option<&str>) -> String {
    let caps = [ADAPTER[0], ADAPTER[1], third];
    digest_line(&capped(&caps), why).unwrap_or_default()
}

#[test]
fn a_reason_the_next_line_gives_is_not_printed_twice() {
    let short = "Why capped: ripr does not resolve Python types or imports, or model what the change affects. Not comparable with a Rust score";
    assert_eq!(
        line(
            ConfidenceCap::NoRelatedTest,
            Some("Why no path: no related test was found that reaches this change")
        ),
        short
    );
    assert_eq!(
        line(
            ConfidenceCap::DiscriminatorNotEstablished,
            Some("Why unknown: the analysis could not determine a static exposure state")
        ),
        short
    );
}

/// Negative controls: another reason under it, no line under it, or a line
/// that claims more than the cap all keep the reason.
#[test]
fn a_reason_no_other_line_gives_stays() {
    let generic = format!(
        "Why weak: {}",
        crate::output::gap_vocabulary::MISSING_DISCRIMINATOR_SENTENCE
    );
    let generic = generic.as_str();
    for (cap, why, reason) in [
        (
            ConfidenceCap::NoRelatedTest,
            Some("Why no path: the test link could not be traced"),
            "; no related test reaches the changed owner. ",
        ),
        (
            ConfidenceCap::DiscriminatorNotEstablished,
            None,
            "; whether a test checks this behavior is not established. ",
        ),
        (
            ConfidenceCap::ObservationNotConfirmed,
            Some(generic),
            "; the assertion is not confirmed to observe the changed value. ",
        ),
        (
            ConfidenceCap::BoundaryInputNotMatched,
            Some(generic),
            "; no observed call supplies the changed boundary input. ",
        ),
    ] {
        let text = line(cap, why);
        assert!(text.contains(reason), "{text}");
    }
}

#[test]
fn a_modeled_change_and_an_uncapped_finding_claim_no_extra_limit() {
    let modeled = digest_line(&capped(&[ConfidenceCap::SyntaxFirstNoTypeResolution]), None);
    assert_eq!(
        modeled.as_deref(),
        Some(
            "Why capped: ripr does not resolve Python types or imports. Not comparable with a Rust score"
        )
    );
    assert_eq!(digest_line(&capped(&[]), None), None);
}
