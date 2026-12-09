#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "domain"))]
use super::*;

#[test]
fn route_exposure_follows_instruction_and_readiness_together() {
    assert!(repair_card_route_exposable(
        FixInstructionState::FixSiteReady,
        true
    ));
    for instruction in [
        FixInstructionState::Stale,
        FixInstructionState::StaticLimitation,
        FixInstructionState::Unavailable,
        FixInstructionState::InspectOnly,
    ] {
        assert!(!repair_card_route_exposable(instruction, true));
    }
    assert!(!repair_card_route_exposable(
        FixInstructionState::FixSiteReady,
        false
    ));
}

#[test]
fn budget_validate_rejects_zero_limits() {
    let cases = [
        (
            RepairCardBudget {
                max_detail_items: 0,
                ..RepairCardBudget::default()
            },
            "max_detail_items must be greater than zero; set it to a positive item count",
        ),
        (
            RepairCardBudget {
                max_serialized_bytes: 0,
                ..RepairCardBudget::default()
            },
            "max_serialized_bytes must be greater than zero; set it to a positive byte count",
        ),
        (
            RepairCardBudget {
                max_inline_detail_bytes: 0,
                ..RepairCardBudget::default()
            },
            "max_inline_detail_bytes must be greater than zero; set it to a positive byte count",
        ),
    ];
    for (budget, expected) in cases {
        assert_eq!(budget.validate().err().as_deref(), Some(expected));
    }
    assert!(matches!(RepairCardBudget::default().validate(), Ok(())));
}

#[test]
fn detail_summary_default_names_the_budget_version() {
    let summary = RepairCardDetailSummary::default();
    assert_eq!(summary.budget_version, REPAIR_CARD_BUDGET_VERSION);
    assert_eq!(summary.referenced_items, 0);
    assert_eq!(summary.unavailable_items, 0);
    assert_eq!(summary.omitted_bytes, 0);
    assert!(summary.omission_classes.is_empty());
}
