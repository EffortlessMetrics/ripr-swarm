//! Executable rows for the #6307 conformance denominator (slice 1).

use super::fixture::{
    BOUNDARY_TEST_APPEND, BoundaryFixture, FIXTURE_SEAM, attempt_ids, run_ripr, split_ripr_command,
};
use super::report::{RowReport, RowResult};
use serde_json::Value;

struct RowDraft<'a> {
    row_id: &'a str,
    action_family: &'a str,
    producer_surface: &'a str,
    selected: bool,
    executed: bool,
    result: RowResult,
    reason: &'a str,
    expected_transition: &'a str,
    observed_transition: &'a str,
    action_identity: &'a str,
    fixture_root: &'a str,
}

fn finish_row(draft: RowDraft<'_>) -> RowReport {
    RowReport {
        row_id: draft.row_id.to_string(),
        action_family: draft.action_family.to_string(),
        producer_surface: draft.producer_surface.to_string(),
        selected: draft.selected,
        executed: draft.executed,
        result: draft.result,
        reason: draft.reason.to_string(),
        expected_transition: draft.expected_transition.to_string(),
        observed_transition: draft.observed_transition.to_string(),
        action_identity: draft.action_identity.to_string(),
        fixture_root: draft.fixture_root.to_string(),
        limitations: Vec::new(),
    }
}

macro_rules! row {
    (
        $row_id:expr, $family:expr, $surface:expr, $selected:expr, $executed:expr, $result:expr,
        $reason:expr, $expected:expr, $observed:expr, $action:expr, $root:expr $(,)?
    ) => {
        finish_row(RowDraft {
            row_id: $row_id,
            action_family: $family,
            producer_surface: $surface,
            selected: $selected,
            executed: $executed,
            result: $result,
            reason: $reason,
            expected_transition: $expected,
            observed_transition: $observed,
            action_identity: $action,
            fixture_root: $root,
        })
    };
}

fn parse_json_output(output: &std::process::Output) -> Result<Value, String> {
    if !output.status.success() {
        return Err(format!(
            "command failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "JSON parse: {error}\n{}",
            String::from_utf8_lossy(&output.stdout)
        )
    })
}

fn follow_printed_from_foreign(
    fixture: &BoundaryFixture,
    printed: &str,
) -> Result<std::process::Output, String> {
    let tokens = split_ripr_command(printed)?;
    let args: Vec<&str> = tokens.iter().skip(1).map(String::as_str).collect();
    run_ripr(fixture.foreign_cwd(), &args)
}

fn follow_printed_at_root(
    fixture: &BoundaryFixture,
    printed: &str,
) -> Result<std::process::Output, String> {
    let tokens = split_ripr_command(printed)?;
    let args: Vec<&str> = tokens.iter().skip(1).map(String::as_str).collect();
    run_ripr(&fixture.root, &args)
}

pub fn check_result_to_inspect(fixture: &BoundaryFixture) -> RowReport {
    let root_arg = fixture.root_arg();
    let selected = true;
    let check = match run_ripr(
        fixture.foreign_cwd(),
        &["check", "--root", &root_arg, "--worktree", "--json"],
    ) {
        Ok(output) => output,
        Err(error) => {
            return row!(
                "check_result_inspect",
                "check result -> inspect or repair",
                "ripr check --format json",
                selected,
                false,
                RowResult::InstrumentFailure,
                &error,
                "inspect same finding",
                "spawn failed",
                "",
                &root_arg,
            );
        }
    };
    let report = match parse_json_output(&check) {
        Ok(value) => value,
        Err(reason) => {
            return row!(
                "check_result_inspect",
                "check result -> inspect or repair",
                "ripr check --format json",
                selected,
                true,
                RowResult::InstrumentFailure,
                &reason,
                "inspect same finding",
                "invalid check json",
                "",
                &root_arg,
            );
        }
    };
    let action = &report["canonical_next_action"];
    let detail_route = action["stop"]["detail_route"]
        .as_str()
        .unwrap_or_default()
        .trim();
    if detail_route.is_empty() {
        return row!(
            "check_result_inspect",
            "check result -> inspect or repair",
            "ripr check --format json",
            selected,
            true,
            RowResult::HonestLimitation,
            "check carried no followable inspect route on this fixture",
            "inspect same finding",
            "no detail_route",
            &action["action_class"].to_string(),
            &root_arg,
        );
    }
    let finding_id = report["findings"]
        .as_array()
        .and_then(|findings| findings.first())
        .and_then(|finding| finding["id"].as_str())
        .unwrap_or_default();
    let explained = match follow_printed_from_foreign(fixture, detail_route) {
        Ok(output) => output,
        Err(error) => {
            return row!(
                "check_result_inspect",
                "check result -> inspect or repair",
                "ripr check --format json",
                selected,
                true,
                RowResult::InstrumentFailure,
                &error,
                "inspect same finding",
                "follow failed",
                detail_route,
                &root_arg,
            );
        }
    };
    if !explained.status.success() {
        return row!(
            "check_result_inspect",
            "check result -> inspect or repair",
            "ripr check --format json",
            selected,
            true,
            RowResult::CommandRefused,
            &String::from_utf8_lossy(&explained.stderr),
            "inspect same finding",
            "explain refused",
            detail_route,
            &root_arg,
        );
    }
    let stdout = String::from_utf8_lossy(&explained.stdout);
    if finding_id.is_empty() || !stdout.contains(&format!("id: {finding_id}")) {
        return row!(
            "check_result_inspect",
            "check result -> inspect or repair",
            "ripr check --format json",
            selected,
            true,
            RowResult::WrongSubject,
            "explain output did not reopen the check finding id",
            "inspect same finding",
            "missing finding id in explain",
            detail_route,
            &root_arg,
        );
    }
    row!(
        "check_result_inspect",
        "check result -> inspect or repair",
        "ripr check --format json",
        selected,
        true,
        RowResult::AdvancedExpectedState,
        "followed detail_route from foreign cwd and reopened the finding",
        "inspect same finding",
        "explain showed finding id",
        detail_route,
        &root_arg,
    )
}

pub fn repair_card_to_repair(fixture: &BoundaryFixture) -> RowReport {
    let root_arg = fixture.root_arg();
    let card = match run_ripr(
        &fixture.root,
        &[
            "agent",
            "card",
            "--root",
            &root_arg,
            "--seam-id",
            FIXTURE_SEAM,
            "--json",
        ],
    ) {
        Ok(output) => output,
        Err(error) => {
            return row!(
                "repair_card_repair",
                "RepairCard -> repair / details",
                "ripr agent card --json",
                true,
                false,
                RowResult::InstrumentFailure,
                &error,
                "start repair for seam",
                "spawn failed",
                FIXTURE_SEAM,
                &root_arg,
            );
        }
    };
    let card_json = match parse_json_output(&card) {
        Ok(value) => value,
        Err(reason) => {
            return row!(
                "repair_card_repair",
                "RepairCard -> repair / details",
                "ripr agent card --json",
                true,
                true,
                RowResult::InstrumentFailure,
                &reason,
                "start repair for seam",
                "invalid card json",
                FIXTURE_SEAM,
                &root_arg,
            );
        }
    };
    let canonical = &card_json["canonical_next_action"];
    if canonical["action_class"] != "run_command" {
        let stop_kind = canonical["stop"]["kind"].as_str().unwrap_or_default();
        return row!(
            "repair_card_repair",
            "RepairCard -> repair / details",
            "ripr agent card --json",
            true,
            true,
            RowResult::HonestLimitation,
            &format!(
                "card canonical class was {} (stop kind {stop_kind})",
                canonical["action_class"]
            ),
            "start repair for seam",
            "non-run_command",
            FIXTURE_SEAM,
            &root_arg,
        );
    }
    let display = canonical["command"]["display"]
        .as_str()
        .unwrap_or_default()
        .trim();
    if display.is_empty() {
        return row!(
            "repair_card_repair",
            "RepairCard -> repair / details",
            "ripr agent card --json",
            true,
            true,
            RowResult::CommandRefused,
            "run_command card carried no executable display",
            "start repair for seam",
            "missing command display",
            FIXTURE_SEAM,
            &root_arg,
        );
    }
    let before = match follow_printed_at_root(fixture, display) {
        Ok(output) => output,
        Err(error) => {
            return row!(
                "repair_card_repair",
                "RepairCard -> repair / details",
                "ripr agent card --json",
                true,
                true,
                RowResult::InstrumentFailure,
                &error,
                "start repair for seam",
                "follow card command failed",
                display,
                &root_arg,
            );
        }
    };
    if !before.status.success() || attempt_ids(&fixture.root).is_empty() {
        return row!(
            "repair_card_repair",
            "RepairCard -> repair / details",
            "ripr agent card --json",
            true,
            true,
            RowResult::CommandRefused,
            &String::from_utf8_lossy(&before.stderr),
            "start repair for seam",
            "repair did not start attempt",
            FIXTURE_SEAM,
            &root_arg,
        );
    }
    row!(
        "repair_card_repair",
        "RepairCard -> repair / details",
        "ripr agent card --json",
        true,
        true,
        RowResult::AdvancedExpectedState,
        "card canonical command advanced to a live repair attempt",
        "awaiting_edit attempt",
        "repair before phase succeeded",
        display,
        &root_arg,
    )
}

