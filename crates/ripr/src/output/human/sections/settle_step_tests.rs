#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{SETTLE_STEP, render_finding_digest_with_config};
use crate::config::RiprConfig;
use crate::domain::RelatedTestMiss;
use crate::output::human::tests::sample_finding;
use std::path::Path;

fn digest(miss: Option<RelatedTestMiss>) -> String {
    let mut finding = sample_finding();
    for test in &mut finding.related_tests {
        test.miss = miss;
    }
    render_finding_digest_with_config(&finding, &RiprConfig::default(), Path::new("."), &[])
}

/// Every other miss is a finding about the test, so running it would not change
/// what the reader has to do.
#[test]
fn only_an_unconfirmed_observation_prints_the_settling_step() {
    let settled = digest(Some(RelatedTestMiss::ObservationUnconfirmed));
    let related = settled
        .lines()
        .position(|line| line.starts_with("  Related test"));
    assert_eq!(
        related.and_then(|row| settled.lines().nth(row + 1)),
        Some(SETTLE_STEP.trim_end()),
        "{settled}"
    );
    for miss in [
        None,
        Some(RelatedTestMiss::NoCallPath),
        Some(RelatedTestMiss::WeakAssertion),
        Some(RelatedTestMiss::MissingInput),
        Some(RelatedTestMiss::MissingExactAssertion),
        Some(RelatedTestMiss::AssertionNotObserving),
    ] {
        let text = digest(miss);
        // A row with no call path is not shown as a related test at all.
        assert_eq!(
            text.contains("  Related test"),
            miss != Some(RelatedTestMiss::NoCallPath),
            "{miss:?}: {text}"
        );
        assert!(!text.contains("To settle it"), "{miss:?}: {text}");
    }
}
