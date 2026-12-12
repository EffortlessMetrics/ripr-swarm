use super::*;

fn assert_code(result: Result<(), InterventionStudyError>, code: &str) -> Result<(), String> {
    match result {
        Ok(()) => Err(format!("expected rejection {code}")),
        Err(error) if error.code == code => Ok(()),
        Err(error) => Err(format!(
            "expected {code}, got {}: {}",
            error.code, error.message
        )),
    }
}

#[test]
fn example_preregistration_satisfies_study_laws() -> Result<(), String> {
    example_preregistered_study()
        .validate()
        .map_err(|error| error.to_string())
}

#[test]
fn assignment_after_outcome_is_rejected() -> Result<(), String> {
    let mut study = example_preregistered_study();
    study.assignment.may_change_after_outcome_or_grader_signal = true;
    assert_code(study.validate(), codes::ASSIGNMENT_AFTER_OUTCOME)?;
    study.assignment.may_change_after_outcome_or_grader_signal = false;
    study.assignment.freeze_rule = AssignmentFreezeRule::AfterOutcomeVisible;
    assert_code(study.validate(), codes::ASSIGNMENT_AFTER_OUTCOME)
}

#[test]
fn unequal_condition_budgets_are_rejected() -> Result<(), String> {
    let mut study = example_preregistered_study();
    let overlay = study
        .condition_budget_overlays
        .get_mut(ConditionId::RiprAssisted.as_str())
        .ok_or("assisted overlay")?;
    overlay.additional_token_budget = 8_000;
    assert_code(study.validate(), codes::UNEQUAL_CONDITION_BUDGETS)
}

#[test]
fn control_reading_ripr_outputs_is_rejected() -> Result<(), String> {
    let mut study = example_preregistered_study();
    study.intervention_surface.control.may_read_ripr_outputs = true;
    assert_code(study.validate(), codes::CONTROL_CAN_READ_RIPR_OUTPUTS)?;
    study.intervention_surface.control.may_read_ripr_outputs = false;
    study
        .intervention_surface
        .control
        .allowed_ripr_commands
        .push("ripr check --format json".to_string());
    assert_code(study.validate(), codes::CONTROL_CAN_READ_RIPR_OUTPUTS)
}

#[test]
fn assisted_undeclared_context_is_rejected() -> Result<(), String> {
    let mut study = example_preregistered_study();
    study
        .intervention_surface
        .ripr_assisted
        .undeclared_repository_context
        .push("issue analysis not named by the protocol".to_string());
    assert_code(study.validate(), codes::ASSISTED_UNDECLARED_EXTRA_CONTEXT)
}

#[test]
fn task_replacement_after_failure_is_rejected() -> Result<(), String> {
    let mut study = example_preregistered_study();
    study.attempt_policy.task_replacement_after_failure =
        TaskReplacementPolicy::AllowedAfterDifficultFailure;
    assert_code(study.validate(), codes::TASK_REPLACEMENT_AFTER_FAILURE)
}

#[test]
fn retry_only_in_weaker_condition_is_rejected() -> Result<(), String> {
    let mut study = example_preregistered_study();
    study.attempt_policy.retry_policy_equal_across_conditions = false;
    assert_code(study.validate(), codes::RETRY_ONLY_IN_WEAKER_CONDITION)
}

#[test]
fn dropping_timeouts_or_invalid_attempts_is_rejected() -> Result<(), String> {
    let mut study = example_preregistered_study();
    study.invalid_attempt_rules.drop_timeouts = true;
    assert_code(study.validate(), codes::DROP_INVALID_FROM_DENOMINATOR)?;
    study.invalid_attempt_rules.drop_timeouts = false;
    study.invalid_attempt_rules.retain_invalid_attempts = false;
    assert_code(study.validate(), codes::DROP_INVALID_FROM_DENOMINATOR)
}

#[test]
fn stopping_on_favorable_interim_is_rejected() -> Result<(), String> {
    let mut study = example_preregistered_study();
    study.stopping_rule.kind = StoppingKind::StopOnFavorableInterim;
    study.stopping_rule.may_depend_on_interim_estimate = true;
    study.stopping_rule.favorable_interim_stop = FavorableInterimStop::Allowed;
    assert_code(study.validate(), codes::STOPPING_ON_FAVORABLE_INTERIM)
}