pub fn ripr_repair_active_attempt(fixture: &BoundaryFixture) -> RowReport {
    let root_arg = fixture.root_arg();
    let repair = match run_ripr(&fixture.root, &["repair", "--root", &root_arg]) {
        Ok(output) => output,
        Err(error) => {
            return row!(
                "ripr_repair_attempt",
                "ripr repair -> active RepairAttempt",
                "ripr repair",
                true,
                false,
                RowResult::InstrumentFailure,
                &error,
                "one attempt",
                "spawn failed",
                "",
                &root_arg,
            );
        }
    };
    let ids = attempt_ids(&fixture.root);
    if repair.status.success() && ids.len() == 1 {
        return row!(
            "ripr_repair_attempt",
            "ripr repair -> active RepairAttempt",
            "ripr repair",
            true,
            true,
            RowResult::AdvancedExpectedState,
            "facade repair created exactly one attempt",
            "awaiting_edit",
            &format!("attempt {}", ids[0]),
            FIXTURE_SEAM,
            &root_arg,
        );
    }
    row!(
        "ripr_repair_attempt",
        "ripr repair -> active RepairAttempt",
        "ripr repair",
        true,
        true,
        RowResult::CommandRefused,
        &String::from_utf8_lossy(&repair.stderr),
        "one attempt",
        &format!("attempt count {}", ids.len()),
        "",
        &root_arg,
    )
}

pub fn ripr_status_continue(fixture: &BoundaryFixture) -> RowReport {
    let root_arg = fixture.root_arg();
    let _ = run_ripr(&fixture.root, &["repair", "--root", &root_arg]);
    let ids = attempt_ids(&fixture.root);
    let Some(attempt_id) = ids.first() else {
        return row!(
            "ripr_status_continue",
            "ripr status -> continue / choose / restart / terminal details",
            "ripr status --json",
            true,
            true,
            RowResult::InstrumentFailure,
            "no attempt to inspect",
            "continue command",
            "missing attempt",
            "",
            &root_arg,
        );
    };
    let status = match run_ripr(
        &fixture.root,
        &[
            "status",
            "--root",
            &root_arg,
            "--attempt",
            attempt_id,
            "--json",
        ],
    ) {
        Ok(output) => output,
        Err(error) => {
            return row!(
                "ripr_status_continue",
                "ripr status -> continue / choose / restart / terminal details",
                "ripr status --json",
                true,
                false,
                RowResult::InstrumentFailure,
                &error,
                "continue command",
                "spawn failed",
                attempt_id,
                &root_arg,
            );
        }
    };
    let report = match parse_json_output(&status) {
        Ok(value) => value,
        Err(reason) => {
            return row!(
                "ripr_status_continue",
                "ripr status -> continue / choose / restart / terminal details",
                "ripr status --json",
                true,
                true,
                RowResult::InstrumentFailure,
                &reason,
                "continue command",
                "invalid status json",
                attempt_id,
                &root_arg,
            );
        }
    };
    let command = report
        .pointer("/next_action/command")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if command.is_empty() {
        return row!(
            "ripr_status_continue",
            "ripr status -> continue / choose / restart / terminal details",
            "ripr status --json",
            true,
            true,
            RowResult::HonestLimitation,
            "status did not offer continue on this state",
            "continue command",
            "missing next_action command",
            attempt_id,
            &root_arg,
        );
    }
    if !command.contains("ripr continue") {
        return row!(
            "ripr_status_continue",
            "ripr status -> continue / choose / restart / terminal details",
            "ripr status --json",
            true,
            true,
            RowResult::HonestLimitation,
            "status did not offer continue on this state",
            "continue command",
            command,
            attempt_id,
            &root_arg,
        );
    }
    let pricing =
        std::fs::read_to_string(fixture.root.join("tests/pricing.rs")).unwrap_or_default();
    if std::fs::write(
        fixture.root.join("tests/pricing.rs"),
        format!("{pricing}{BOUNDARY_TEST_APPEND}"),
    )
    .is_err()
    {
        return row!(
            "ripr_status_continue",
            "ripr status -> continue / choose / restart / terminal details",
            "ripr status --json",
            true,
            true,
            RowResult::InstrumentFailure,
            "could not write focused edit before status-produced continue",
            "continue command",
            "edit failed",
            command,
            &root_arg,
        );
    }
    let continued = match follow_printed_at_root(fixture, command) {
        Ok(output) => output,
        Err(error) => {
            return row!(
                "ripr_status_continue",
                "ripr status -> continue / choose / restart / terminal details",
                "ripr status --json",
                true,
                true,
                RowResult::InstrumentFailure,
                &error,
                "continue command",
                "follow status command failed",
                command,
                &root_arg,
            );
        }
    };
    if continued.status.success() {
        return row!(
            "ripr_status_continue",
            "ripr status -> continue / choose / restart / terminal details",
            "ripr status --json",
            true,
            true,
            RowResult::AdvancedExpectedState,
            "status-produced continue command advanced the live attempt",
            "continue command",
            "continue exit 0",
            command,
            &root_arg,
        );
    }
    let stderr = String::from_utf8_lossy(&continued.stderr).into_owned();
    if stderr.contains("prerequisite")
        || stderr.contains("Prerequisite")
        || stderr.contains("awaiting_edit")
    {
        return row!(
            "ripr_status_continue",
            "ripr status -> continue / choose / restart / terminal details",
            "ripr status --json",
            true,
            true,
            RowResult::PrerequisiteRequired,
            &stderr,
            "continue command",
            "continue refused with named prerequisite",
            command,
            &root_arg,
        );
    }
    row!(
        "ripr_status_continue",
        "ripr status -> continue / choose / restart / terminal details",
        "ripr status --json",
        true,
        true,
        RowResult::CommandRefused,
        &stderr,
        "continue command",
        "continue refused without prerequisite evidence",
        command,
        &root_arg,
    )
}

pub fn ripr_continue_advance(fixture: &BoundaryFixture) -> RowReport {
    let root_arg = fixture.root_arg();
    let repair = match run_ripr(&fixture.root, &["repair", "--root", &root_arg]) {
        Ok(output) => output,
        Err(error) => {
            return row!(
                "ripr_continue_advance",
                "ripr continue -> terminal or next governed state",
                "ripr continue",
                true,
                false,
                RowResult::InstrumentFailure,
                &error,
                "ready_to_finish",
                "spawn failed",
                "",
                &root_arg,
            );
        }
    };
    if !repair.status.success() {
        return row!(
            "ripr_continue_advance",
            "ripr continue -> terminal or next governed state",
            "ripr continue",
            true,
            true,
            RowResult::CommandRefused,
            &String::from_utf8_lossy(&repair.stderr),
            "ready_to_finish",
            "repair refused",
            "",
            &root_arg,
        );
    }
    let attempt_id = attempt_ids(&fixture.root)
        .into_iter()
        .next()
        .unwrap_or_default();
    let pricing =
        std::fs::read_to_string(fixture.root.join("tests/pricing.rs")).unwrap_or_default();
    if std::fs::write(
        fixture.root.join("tests/pricing.rs"),
        format!("{pricing}{BOUNDARY_TEST_APPEND}"),
    )
    .is_err()
    {
        return row!(
            "ripr_continue_advance",
            "ripr continue -> terminal or next governed state",
            "ripr continue",
            true,
            true,
            RowResult::InstrumentFailure,
            "could not write focused edit",
            "ready_to_finish",
            "edit failed",
            &attempt_id,
            &root_arg,
        );
    }
    let continued = match run_ripr(&fixture.root, &["continue", "--root", &root_arg]) {
        Ok(output) => output,
        Err(error) => {
            return row!(
                "ripr_continue_advance",
                "ripr continue -> terminal or next governed state",
                "ripr continue",
                true,
                true,
                RowResult::InstrumentFailure,
                &error,
                "ready_to_finish",
                "continue spawn failed",
                &attempt_id,
                &root_arg,
            );
        }
    };
    if continued.status.success() {
        return row!(
            "ripr_continue_advance",
            "ripr continue -> terminal or next governed state",
            "ripr continue",
            true,
            true,
            RowResult::AdvancedExpectedState,
            "continue advanced the sole current attempt after the focused edit",
            "ready_to_finish",
            "continue exit 0",
            &attempt_id,
            &root_arg,
        );
    }
    let stderr = String::from_utf8_lossy(&continued.stderr).into_owned();
    if stderr.contains("prerequisite")
        || stderr.contains("Prerequisite")
        || stderr.contains("awaiting_edit")
    {
        return row!(
            "ripr_continue_advance",
            "ripr continue -> terminal or next governed state",
            "ripr continue",
            true,
            true,
            RowResult::PrerequisiteRequired,
            &stderr,
            "ready_to_finish",
            "continue named a prerequisite",
            &attempt_id,
            &root_arg,
        );
    }
    row!(
        "ripr_continue_advance",
        "ripr continue -> terminal or next governed state",
        "ripr continue",
        true,
        true,
        RowResult::CommandRefused,
        &stderr,
        "ready_to_finish",
        "continue failed without prerequisite evidence",
        &attempt_id,
        &root_arg,
    )
}

