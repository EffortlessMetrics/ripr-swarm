#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
use super::no_movement_refusal_code;
use crate::app::repair_attempt::REPAIR_ATTEMPT_AFTER_REFUSAL_BUDGET as BUDGET;
use crate::app::task_first::{RepairRefusalCode, RepairRefusalDisposition};

/// The refusal that spends the budget is terminal like the next call, which
/// refuses without running; every earlier one stays retryable.
#[test]
fn the_budget_spending_refusal_is_terminal_and_earlier_ones_retryable() {
    for prior in 0..BUDGET - 1 {
        let code = no_movement_refusal_code(prior);
        assert_eq!(code, RepairRefusalCode::AwaitingEdit, "prior={prior}");
        assert_eq!(code.disposition(), RepairRefusalDisposition::Retryable);
    }
    let last = no_movement_refusal_code(BUDGET - 1);
    assert_eq!(last, RepairRefusalCode::RetryBudgetExhausted);
    assert_eq!(last.as_str(), "retry_budget_exhausted");
    assert_eq!(last.disposition(), RepairRefusalDisposition::Terminal);
}
