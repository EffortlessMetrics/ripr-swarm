#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::refusal_miss"))]
use super::combine_refusal_misses;
use crate::domain::RelatedTestMiss::{AssertionAdmissionUnproven, AssertionInert};

#[test]
fn mixed_refusals_are_unproven_in_either_order() {
    let fold = |misses: &[_]| {
        misses
            .iter()
            .fold(None, |acc, miss| Some(combine_refusal_misses(acc, *miss)))
    };
    assert_eq!(
        fold(&[AssertionInert, AssertionAdmissionUnproven]),
        Some(AssertionAdmissionUnproven)
    );
    assert_eq!(
        fold(&[AssertionAdmissionUnproven, AssertionInert]),
        Some(AssertionAdmissionUnproven)
    );
    assert_eq!(
        fold(&[AssertionInert, AssertionInert]),
        Some(AssertionInert)
    );
}