pub fn doctor_recovery_action(fixture: &BoundaryFixture) -> RowReport {
    let root_arg = fixture.root_arg();
    let _ = std::fs::write(fixture.root.join("ripr.toml"), "this is = not [valid toml");
    let doctor = match run_ripr(&fixture.root, &["doctor", "--root", &root_arg, "--json"]) {
        Ok(output) => output,
        Err(error) => {
            return row!(
                "doctor_recovery",
                "doctor -> precise setup or recovery action",
                "ripr doctor --json",
                true,
                false,
                RowResult::InstrumentFailure,
                &error,
                "config recovery stop",
                "spawn failed",
                "",
                &root_arg,
            );
        }
    };
    if doctor.stdout.is_empty() {
        return row!(
            "doctor_recovery",
            "doctor -> precise setup or recovery action",
            "ripr doctor --json",
            true,
            true,
            RowResult::InstrumentFailure,
            &String::from_utf8_lossy(&doctor.stderr),
            "config recovery stop",
            "doctor produced no json stdout",
            "",
            &root_arg,
        );
    }
    let doc = match serde_json::from_slice::<Value>(&doctor.stdout) {
        Ok(value) => value,
        Err(reason) => {
            return row!(
                "doctor_recovery",
                "doctor -> precise setup or recovery action",
                "ripr doctor --json",
                true,
                true,
                RowResult::InstrumentFailure,
                &format!("{reason}\n{}", String::from_utf8_lossy(&doctor.stdout)),
                "config recovery stop",
                "invalid doctor json",
                "",
                &root_arg,
            );
        }
    };
    let action = doc.get("canonical_next_action");
    if action.is_some()
        && action
            .and_then(|value| value.get("stop"))
            .and_then(|stop| stop.get("kind"))
            .and_then(|kind| kind.as_str())
            == Some("doctor_recovery")
    {
        return row!(
            "doctor_recovery",
            "doctor -> precise setup or recovery action",
            "ripr doctor --json",
            true,
            true,
            RowResult::HonestLimitation,
            "doctor named typed config recovery without inventing a runnable check route",
            "doctor_recovery stop",
            "canonical_next_action present",
            "config",
            &root_arg,
        );
    }
    row!(
        "doctor_recovery",
        "doctor -> precise setup or recovery action",
        "ripr doctor --json",
        true,
        true,
        RowResult::WrongSubject,
        "broken config must surface doctor_recovery canonical action",
        "doctor_recovery stop",
        "missing or wrong stop",
        "",
        &root_arg,
    )
}

pub fn pilot_delegated_action(fixture: &BoundaryFixture) -> RowReport {
    let root_arg = fixture.root_arg();
    let pilot = match run_ripr(
        &fixture.root,
        &["pilot", "--root", &root_arg, "--quiet", "--max-seams", "1"],
    ) {
        Ok(output) => output,
        Err(error) => {
            return row!(
                "pilot_delegated",
                "pilot -> delegated check/repair/inspect action",
                "ripr pilot",
                true,
                false,
                RowResult::InstrumentFailure,
                &error,
                "delegated transaction",
                "spawn failed",
                "",
                &root_arg,
            );
        }
    };
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&pilot.stdout),
        String::from_utf8_lossy(&pilot.stderr)
    );
    if combined.contains("ripr check") || combined.contains("ripr repair") {
        return row!(
            "pilot_delegated",
            "pilot -> delegated check/repair/inspect action",
            "ripr pilot",
            true,
            true,
            RowResult::AdvancedExpectedState,
            "pilot delegated to an ordinary check or repair route on the boundary fixture",
            "pilot transaction",
            "delegated route text present",
            "pilot",
            &root_arg,
        );
    }
    if !pilot.status.success() {
        return row!(
            "pilot_delegated",
            "pilot -> delegated check/repair/inspect action",
            "ripr pilot",
            true,
            true,
            RowResult::CommandRefused,
            &combined,
            "pilot transaction",
            "pilot exited non-zero without a delegated route",
            "pilot",
            &root_arg,
        );
    }
    row!(
        "pilot_delegated",
        "pilot -> delegated check/repair/inspect action",
        "ripr pilot",
        true,
        true,
        RowResult::HonestLimitation,
        "pilot ended without a copyable delegated route on this fixture",
        "pilot transaction",
        &combined,
        "pilot",
        &root_arg,
    )
}

pub fn control_wrong_root_decoy(fixture: &BoundaryFixture) -> RowReport {
    let root_arg = fixture.root_arg();
    let decoy_arg = fixture.foreign_cwd().to_string_lossy().into_owned();
    let positive = match run_ripr(&fixture.root, &["check", "--root", &root_arg, "--json"]) {
        Ok(output) => output,
        Err(error) => {
            return row!(
                "control_wrong_root",
                "control: foreign root",
                "ripr check --json",
                true,
                false,
                RowResult::InstrumentFailure,
                &error,
                "fixture root check must succeed before decoy control",
                "positive check spawn failed",
                &decoy_arg,
                &root_arg,
            );
        }
    };
    if !positive.status.success() {
        return row!(
            "control_wrong_root",
            "control: foreign root",
            "ripr check --json",
            true,
            true,
            RowResult::InstrumentFailure,
            &String::from_utf8_lossy(&positive.stderr),
            "fixture root check must succeed before decoy control",
            "positive check refused",
            &decoy_arg,
            &root_arg,
        );
    }
    let output = match run_ripr(
        fixture.foreign_cwd(),
        &["check", "--root", &decoy_arg, "--json"],
    ) {
        Ok(output) => output,
        Err(error) => {
            return row!(
                "control_wrong_root",
                "control: foreign root",
                "ripr check --json",
                true,
                false,
                RowResult::InstrumentFailure,
                &error,
                "no authoritative read of fixture",
                "spawn failed",
                &decoy_arg,
                &root_arg,
            );
        }
    };
    if output.status.success() {
        let text = String::from_utf8_lossy(&output.stdout);
        if text.contains(FIXTURE_SEAM) || text.contains("discounted_total") {
            return row!(
                "control_wrong_root",
                "control: foreign root",
                "ripr check --json",
                true,
                true,
                RowResult::WrongSubject,
                "decoy root must not observe the boundary fixture finding",
                "refusal or empty unrelated repo",
                "leaked fixture subject into decoy root",
                &decoy_arg,
                &root_arg,
            );
        }
        return row!(
            "control_wrong_root",
            "control: foreign root",
            "ripr check --json",
            true,
            true,
            RowResult::AdvancedExpectedState,
            "empty decoy root did not inherit committed fixture analysis",
            "isolated decoy root",
            "check succeeded without fixture ids",
            &decoy_arg,
            &root_arg,
        );
    }
    row!(
        "control_wrong_root",
        "control: foreign root",
        "ripr check --json",
        true,
        true,
        RowResult::CommandRefused,
        &String::from_utf8_lossy(&output.stderr),
        "isolated decoy root",
        "check refused on empty decoy",
        &decoy_arg,
        &root_arg,
    )
}

