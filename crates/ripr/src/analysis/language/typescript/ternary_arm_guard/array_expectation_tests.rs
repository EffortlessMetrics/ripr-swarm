#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;

fn arm_change(old: ArmConstant, new: ArmConstant) -> TernaryArmChange {
    TernaryArmChange {
        param_index: 0,
        comparison: ArmComparison::Greater,
        operand: ArmConstant::Number(5.0),
        arm_runs_when: true,
        old_arm: Some(old),
        new_arm: Some(new),
        loop_exits: LoopExits::Read(Vec::new()),
    }
}

/// An array expectation equals no scalar arm, so it fails on both
/// versions and is dead; a member-path arm may hold an array, so it is
/// never ruled out (discriminating negative).
#[test]
fn array_expectation_is_dead_against_scalar_arms_only() {
    let scalar = arm_change(ArmConstant::Number(1.0), ArmConstant::Number(2.0));
    assert!(scalar.expected_is_dead("[1, 2]"));
    assert!(scalar.expected_is_dead("[]"));
    let member = arm_change(ArmConstant::Number(1.0), ArmConstant::Member("A.b".into()));
    assert!(!member.expected_is_dead("[1, 2]"));
    // Scalar behavior is unchanged: a live arm value is not dead.
    assert!(!scalar.expected_is_dead("2"));
    assert!(scalar.expected_is_dead("3"));

    let moved = TernaryThresholdMove {
        param_index: 0,
        comparison: ArmComparison::Greater,
        old: ArmConstant::Number(5.0),
        new: ArmConstant::Number(25.0),
        when_true: ArmConstant::Number(900.0),
        when_false: ArmConstant::Number(400.0),
        loop_exits: LoopExits::Read(Vec::new()),
    };
    assert!(moved.expected_is_dead("[900]"));
    assert!(!moved.expected_is_dead("900"));
}