#[test]
fn missing_grader_or_rubric_is_rejected() -> Result<(), String> {
    let mut study = example_preregistered_study();
    study.adjudication.grader_identities.clear();
    assert_code(study.validate(), codes::GRADER_OR_RUBRIC_ABSENT)?;
    study.adjudication.grader_identities = vec!["grader:independent-a".to_string()];
    study.adjudication.rubric_version.clear();
    assert_code(study.validate(), codes::GRADER_OR_RUBRIC_ABSENT)
}

#[test]
fn protocol_mutation_after_first_attempt_requires_new_study_id() -> Result<(), String> {
    let mut predecessor = example_preregistered_study();
    predecessor.protocol_lock.first_attempt_recorded = true;
    let mut successor = predecessor.clone();
    successor.shared_budget.token_budget = 40_000;
    assert_code(
        predecessor.validate_successor(&successor),
        codes::PROTOCOL_MUTATION_REQUIRES_NEW_STUDY_ID,
    )?;
    successor.study_id = "study:ripr-intervention:iv01:successor".to_string();
    predecessor
        .validate_successor(&successor)
        .map_err(|error| error.to_string())
}

#[test]
fn each_missing_required_outcome_cell_is_rejected() -> Result<(), String> {
    for cell in [
        OutcomeCell::Pass,
        OutcomeCell::Fail,
        OutcomeCell::Partial,
        OutcomeCell::NotProven,
        OutcomeCell::Invalid,
        OutcomeCell::InstrumentFailure,
    ] {
        let mut study = example_preregistered_study();
        let before = study.invalid_attempt_rules.outcome_cells.len();
        study
            .invalid_attempt_rules
            .outcome_cells
            .retain(|present| *present != cell);
        if study.invalid_attempt_rules.outcome_cells.len() == before {
            return Err(format!("example study did not carry {cell:?}"));
        }
        assert_code(study.validate(), codes::MISSING_FIELD)?;
    }
    Ok(())
}

#[test]
fn planned_pair_count_mismatch_is_malformed_identity_not_an_interim_stop() -> Result<(), String> {
    for planned in [0, 3] {
        let mut study = example_preregistered_study();
        study.stopping_rule.planned_pair_count = planned;
        assert_code(study.validate(), codes::MALFORMED_IDENTITY)?;
    }
    let mut interim = example_preregistered_study();
    interim.stopping_rule.may_depend_on_interim_estimate = true;
    assert_code(interim.validate(), codes::STOPPING_ON_FAVORABLE_INTERIM)
}

#[test]
fn recorded_attempt_lock_cannot_be_cleared_under_the_same_study_id() -> Result<(), String> {
    let mut predecessor = example_preregistered_study();
    predecessor.protocol_lock.first_attempt_recorded = true;
    let mut reset = predecessor.clone();
    reset.protocol_lock.first_attempt_recorded = false;
    assert_code(
        predecessor.validate_successor(&reset),
        codes::PROTOCOL_MUTATION_REQUIRES_NEW_STUDY_ID,
    )?;
    // An unchanged recorded successor remains a valid transition.
    predecessor
        .validate_successor(&predecessor.clone())
        .map_err(|error| error.to_string())
}

#[test]
fn mutation_cannot_ride_along_with_recording_the_first_attempt() -> Result<(), String> {
    let predecessor = example_preregistered_study();
    let mut successor = predecessor.clone();
    successor.protocol_lock.first_attempt_recorded = true;
    // Recording the first attempt without mutation is the ordinary start.
    predecessor
        .validate_successor(&successor)
        .map_err(|error| error.to_string())?;
    successor.shared_budget.token_budget = 40_000;
    assert_code(
        predecessor.validate_successor(&successor),
        codes::PROTOCOL_MUTATION_REQUIRES_NEW_STUDY_ID,
    )?;
    // Pre-start amendment without a recorded attempt stays permitted.
    successor.protocol_lock.first_attempt_recorded = false;
    predecessor
        .validate_successor(&successor)
        .map_err(|error| error.to_string())
}

#[test]
fn required_axes_stay_non_compensating() -> Result<(), String> {
    let mut study = example_preregistered_study();
    let axis = study
        .outcome_axes
        .get_mut(0)
        .ok_or("missing first outcome axis")?;
    axis.compensating = true;
    assert_code(study.validate(), codes::COMPENSATING_OUTCOME_SCORE)
}