pub fn control_committed_vs_worktree(fixture: &BoundaryFixture) -> RowReport {
    let root_arg = fixture.root_arg();
    let _ = std::fs::write(
        fixture.root.join("src/lib.rs"),
        "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount > discount_threshold {\n        amount - 20\n    } else {\n        amount\n    }\n}\n",
    );
    let committed = run_ripr(
        &fixture.root,
        &["check", "--root", &root_arg, "--committed", "--json"],
    );
    let worktree = run_ripr(
        &fixture.root,
        &["check", "--root", &root_arg, "--worktree", "--json"],
    );
    let (Ok(committed), Ok(worktree)) = (committed, worktree) else {
        return row!(
            "control_diff_mode",
            "control: diff mode",
            "ripr check --json",
            true,
            true,
            RowResult::InstrumentFailure,
            "could not run committed/worktree checks",
            "distinct diff_source actions",
            "spawn failed",
            "",
            &root_arg,
        );
    };
    let committed_json = parse_json_output(&committed).unwrap_or(Value::Null);
    let worktree_json = parse_json_output(&worktree).unwrap_or(Value::Null);
    let committed_source = committed_json["canonical_next_action"]["subject"]["diff_source"]
        .as_object()
        .and_then(|map| map.keys().next().map(|k| k.to_string()))
        .unwrap_or_default();
    let worktree_source = worktree_json["canonical_next_action"]["subject"]["diff_source"]
        .as_object()
        .and_then(|map| map.keys().next().map(|k| k.to_string()))
        .unwrap_or_default();
    if committed_source == "committed"
        && worktree_source == "working_tree"
        && committed_json["findings"] != worktree_json["findings"]
    {
        return row!(
            "control_diff_mode",
            "control: diff mode",
            "ripr check --json",
            true,
            true,
            RowResult::AdvancedExpectedState,
            "committed and working-tree modes stayed distinct on a dirty fixture",
            "distinct diff_source and findings",
            "modes differ",
            "",
            &root_arg,
        );
    }
    let observed = format!("committed={committed_source}, worktree={worktree_source}");
    row!(
        "control_diff_mode",
        "control: diff mode",
        "ripr check --json",
        true,
        true,
        RowResult::StaleAction,
        "committed vs worktree did not diverge as expected on dirty fixture",
        "distinct diff_source",
        &observed,
        "",
        &root_arg,
    )
}

pub fn cli_projection_parity(fixture: &BoundaryFixture) -> RowReport {
    let root_arg = fixture.root_arg();
    let json = match run_ripr(
        &fixture.root,
        &["check", "--root", &root_arg, "--worktree", "--json"],
    ) {
        Ok(output) => output,
        Err(error) => {
            return row!(
                "cli_projection_parity",
                "projection parity (CLI human/json)",
                "ripr check",
                true,
                false,
                RowResult::InstrumentFailure,
                &error,
                "same inspect route",
                "spawn failed",
                "",
                &root_arg,
            );
        }
    };
    let human = match run_ripr(&fixture.root, &["check", "--root", &root_arg, "--worktree"]) {
        Ok(output) => output,
        Err(error) => {
            return row!(
                "cli_projection_parity",
                "projection parity (CLI human/json)",
                "ripr check",
                true,
                false,
                RowResult::InstrumentFailure,
                &error,
                "same inspect route",
                "human spawn failed",
                "",
                &root_arg,
            );
        }
    };
    let report = match parse_json_output(&json) {
        Ok(value) => value,
        Err(reason) => {
            return row!(
                "cli_projection_parity",
                "projection parity (CLI human/json)",
                "ripr check",
                true,
                true,
                RowResult::InstrumentFailure,
                &reason,
                "same inspect route",
                "invalid json",
                "",
                &root_arg,
            );
        }
    };
    if !human.status.success() {
        return row!(
            "cli_projection_parity",
            "projection parity (CLI human/json)",
            "ripr check",
            true,
            true,
            RowResult::CommandRefused,
            &String::from_utf8_lossy(&human.stderr),
            "same inspect route",
            "human check failed",
            "",
            &root_arg,
        );
    }
    let route = report["canonical_next_action"]["stop"]["detail_route"]
        .as_str()
        .unwrap_or_default()
        .trim();
    let human_out = String::from_utf8_lossy(&human.stdout);
    let printed_explain = human_out
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("ripr explain "));
    if !route.is_empty()
        && let Some(line) = printed_explain
        && line == route
    {
        return row!(
            "cli_projection_parity",
            "projection parity (CLI human/json)",
            "ripr check",
            true,
            true,
            RowResult::AdvancedExpectedState,
            "human listing carried the same inspect route as check JSON",
            "matching detail_route",
            line,
            "",
            &root_arg,
        );
    }
    row!(
        "cli_projection_parity",
        "projection parity (CLI human/json)",
        "ripr check",
        true,
        true,
        RowResult::StaleAction,
        "human and JSON inspect routes diverged",
        "matching detail_route",
        route,
        "",
        &root_arg,
    )
}

const UNKNOWN_ATTEMPT: &str = "repair-attempt-ffffffffffffffffffffffff";

/// Slice 3, discriminator 4 (attempt): an attempt id that names no recorded
/// attempt must not be satisfied by the one live attempt. The unknown id's
/// status has to stay unvalidated — no state, seam, or next action borrowed
/// from the real attempt — while the real id still resolves.
pub fn control_attempt_identity(fixture: &BoundaryFixture) -> RowReport {
    let root_arg = fixture.root_arg();
    let fail = |result: RowResult, reason: &str, observed: &str, action: &str| {
        row!(
            "control_attempt_identity",
            "control: attempt identity",
            "ripr status --json",
            true,
            true,
            result,
            reason,
            "unknown attempt stays unvalidated; real attempt resolves",
            observed,
            action,
            &root_arg,
        )
    };
    let repair = match run_ripr(&fixture.root, &["repair", "--root", &root_arg]) {
        Ok(output) => output,
        Err(error) => return fail(RowResult::InstrumentFailure, &error, "spawn failed", ""),
    };
    let ids = attempt_ids(&fixture.root);
    if !repair.status.success() || ids.len() != 1 {
        return fail(
            RowResult::InstrumentFailure,
            "repair did not create exactly one attempt for the identity control",
            "attempt setup failed",
            "",
        );
    }
    let real_id = ids[0].clone();
    if real_id == UNKNOWN_ATTEMPT {
        return fail(
            RowResult::InstrumentFailure,
            "fixture attempt collided with the unknown control id",
            "id collision",
            &real_id,
        );
    }
    let real = match run_ripr(
        &fixture.root,
        &[
            "status",
            "--root",
            &root_arg,
            "--attempt",
            &real_id,
            "--json",
        ],
    ) {
        Ok(output) => output,
        Err(error) => {
            return fail(
                RowResult::InstrumentFailure,
                &error,
                "real status failed",
                &real_id,
            );
        }
    };
    let real_json = match parse_json_output(&real) {
        Ok(value) => value,
        Err(reason) => {
            return fail(
                RowResult::InstrumentFailure,
                &reason,
                "real status invalid",
                &real_id,
            );
        }
    };
    if real_json["attempt"]["attempt_id"] != real_id || real_json["attempt"]["state"].is_null() {
        return fail(
            RowResult::InstrumentFailure,
            "status for the recorded attempt did not resolve its own state",
            "real attempt unresolved",
            &real_id,
        );
    }
    let unknown = match run_ripr(
        &fixture.root,
        &[
            "status",
            "--root",
            &root_arg,
            "--attempt",
            UNKNOWN_ATTEMPT,
            "--json",
        ],
    ) {
        Ok(output) => output,
        Err(error) => {
            return fail(
                RowResult::InstrumentFailure,
                &error,
                "unknown status failed",
                UNKNOWN_ATTEMPT,
            );
        }
    };
    if !unknown.status.success() {
        return fail(
            RowResult::CommandRefused,
            &String::from_utf8_lossy(&unknown.stderr),
            "unknown attempt refused",
            UNKNOWN_ATTEMPT,
        );
    }
    let unknown_json = match parse_json_output(&unknown) {
        Ok(value) => value,
        Err(reason) => {
            return fail(
                RowResult::InstrumentFailure,
                &reason,
                "unknown status invalid",
                UNKNOWN_ATTEMPT,
            );
        }
    };
    let attempt = &unknown_json["attempt"];
    let borrowed = !attempt["state"].is_null()
        || !attempt["seam_id"].is_null()
        || !unknown_json["next_action"].is_null()
        || attempt["attempt_id"] == real_id;
    if borrowed {
        return fail(
            RowResult::WrongSubject,
            "unknown attempt id was satisfied by the live attempt's state",
            "unknown attempt borrowed real state",
            UNKNOWN_ATTEMPT,
        );
    }
    if attempt["attempt_id"] != UNKNOWN_ATTEMPT
        || attempt["status_class"] != "corrupt_or_unavailable"
    {
        return fail(
            RowResult::WrongSubject,
            "unknown attempt was not reported corrupt_or_unavailable under its own id",
            "unknown attempt misclassified",
            UNKNOWN_ATTEMPT,
        );
    }
    if attempt_ids(&fixture.root) != ids {
        return fail(
            RowResult::WrongSubject,
            "read-only status changed the recorded attempt set",
            "attempt set changed",
            UNKNOWN_ATTEMPT,
        );
    }
    row!(
        "control_attempt_identity",
        "control: attempt identity",
        "ripr status --json",
        true,
        true,
        RowResult::AdvancedExpectedState,
        "unknown attempt stayed corrupt_or_unavailable with no borrowed state; real attempt resolved",
        "unknown attempt stays unvalidated; real attempt resolves",
        "unknown unvalidated, real resolved",
        UNKNOWN_ATTEMPT,
        &root_arg,
    )
}

/// Slice 3, discriminator 11 (terminal idempotency): repeating the complete
/// action on a finished attempt cannot duplicate the attempt or its receipt.
pub fn terminal_idempotency(fixture: &BoundaryFixture) -> RowReport {
    let root_arg = fixture.root_arg();
    let repair = match run_ripr(&fixture.root, &["repair", "--root", &root_arg]) {
        Ok(output) => output,
        Err(error) => {
            return row!(
                "terminal_idempotency",
                "terminal idempotency",
                "ripr continue",
                true,
                false,
                RowResult::InstrumentFailure,
                &error,
                "repeat leaves one finished attempt and one receipt",
                "spawn failed",
                "",
                &root_arg,
            );
        }
    };
    let ids = attempt_ids(&fixture.root);
    if !repair.status.success() || ids.len() != 1 {
        return row!(
            "terminal_idempotency",
            "terminal idempotency",
            "ripr continue",
            true,
            true,
            RowResult::InstrumentFailure,
            "repair did not create exactly one attempt for the terminal control",
            "repeat leaves one finished attempt and one receipt",
            "attempt setup failed",
            "",
            &root_arg,
        );
    }
    let attempt_id = ids[0].clone();
    let pricing = match std::fs::read_to_string(fixture.root.join("tests/pricing.rs")) {
        Ok(pricing) => pricing,
        Err(error) => {
            return row!(
                "terminal_idempotency",
                "terminal idempotency",
                "ripr continue",
                true,
                true,
                RowResult::InstrumentFailure,
                &error.to_string(),
                "repeat leaves one finished attempt and one receipt",
                "could not read focused test file",
                &attempt_id,
                &root_arg,
            );
        }
    };
    if std::fs::write(
        fixture.root.join("tests/pricing.rs"),
        format!("{pricing}{BOUNDARY_TEST_APPEND}"),
    )
    .is_err()
    {
        return row!(
            "terminal_idempotency",
            "terminal idempotency",
            "ripr continue",
            true,
            true,
            RowResult::InstrumentFailure,
            "could not write focused edit",
            "repeat leaves one finished attempt and one receipt",
            "edit failed",
            &attempt_id,
            &root_arg,
        );
    }
    let first = match run_ripr(&fixture.root, &["continue", "--root", &root_arg]) {
        Ok(output) => output,
        Err(error) => {
            return row!(
                "terminal_idempotency",
                "terminal idempotency",
                "ripr continue",
                true,
                true,
                RowResult::InstrumentFailure,
                &error,
                "repeat leaves one finished attempt and one receipt",
                "first continue spawn failed",
                &attempt_id,
                &root_arg,
            );
        }
    };
    if !first.status.success() {
        // The row's precondition is a finished attempt; a refused first
        // continue means the repeat was never exercised, so this is a row
        // failure, not an acceptable limitation.
        return row!(
            "terminal_idempotency",
            "terminal idempotency",
            "ripr continue",
            true,
            true,
            RowResult::CommandRefused,
            &String::from_utf8_lossy(&first.stderr),
            "repeat leaves one finished attempt and one receipt",
            "first continue did not finish the attempt",
            &attempt_id,
            &root_arg,
        );
    }
    let receipt = fixture
        .root
        .join("target/ripr/repair-attempts")
        .join(&attempt_id)
        .join("artifacts/agent-receipt.json");
    if attempt_ids(&fixture.root) != ids || !receipt.is_file() {
        return row!(
            "terminal_idempotency",
            "terminal idempotency",
            "ripr continue",
            true,
            true,
            RowResult::InstrumentFailure,
            "first continue did not leave exactly the started attempt and its receipt",
            "repeat leaves one finished attempt and one receipt",
            "terminal state not established",
            &attempt_id,
            &root_arg,
        );
    }
    let repeated = match run_ripr(&fixture.root, &["continue", "--root", &root_arg]) {
        Ok(output) => output,
        Err(error) => {
            return row!(
                "terminal_idempotency",
                "terminal idempotency",
                "ripr continue",
                true,
                true,
                RowResult::InstrumentFailure,
                &error,
                "repeat leaves one finished attempt and one receipt",
                "repeat spawn failed",
                &attempt_id,
                &root_arg,
            );
        }
    };
    if attempt_ids(&fixture.root) != ids || !receipt.is_file() {
        return row!(
            "terminal_idempotency",
            "terminal idempotency",
            "ripr continue",
            true,
            true,
            RowResult::NonterminalOrCycle,
            "repeating continue duplicated the attempt or receipt",
            "repeat leaves one finished attempt and one receipt",
            "attempt set grew on repeat",
            &attempt_id,
            &root_arg,
        );
    }
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&repeated.stdout),
        String::from_utf8_lossy(&repeated.stderr)
    );
    if repeated.status.success()
        && (combined.contains("already complete")
            || combined.contains("finished_current")
            || combined.contains("is complete"))
    {
        return row!(
            "terminal_idempotency",
            "terminal idempotency",
            "ripr continue",
            true,
            true,
            RowResult::TerminalStateConfirmed,
            "repeated continue confirmed the finished attempt without duplicating it or its receipt",
            "repeat leaves one finished attempt and one receipt",
            "repeat named the completed attempt; attempt set unchanged",
            &attempt_id,
            &root_arg,
        );
    }
    row!(
        "terminal_idempotency",
        "terminal idempotency",
        "ripr continue",
        true,
        true,
        RowResult::CommandRefused,
        &combined,
        "repeat leaves one finished attempt and one receipt",
        "repeat did not confirm the terminal state",
        &attempt_id,
        &root_arg,
    )
}

/// Slice 4, discriminator 5 (artifact producer): deleting the attempt
/// manifest must leave the consumer naming the missing artifact instead of
/// fabricating state, and the governed action must refuse without creating
/// a replacement attempt.
pub fn control_missing_artifact(fixture: &BoundaryFixture) -> RowReport {
    let root_arg = fixture.root_arg();
    let fail = |result: RowResult, reason: &str, observed: &str, action: &str| {
        row!(
            "control_missing_artifact",
            "control: artifact producer",
            "ripr status --json",
            true,
            true,
            result,
            reason,
            "missing manifest named; no state fabricated; continue refuses",
            observed,
            action,
            &root_arg,
        )
    };
    let repair = match run_ripr(&fixture.root, &["repair", "--root", &root_arg]) {
        Ok(output) => output,
        Err(error) => return fail(RowResult::InstrumentFailure, &error, "spawn failed", ""),
    };
    let ids = attempt_ids(&fixture.root);
    if !repair.status.success() || ids.len() != 1 {
        return fail(
            RowResult::InstrumentFailure,
            "repair did not create exactly one attempt for the artifact control",
            "attempt setup failed",
            "",
        );
    }
    let attempt_id = ids[0].clone();
    let manifest = fixture
        .root
        .join("target/ripr/repair-attempts")
        .join(&attempt_id)
        .join("attempt.json");
    if std::fs::remove_file(&manifest).is_err() {
        return fail(
            RowResult::InstrumentFailure,
            "could not delete the attempt manifest for the artifact control",
            "manifest delete failed",
            &attempt_id,
        );
    }
    let status = match run_ripr(
        &fixture.root,
        &[
            "status",
            "--root",
            &root_arg,
            "--attempt",
            &attempt_id,
            "--json",
        ],
    ) {
        Ok(output) => output,
        Err(error) => {
            return fail(
                RowResult::InstrumentFailure,
                &error,
                "status spawn failed",
                &attempt_id,
            );
        }
    };
    if !status.status.success() {
        return fail(
            RowResult::CommandRefused,
            &String::from_utf8_lossy(&status.stderr),
            "status refused the missing manifest",
            &attempt_id,
        );
    }
    let status_json = match parse_json_output(&status) {
        Ok(value) => value,
        Err(reason) => {
            return fail(
                RowResult::InstrumentFailure,
                &reason,
                "status invalid",
                &attempt_id,
            );
        }
    };
    let attempt = &status_json["attempt"];
    if !attempt["state"].is_null() || !attempt["seam_id"].is_null() {
        return fail(
            RowResult::WrongSubject,
            "status fabricated attempt state after its manifest was deleted",
            "state fabricated without manifest",
            &attempt_id,
        );
    }
    let names_manifest = [
        &attempt["unreadable_reason"],
        &attempt["baseline_unavailable_reason"],
    ]
    .iter()
    .any(|field| {
        field
            .as_str()
            .is_some_and(|text| text.contains("attempt.json"))
    });
    if attempt["status_class"] != "corrupt_or_unavailable" || !names_manifest {
        return fail(
            RowResult::WrongSubject,
            "status did not name the missing attempt manifest as corrupt_or_unavailable",
            "missing manifest not named",
            &attempt_id,
        );
    }
    let continued = match run_ripr(&fixture.root, &["continue", "--root", &root_arg]) {
        Ok(output) => output,
        Err(error) => {
            return fail(
                RowResult::InstrumentFailure,
                &error,
                "continue spawn failed",
                &attempt_id,
            );
        }
    };
    if continued.status.success() || attempt_ids(&fixture.root) != ids {
        return fail(
            RowResult::WrongSubject,
            "continue advanced or replaced an attempt whose manifest was deleted",
            "continue did not refuse the missing manifest",
            &attempt_id,
        );
    }
    row!(
        "control_missing_artifact",
        "control: artifact producer",
        "ripr status --json",
        true,
        true,
        RowResult::AdvancedExpectedState,
        "status named the missing attempt.json as corrupt_or_unavailable with no fabricated state; continue refused without creating an attempt",
        "missing manifest named; no state fabricated; continue refuses",
        "manifest named, continue refused, attempt set unchanged",
        &attempt_id,
        &root_arg,
    )
}

/// Slice 6, discriminator 12 (wrong root): selecting an attempt under a
/// different root must not resolve the attempt recorded under the real
/// root, and the read must not create attempt state under the wrong root.
pub fn control_attempt_wrong_root(fixture: &BoundaryFixture, decoy: &BoundaryFixture) -> RowReport {
    let root_arg = fixture.root_arg();
    let decoy_arg = decoy.root_arg();
    let fail = |result: RowResult, reason: &str, observed: &str, action: &str| {
        row!(
            "control_attempt_wrong_root",
            "control: attempt wrong root",
            "ripr status --json",
            true,
            true,
            result,
            reason,
            "attempt unresolved under the wrong root; real root still resolves",
            observed,
            action,
            &root_arg,
        )
    };
    let repair = match run_ripr(&fixture.root, &["repair", "--root", &root_arg]) {
        Ok(output) => output,
        Err(error) => return fail(RowResult::InstrumentFailure, &error, "spawn failed", ""),
    };
    let ids = attempt_ids(&fixture.root);
    if !repair.status.success() || ids.len() != 1 {
        return fail(
            RowResult::InstrumentFailure,
            "repair did not create exactly one attempt for the wrong-root control",
            "attempt setup failed",
            "",
        );
    }
    let attempt_id = ids[0].clone();
    let wrong = match run_ripr(
        &decoy.root,
        &[
            "status",
            "--root",
            &decoy_arg,
            "--attempt",
            &attempt_id,
            "--json",
        ],
    ) {
        Ok(output) => output,
        Err(error) => {
            return fail(
                RowResult::InstrumentFailure,
                &error,
                "wrong-root status failed",
                &attempt_id,
            );
        }
    };
    if !wrong.status.success() {
        return fail(
            RowResult::CommandRefused,
            &String::from_utf8_lossy(&wrong.stderr),
            "attempt refused under the wrong root",
            &attempt_id,
        );
    }
    let wrong_json = match parse_json_output(&wrong) {
        Ok(value) => value,
        Err(reason) => {
            return fail(
                RowResult::InstrumentFailure,
                &reason,
                "wrong-root status invalid",
                &attempt_id,
            );
        }
    };
    let attempt = &wrong_json["attempt"];
    if !attempt["state"].is_null() || !attempt["seam_id"].is_null() {
        return fail(
            RowResult::WrongSubject,
            "the attempt resolved under a root that does not record it",
            "attempt leaked across roots",
            &attempt_id,
        );
    }
    if attempt["status_class"] != "corrupt_or_unavailable" {
        return fail(
            RowResult::WrongSubject,
            "wrong-root attempt was not reported corrupt_or_unavailable",
            "wrong-root attempt misclassified",
            &attempt_id,
        );
    }
    if !attempt_ids(&decoy.root).is_empty() {
        return fail(
            RowResult::WrongSubject,
            "read-only status created attempt state under the wrong root",
            "decoy store mutated",
            &attempt_id,
        );
    }
    let real = match run_ripr(
        &fixture.root,
        &[
            "status",
            "--root",
            &root_arg,
            "--attempt",
            &attempt_id,
            "--json",
        ],
    ) {
        Ok(output) => output,
        Err(error) => {
            return fail(
                RowResult::InstrumentFailure,
                &error,
                "real-root status failed",
                &attempt_id,
            );
        }
    };
    let real_json = match parse_json_output(&real) {
        Ok(value) => value,
        Err(reason) => {
            return fail(
                RowResult::InstrumentFailure,
                &reason,
                "real-root status invalid",
                &attempt_id,
            );
        }
    };
    if real_json["attempt"]["attempt_id"] != attempt_id || real_json["attempt"]["state"].is_null() {
        return fail(
            RowResult::InstrumentFailure,
            "the attempt no longer resolves under its recorded root",
            "real attempt unresolved",
            &attempt_id,
        );
    }
    row!(
        "control_attempt_wrong_root",
        "control: attempt wrong root",
        "ripr status --json",
        true,
        true,
        RowResult::AdvancedExpectedState,
        "attempt stayed corrupt_or_unavailable under the wrong root with no state created there; the recorded root still resolves it",
        "attempt unresolved under the wrong root; real root still resolves",
        "wrong root unvalidated, real root resolved",
        &attempt_id,
        &root_arg,
    )
}

/// Content-Length framed LSP driver for `ripr lsp --stdio` (#6307 slice 5).
struct LspSession {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    messages: std::sync::mpsc::Receiver<Value>,
    pending: std::collections::VecDeque<Value>,
    next_id: u64,
}

impl LspSession {
    fn spawn(fixture: &BoundaryFixture) -> Result<Self, String> {
        use std::io::Read;
        let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&fixture.root)
            .args(["lsp", "--stdio"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|error| format!("spawn ripr lsp: {error}"))?;
        let stdin = child.stdin.take().ok_or("lsp stdin missing")?;
        let mut stdout = child.stdout.take().ok_or("lsp stdout missing")?;
        let (sender, messages) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut buffer: Vec<u8> = Vec::new();
            let mut chunk = [0u8; 8192];
            loop {
                match stdout.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => buffer.extend_from_slice(&chunk[..read]),
                }
                while let Some(header_end) = find_subslice(&buffer, b"\r\n\r\n") {
                    let header = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
                    let Some(length) = header.lines().find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .and_then(|value| value.trim().parse::<usize>().ok())
                    }) else {
                        break;
                    };
                    let body_start = header_end + 4;
                    if buffer.len() < body_start + length {
                        break;
                    }
                    let body = buffer[body_start..body_start + length].to_vec();
                    buffer.drain(..body_start + length);
                    let Ok(value) = serde_json::from_slice::<Value>(&body) else {
                        continue;
                    };
                    if sender.send(value).is_err() {
                        return;
                    }
                }
            }
        });
        let mut session = Self {
            child,
            stdin,
            messages,
            pending: std::collections::VecDeque::new(),
            next_id: 0,
        };
        // A Unix root already starts with `/`; a fourth slash is not a valid
        // file URI, and the server then publishes nothing.
        let root_path = fixture.root.to_string_lossy().replace('\\', "/");
        let root_uri = format!("file:///{}", root_path.trim_start_matches('/'));
        let init = session.request(
            "initialize",
            serde_json::json!({
                "processId": null, "rootUri": root_uri,
                "initializationOptions": {
                    "baseRef": "HEAD", "checkMode": "instant", "diagnosticProfile": "full"
                },
                "capabilities": {
                    "textDocument": {"publishDiagnostics": {"relatedInformation": true}}
                },
                "workspaceFolders": [{ "uri": root_uri, "name": "fixture" }]
            }),
        )?;
        if init.get("error").is_some() {
            return Err(format!("lsp initialize failed: {init}"));
        }
        session.notify("initialized", serde_json::json!({}))?;
        // Initializing alone does not guarantee the server has run analysis;
        // its own refresh command is the advertised route that does.
        let refresh = session.request(
            "workspace/executeCommand",
            serde_json::json!({ "command": "ripr.refresh", "arguments": [] }),
        )?;
        if refresh.get("error").is_some() {
            return Err(format!("lsp refresh failed: {refresh}"));
        }
        Ok(session)
    }

    fn send(&mut self, value: &Value) -> Result<(), String> {
        use std::io::Write;
        let body = serde_json::to_vec(value).map_err(|error| error.to_string())?;
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        self.stdin
            .write_all(header.as_bytes())
            .and_then(|()| self.stdin.write_all(&body))
            .and_then(|()| self.stdin.flush())
            .map_err(|error| format!("lsp write: {error}"))
    }

    fn notify(&mut self, method: &str, params: Value) -> Result<(), String> {
        self.send(&serde_json::json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id;
        self.send(
            &serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
        )?;
        let deadline = std::time::Duration::from_secs(180);
        loop {
            let message = self
                .messages
                .recv_timeout(deadline)
                .map_err(|error| format!("lsp reply timeout for {method}: {error}"))?;
            if message.get("id") == Some(&serde_json::json!(id)) {
                return Ok(message);
            }
            // Notifications that arrive while a response is in flight (for
            // example diagnostics published by a refresh) belong to the
            // caller's stream, not to this request; retain them.
            self.pending.push_back(message);
        }
    }

    fn next_message(
        &mut self,
        deadline: std::time::Duration,
    ) -> Result<Value, std::sync::mpsc::RecvTimeoutError> {
        if let Some(message) = self.pending.pop_front() {
            return Ok(message);
        }
        self.messages.recv_timeout(deadline)
    }

    fn await_diagnostics(&mut self) -> Result<Vec<Value>, String> {
        let deadline = std::time::Duration::from_secs(180);
        let mut collected = Vec::new();
        loop {
            let message = self
                .next_message(deadline)
                .map_err(|error| format!("lsp diagnostics timeout: {error}"))?;
            if message.get("method") == Some(&serde_json::json!("textDocument/publishDiagnostics"))
                && let Some(diagnostics) = message
                    .pointer("/params/diagnostics")
                    .and_then(Value::as_array)
            {
                collected.extend(diagnostics.iter().cloned());
            }
            // Analysis first publishes delivery-limitation markers (pending,
            // withdrawn) with no finding identity; only a diagnostic that
            // carries a subject can satisfy this row.
            if collected.iter().any(|diagnostic| {
                let data = &diagnostic["data"];
                !data["finding_id"].is_null()
                    || !data["canonical_gap_id"].is_null()
                    || !data["diagnostic_id"].is_null()
            }) {
                return Ok(collected);
            }
        }
    }
}

impl Drop for LspSession {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// Slice 5: the LSP surface must project the same finding subject the CLI
/// check produced for the same fixture and diff source, as a diagnostic on
/// the changed file.
pub fn lsp_projection_parity(fixture: &BoundaryFixture) -> RowReport {
    let root_arg = fixture.root_arg();
    let fail = |result: RowResult, reason: &str, observed: &str, action: &str| {
        row!(
            "lsp_projection_parity",
            "projection parity (LSP)",
            "ripr lsp --stdio",
            true,
            true,
            result,
            reason,
            "same finding subject via LSP diagnostic",
            observed,
            action,
            &root_arg,
        )
    };
    let check = match run_ripr(
        &fixture.root,
        &["check", "--root", &root_arg, "--worktree", "--json"],
    ) {
        Ok(output) => output,
        Err(error) => return fail(RowResult::InstrumentFailure, &error, "spawn failed", ""),
    };
    let report = match parse_json_output(&check) {
        Ok(value) => value,
        Err(reason) => return fail(RowResult::InstrumentFailure, &reason, "invalid json", ""),
    };
    let finding = report["findings"]
        .as_array()
        .and_then(|findings| findings.first())
        .cloned()
        .unwrap_or(Value::Null);
    let cli_id = finding["canonical_gap"]["id"]
        .as_str()
        .or_else(|| finding["id"].as_str())
        .unwrap_or_default()
        .to_string();
    let cli_probe = finding["id"].as_str().unwrap_or_default().to_string();
    if cli_id.is_empty() {
        return fail(
            RowResult::InstrumentFailure,
            "check produced no finding to project through LSP",
            "no cli finding",
            "",
        );
    }
    let mut session = match LspSession::spawn(fixture) {
        Ok(session) => session,
        Err(error) => {
            return fail(
                RowResult::InstrumentFailure,
                &error,
                "lsp spawn failed",
                &cli_id,
            );
        }
    };
    let diagnostics = match session.await_diagnostics() {
        Ok(diagnostics) => diagnostics,
        Err(error) => {
            return fail(
                RowResult::InstrumentFailure,
                &error,
                "no diagnostics",
                &cli_id,
            );
        }
    };
    let matched = diagnostics.iter().any(|diagnostic| {
        let data = &diagnostic["data"];
        data["finding_id"] == cli_probe
            || data["finding_id"] == cli_id
            || data["canonical_gap_id"] == cli_id
            || data["diagnostic_id"] == cli_id
    });
    if !matched {
        return fail(
            RowResult::WrongSubject,
            "lsp diagnostics did not carry the check finding subject",
            "different subject via LSP",
            &cli_id,
        );
    }
    row!(
        "lsp_projection_parity",
        "projection parity (LSP)",
        "ripr lsp --stdio",
        true,
        true,
        RowResult::AdvancedExpectedState,
        "lsp published a diagnostic carrying the check finding subject",
        "same finding subject via LSP diagnostic",
        "diagnostic matched the check finding id",
        &cli_id,
        &root_arg,
    )
}

/// Minimal JSON-RPC driver for `ripr mcp --stdio` (#6307 slice 2). One
/// request is in flight at a time; replies are matched by `id`.
struct McpSession {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    lines: std::sync::mpsc::Receiver<String>,
}

impl McpSession {
    fn spawn(fixture: &BoundaryFixture) -> Result<Self, String> {
        use std::io::{BufRead, BufReader};
        let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&fixture.root)
            .args(["mcp", "--stdio", "--root", &fixture.root_arg()])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|error| format!("spawn ripr mcp: {error}"))?;
        let stdin = child.stdin.take().ok_or("mcp stdin missing")?;
        let stdout = child.stdout.take().ok_or("mcp stdout missing")?;
        let (sender, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        let mut session = Self {
            child,
            stdin,
            lines,
        };
        let init = session.call(
            "init",
            "initialize",
            serde_json::json!({
                "protocolVersion": "2025-11-25", "capabilities": {},
                "clientInfo": { "name": "ripr-conformance", "version": "1" }
            }),
        )?;
        if init.get("error").is_some() {
            return Err(format!("mcp initialize failed: {init}"));
        }
        session.notify("notifications/initialized")?;
        Ok(session)
    }

    fn send(&mut self, value: &Value) -> Result<(), String> {
        use std::io::Write;
        let mut bytes = serde_json::to_vec(value).map_err(|error| error.to_string())?;
        bytes.push(b'\n');
        self.stdin
            .write_all(&bytes)
            .map_err(|error| format!("mcp write: {error}"))
    }

    fn notify(&mut self, method: &str) -> Result<(), String> {
        self.send(&serde_json::json!({"jsonrpc": "2.0", "method": method}))
    }

    fn call(&mut self, id: &str, method: &str, params: Value) -> Result<Value, String> {
        self.send(&serde_json::json!({
            "jsonrpc": "2.0", "id": id, "method": method, "params": params
        }))?;
        let deadline = std::time::Duration::from_secs(180);
        loop {
            let line = self
                .lines
                .recv_timeout(deadline)
                .map_err(|error| format!("mcp reply timeout for {id}: {error}"))?;
            let value: Value =
                serde_json::from_str(&line).map_err(|error| format!("mcp json: {error}"))?;
            if value.get("id") == Some(&serde_json::json!(id)) {
                return Ok(value);
            }
        }
    }

    fn call_tool(&mut self, id: &str, name: &str, arguments: Value) -> Result<Value, String> {
        let reply = self.call(
            id,
            "tools/call",
            serde_json::json!({ "name": name, "arguments": arguments }),
        )?;
        if reply.get("error").is_some() {
            return Err(format!("{name} protocol error: {reply}"));
        }
        reply
            .pointer("/result/structuredContent")
            .cloned()
            .ok_or_else(|| format!("{name} omitted structuredContent: {reply}"))
    }
}

impl Drop for McpSession {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Slice 2: the MCP surface must project the same finding subject the CLI
/// check produced for the same fixture and diff source.
pub fn mcp_projection_parity(fixture: &BoundaryFixture) -> RowReport {
    let root_arg = fixture.root_arg();
    let fail = |result: RowResult, reason: &str, observed: &str, action: &str| {
        row!(
            "mcp_projection_parity",
            "projection parity (MCP)",
            "ripr mcp --stdio",
            true,
            true,
            result,
            reason,
            "same finding subject via MCP",
            observed,
            action,
            &root_arg,
        )
    };
    let check = match run_ripr(
        &fixture.root,
        &["check", "--root", &root_arg, "--worktree", "--json"],
    ) {
        Ok(output) => output,
        Err(error) => return fail(RowResult::InstrumentFailure, &error, "spawn failed", ""),
    };
    let report = match parse_json_output(&check) {
        Ok(value) => value,
        Err(reason) => return fail(RowResult::InstrumentFailure, &reason, "invalid json", ""),
    };
    // The MCP list projects a finding under its canonical gap id when the
    // producer assigned one, else the finding id (`canonical_id_of`), so
    // parity accepts either spelling of the same subject.
    let cli_id = report["findings"]
        .as_array()
        .and_then(|findings| findings.first())
        .and_then(|finding| {
            finding["canonical_gap"]["id"]
                .as_str()
                .or_else(|| finding["id"].as_str())
        })
        .unwrap_or_default()
        .to_string();
    if cli_id.is_empty() {
        // Parity cannot be established without a CLI subject; the fixture
        // setup failed to produce one, so the row must not pass.
        return fail(
            RowResult::InstrumentFailure,
            "check produced no finding to project through MCP",
            "no cli finding",
            "",
        );
    }
    let mut session = match McpSession::spawn(fixture) {
        Ok(session) => session,
        Err(error) => {
            return fail(
                RowResult::InstrumentFailure,
                &error,
                "mcp spawn failed",
                &cli_id,
            );
        }
    };
    let refresh = match session.call_tool(
        "refresh",
        "ripr_refresh",
        serde_json::json!({ "source": "worktree" }),
    ) {
        Ok(value) => value,
        Err(error) => {
            return fail(
                RowResult::InstrumentFailure,
                &error,
                "refresh failed",
                &cli_id,
            );
        }
    };
    if refresh.pointer("/snapshot/analysis_status") == Some(&serde_json::json!("not_analyzed"))
        || refresh
            .pointer("/snapshot/total_items")
            .and_then(Value::as_u64)
            .is_none_or(|total| total == 0)
    {
        // The CLI subject exists, so an MCP surface that analyzed nothing
        // has failed parity; it must not pass as a limitation.
        return fail(
            RowResult::WrongSubject,
            "mcp refresh analyzed nothing on the worktree source",
            "not_analyzed or zero items",
            &cli_id,
        );
    }
    let listed = match session.call_tool("list", "ripr_list_gaps", serde_json::json!({})) {
        Ok(value) => value,
        Err(error) => return fail(RowResult::InstrumentFailure, &error, "list failed", &cli_id),
    };
    let matched = listed["items"].as_array().is_some_and(|items| {
        items.iter().any(|item| {
            item["canonical_id"].as_str() == Some(cli_id.as_str())
                || item["id"].as_str() == Some(cli_id.as_str())
        })
    });
    if !matched {
        return fail(
            RowResult::WrongSubject,
            "mcp gap list did not carry the check finding id",
            "different subject via MCP",
            &cli_id,
        );
    }
    row!(
        "mcp_projection_parity",
        "projection parity (MCP)",
        "ripr mcp --stdio",
        true,
        true,
        RowResult::AdvancedExpectedState,
        "mcp refresh and gap list projected the check finding subject",
        "same finding subject via MCP",
        "gap listed via MCP with the check finding id",
        &cli_id,
        &root_arg,
    )
}

/// Slice 7, discriminator 7 (shell): a root carrying U+201C, which PowerShell
/// reads as a double quote, has no honest PowerShell rendering of the printed
/// inspect route. The human surface must print the typed unavailable
/// disclosure after the route instead of a copyable PowerShell form, while
/// the primary printed route itself still follows to the same finding.
pub fn shell_powershell_unavailable(fixture: &BoundaryFixture) -> RowReport {
    let root_arg = fixture.root_arg();
    let fail = |result: RowResult, reason: &str, observed: &str, action: &str| {
        row!(
            "shell_powershell_unavailable",
            "shell rendering (PowerShell unavailable)",
            "ripr check (human)",
            true,
            true,
            result,
            reason,
            "typed unavailable disclosure; primary form still follows",
            observed,
            action,
            &root_arg,
        )
    };
    if !root_arg.contains('\u{201c}') {
        return fail(
            RowResult::InstrumentFailure,
            "fixture root carries no U+201C, so the shell row would be vacuous",
            "fixture root lacks the smart-quote trigger",
            "",
        );
    }
    let human = match run_ripr(&fixture.root, &["check", "--root", &root_arg, "--worktree"]) {
        Ok(output) => output,
        Err(error) => return fail(RowResult::InstrumentFailure, &error, "spawn failed", ""),
    };
    if !human.status.success() {
        return fail(
            RowResult::CommandRefused,
            &String::from_utf8_lossy(&human.stderr),
            "human check refused",
            "",
        );
    }
    let stdout = String::from_utf8_lossy(&human.stdout);
    let lines: Vec<&str> = stdout.lines().map(str::trim).collect();
    let Some(explain_at) = lines
        .iter()
        .position(|line| line.starts_with("ripr explain "))
    else {
        return fail(
            RowResult::InstrumentFailure,
            "human check printed no explain route on the boundary fixture",
            "no explain route",
            "",
        );
    };
    let explain_line = lines[explain_at];
    match lines.get(explain_at + 1) {
        Some(line)
            if *line
                == "(PowerShell) PowerShell form unavailable for unsupported or compound commands" =>
        {
            // The typed limitation is present; keep going to prove the
            // primary form is still followable.
        }
        Some(line) if line.starts_with("(PowerShell)") => {
            return fail(
                RowResult::UnavailableRendering,
                "a copyable PowerShell form was emitted for a root PowerShell cannot quote",
                "bogus PowerShell form emitted",
                explain_line,
            );
        }
        _ => {
            return fail(
                RowResult::UnavailableRendering,
                "no typed PowerShell unavailable disclosure followed the printed route",
                "silent shell rendering",
                explain_line,
            );
        }
    }
    let check = match run_ripr(
        &fixture.root,
        &["check", "--root", &root_arg, "--worktree", "--json"],
    ) {
        Ok(output) => output,
        Err(error) => {
            return fail(
                RowResult::InstrumentFailure,
                &error,
                "json spawn failed",
                "",
            );
        }
    };
    let report = match parse_json_output(&check) {
        Ok(value) => value,
        Err(reason) => return fail(RowResult::InstrumentFailure, &reason, "invalid json", ""),
    };
    let finding_id = report["findings"]
        .as_array()
        .and_then(|findings| findings.first())
        .and_then(|finding| finding["id"].as_str())
        .unwrap_or_default();
    if finding_id.is_empty() {
        return fail(
            RowResult::InstrumentFailure,
            "check produced no finding behind the printed route",
            "no finding id",
            explain_line,
        );
    }
    let explained = match follow_printed_from_foreign(fixture, explain_line) {
        Ok(output) => output,
        Err(error) => {
            return fail(
                RowResult::InstrumentFailure,
                &error,
                "follow failed",
                explain_line,
            );
        }
    };
    if !explained.status.success()
        || !String::from_utf8_lossy(&explained.stdout).contains(&format!("id: {finding_id}"))
    {
        return fail(
            RowResult::WrongSubject,
            "the primary printed route did not reopen the check finding",
            "primary form broken",
            explain_line,
        );
    }
    row!(
        "shell_powershell_unavailable",
        "shell rendering (PowerShell unavailable)",
        "ripr check (human)",
        true,
        true,
        RowResult::HonestLimitation,
        "PowerShell form typed unavailable for the smart-quote root; the primary printed route still reopened the finding",
        "typed unavailable disclosure; primary form still follows",
        "disclosure printed and primary route followed",
        explain_line,
        &root_arg,
    )
}
