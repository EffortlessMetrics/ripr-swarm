#![cfg(not(ripr_lib_test_skip = "domain"))]
use super::*;
use ripr_contract::domain::CommandId;
use ripr_contract::domain::command_spec::{
    CancellationPolicy, CommandAuthorityBoundary, CommandCostClass, EnvironmentPolicy,
    ExpectedResultParser, NetworkPolicy, StdinPolicy,
};

fn fixture_command_id(value: &str) -> CommandId {
    CommandId::parse(value).unwrap_or_else(|_| CommandId::from_stored(value.to_string()))
}

fn test_spec() -> CommandSpec {
    CommandSpec {
        schema_version: CommandSpec::SCHEMA_VERSION.to_string(),
        command_id: fixture_command_id("ripr:agent:packet"),
        role: CommandRole::Inspection,
        execution_mode: CommandExecutionMode::Direct,
        program: "ripr".to_string(),
        args: vec!["agent".to_string(), "packet".to_string()],
        cwd: ".".to_string(),
        env_set: Vec::new(),
        env_passthrough: Vec::new(),
        environment_policy: EnvironmentPolicy::Inherited,
        stdin: StdinPolicy::Null,
        timeout_ms: 60_000,
        cancellation: CancellationPolicy::Allowed,
        network_policy: NetworkPolicy::Forbidden,
        expected_result_parser: ExpectedResultParser::DeclaredJson,
        expected_exit_codes: vec![0],
        expected_writes: Vec::new(),
        cost_class: CommandCostClass::Check,
        platforms: vec![
            CommandPlatform::Linux,
            CommandPlatform::Macos,
            CommandPlatform::Windows,
        ],
        display: "ripr agent packet --seam-id seam:demo --json".to_string(),
        authority_boundary: CommandAuthorityBoundary::InspectionRouteOnly,
    }
}

fn fresh_currentness() -> NextActionCurrentness {
    NextActionCurrentness {
        head_expected: Some("head1".to_string()),
        head_observed: Some("head1".to_string()),
        config_expected: None,
        config_observed: None,
    }
}

fn base_input() -> NextActionInput<'static> {
    NextActionInput {
        producer: NextActionProducer::RepairCard,
        root: "/repo".to_string(),
        diff_source: NextActionDiffSource::Committed {
            base: Some("base1".to_string()),
            head: Some("head1".to_string()),
        },
        item_id: "seam:demo".to_string(),
        check_item: None,
        card_item: Some("seam:demo".to_string()),
        item_candidates: Vec::new(),
        item_candidate_labels: Vec::new(),
        attempts: Vec::new(),
        currentness: fresh_currentness(),
        offered_command: None,
        route_admitted: true,
        route_refusal: None,
        missing_input: None,
        platform: Some(CommandPlatform::Linux),
        limitation: None,
        limitation_route: None,
        detail_route: "ripr agent packet --seam-id seam:demo --json".to_string(),
        transition_from: "fix_site_ready".to_string(),
        transition_to: Some("packet_inspected".to_string()),
        restart_route: "ripr check --root .".to_string(),
        check_case: None,
        check_repair_route: None,
        check_scope_route: None,
        doctor_recovery: None,
        pilot_delegation: None,
        alternatives: Vec::new(),
        limitations: Vec::new(),
    }
}

fn attempt_view(id: &str) -> NextActionAttemptView {
    NextActionAttemptView {
        id: id.to_string(),
        terminal: false,
        awaits_edit: false,
        restart_recommended: false,
        restart_route: String::new(),
        receipt_ref: None,
    }
}

fn test_subject() -> NextActionSubject {
    NextActionSubject {
        root: "/repo".to_string(),
        diff_source: NextActionDiffSource::Committed {
            base: Some("base1".to_string()),
            head: Some("head1".to_string()),
        },
        item: Some("seam:demo".to_string()),
    }
}

fn test_command_ref() -> NextActionCommandRef {
    NextActionCommandRef {
        command_id: fixture_command_id("ripr:agent:packet"),
        role: CommandRole::Inspection,
        display: "ripr agent packet --seam-id seam:demo --json".to_string(),
    }
}

fn test_transition() -> NextActionTransition {
    NextActionTransition {
        from_state: "fix_site_ready".to_string(),
        to_state: "packet_inspected".to_string(),
    }
}

fn stop_kind(action: &CanonicalNextActionV1) -> &'static str {
    action.stop().map(NextActionStop::kind).unwrap_or("none")
}

#[test]
fn run_command_requires_command_and_forbids_stop() -> Result<(), String> {
    let minted = CanonicalNextActionV1::new(
        NextActionProducer::RepairCard,
        test_subject(),
        fresh_currentness(),
        NextActionClass::RunCommand,
        Some(test_command_ref()),
        None,
        Some(test_transition()),
        Vec::new(),
        Vec::new(),
    );
    let Ok(minted) = minted else {
        return Err("run-command mint with a command must succeed".to_string());
    };
    assert!(minted.is_executable());

    let missing_command = CanonicalNextActionV1::new(
        NextActionProducer::RepairCard,
        test_subject(),
        fresh_currentness(),
        NextActionClass::RunCommand,
        None,
        None,
        Some(test_transition()),
        Vec::new(),
        Vec::new(),
    );
    let Err(_) = missing_command else {
        return Err("run-command mint without a command must fail".to_string());
    };

    let with_stop = CanonicalNextActionV1::new(
        NextActionProducer::RepairCard,
        test_subject(),
        fresh_currentness(),
        NextActionClass::RunCommand,
        Some(test_command_ref()),
        Some(NextActionStop::InspectTarget {
            detail_route: "route".to_string(),
        }),
        Some(test_transition()),
        Vec::new(),
        Vec::new(),
    );
    let Err(_) = with_stop else {
        return Err("run-command mint with a stop must fail".to_string());
    };
    Ok(())
}

#[test]
fn non_executable_classes_require_stop_and_forbid_command() -> Result<(), String> {
    let classes = [
        NextActionClass::InspectDetails,
        NextActionClass::ChooseItem,
        NextActionClass::ChooseAttempt,
        NextActionClass::SatisfyPrerequisite,
        NextActionClass::RetryCurrentSubject,
        NextActionClass::TerminalNoAction,
        NextActionClass::UnsupportedOrLimited,
    ];
    for class in classes {
        let mut subject = test_subject();
        if matches!(
            class,
            NextActionClass::ChooseItem | NextActionClass::ChooseAttempt
        ) {
            subject.item = None;
        }
        let transition = class.requires_transition().then(|| NextActionTransition {
            from_state: "from".to_string(),
            to_state: "to".to_string(),
        });
        let stop = NextActionStop::InspectTarget {
            detail_route: "route".to_string(),
        };
        let minted = CanonicalNextActionV1::new(
            NextActionProducer::RepairCard,
            subject.clone(),
            fresh_currentness(),
            class,
            None,
            Some(stop),
            transition.clone(),
            Vec::new(),
            Vec::new(),
        );
        let Ok(minted) = minted else {
            return Err(format!(
                "class {} mint with a stop must succeed",
                class.as_str()
            ));
        };
        assert!(!minted.is_executable(), "class {}", class.as_str());

        let missing_stop = CanonicalNextActionV1::new(
            NextActionProducer::RepairCard,
            subject.clone(),
            fresh_currentness(),
            class,
            None,
            None,
            transition,
            Vec::new(),
            Vec::new(),
        );
        let Err(_) = missing_stop else {
            return Err(format!(
                "class {} mint without a stop must fail",
                class.as_str()
            ));
        };

        let with_command = CanonicalNextActionV1::new(
            NextActionProducer::RepairCard,
            subject,
            fresh_currentness(),
            class,
            Some(test_command_ref()),
            Some(NextActionStop::InspectTarget {
                detail_route: "route".to_string(),
            }),
            None,
            Vec::new(),
            Vec::new(),
        );
        let Err(_) = with_command else {
            return Err(format!(
                "class {} mint with a command must fail",
                class.as_str()
            ));
        };
    }
    Ok(())
}

#[test]
fn transition_required_exactly_when_class_moves_state() -> Result<(), String> {
    for class in [
        NextActionClass::RunCommand,
        NextActionClass::SatisfyPrerequisite,
        NextActionClass::RetryCurrentSubject,
    ] {
        assert!(class.requires_transition(), "{}", class.as_str());
    }
    for class in [
        NextActionClass::InspectDetails,
        NextActionClass::ChooseItem,
        NextActionClass::ChooseAttempt,
        NextActionClass::TerminalNoAction,
        NextActionClass::UnsupportedOrLimited,
    ] {
        assert!(!class.requires_transition(), "{}", class.as_str());
    }
    // A terminal action naming a transition is a stronger claim than the
    // class allows.
    let terminal = CanonicalNextActionV1::new(
        NextActionProducer::RepairAttemptStatus,
        test_subject(),
        fresh_currentness(),
        NextActionClass::TerminalNoAction,
        None,
        Some(NextActionStop::TerminalComplete {
            receipt_ref: "receipt".to_string(),
        }),
        Some(test_transition()),
        Vec::new(),
        Vec::new(),
    );
    let Err(_) = terminal else {
        return Err("terminal mint with a transition must fail".to_string());
    };
    Ok(())
}

#[test]
fn alternatives_bounded_and_nonempty() -> Result<(), String> {
    let full: Vec<NextActionAlternative> = (0..MAX_NEXT_ACTION_ALTERNATIVES)
        .map(|index| NextActionAlternative {
            label: format!("label-{index}"),
            route: format!("route-{index}"),
        })
        .collect();
    let minted = CanonicalNextActionV1::new(
        NextActionProducer::RepairCard,
        test_subject(),
        fresh_currentness(),
        NextActionClass::InspectDetails,
        None,
        Some(NextActionStop::InspectTarget {
            detail_route: "route".to_string(),
        }),
        None,
        full,
        Vec::new(),
    );
    let Ok(_) = minted else {
        return Err("full-capacity alternatives mint must succeed".to_string());
    };

    let mut overflowing: Vec<NextActionAlternative> = (0..=MAX_NEXT_ACTION_ALTERNATIVES)
        .map(|index| NextActionAlternative {
            label: format!("label-{index}"),
            route: format!("route-{index}"),
        })
        .collect();
    overflowing.push(NextActionAlternative {
        label: "extra".to_string(),
        route: "extra".to_string(),
    });
    let refused = CanonicalNextActionV1::new(
        NextActionProducer::RepairCard,
        test_subject(),
        fresh_currentness(),
        NextActionClass::InspectDetails,
        None,
        Some(NextActionStop::InspectTarget {
            detail_route: "route".to_string(),
        }),
        None,
        overflowing,
        Vec::new(),
    );
    let Err(_) = refused else {
        return Err("overflowing alternatives mint must fail".to_string());
    };

    let blank = CanonicalNextActionV1::new(
        NextActionProducer::RepairCard,
        test_subject(),
        fresh_currentness(),
        NextActionClass::InspectDetails,
        None,
        Some(NextActionStop::InspectTarget {
            detail_route: "route".to_string(),
        }),
        None,
        vec![NextActionAlternative {
            label: "  ".to_string(),
            route: "route".to_string(),
        }],
        Vec::new(),
    );
    let Err(_) = blank else {
        return Err("blank-label alternatives mint must fail".to_string());
    };
    Ok(())
}

#[test]
fn control_1_disagreement_refuses_rather_than_choosing() -> Result<(), String> {
    let spec = test_spec();
    let mut input = base_input();
    input.offered_command = Some(&spec);
    input.check_item = Some("finding:top".to_string());
    input.card_item = Some("seam:other".to_string());
    let action = select_canonical_next_action(&input)
        .map_err(|error| format!("refusal is a valid result: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::ChooseItem);
    assert!(!action.is_executable());
    assert!(action.command().is_none());
    assert_eq!(stop_kind(&action), "resolve_disagreement");
    assert!(action.subject().item.is_none());
    match action.stop() {
        Some(NextActionStop::ResolveDisagreement {
            check_item,
            card_item,
        }) => {
            assert_eq!(check_item, "finding:top");
            assert_eq!(card_item, "seam:other");
        }
        other => return Err(format!("expected disagreement stop, got {other:?}")),
    }
    Ok(())
}

#[test]
fn control_1_agreement_proceeds_to_the_offered_command() -> Result<(), String> {
    let spec = test_spec();
    let mut input = base_input();
    input.offered_command = Some(&spec);
    input.check_item = Some("seam:demo".to_string());
    input.card_item = Some("seam:demo".to_string());
    let action = select_canonical_next_action(&input)
        .map_err(|error| format!("agreed selection runs: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::RunCommand);
    assert_eq!(
        action.command().map(|command| command.command_id.as_str()),
        Some("ripr:agent:packet")
    );
    assert_eq!(action.subject().item.as_deref(), Some("seam:demo"));
    Ok(())
}

#[test]
fn control_2_refused_route_cannot_be_the_primary_action() -> Result<(), String> {
    let spec = test_spec();
    let mut input = base_input();
    input.offered_command = Some(&spec);
    input.route_admitted = false;
    input.route_refusal = Some("edit cage forbids the production file".to_string());
    let action = select_canonical_next_action(&input)
        .map_err(|error| format!("refusal is typed: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::SatisfyPrerequisite);
    assert!(!action.is_executable());
    assert!(action.command().is_none());
    match action.stop() {
        Some(NextActionStop::RouteRefused { command_id, reason }) => {
            assert_eq!(command_id.as_str(), "ripr:agent:packet");
            assert_eq!(reason, "edit cage forbids the production file");
        }
        other => return Err(format!("expected route-refused stop, got {other:?}")),
    }
    assert_eq!(
        action
            .expected_transition()
            .map(|transition| transition.to_state.as_str()),
        Some(TRANSITION_ROUTE_ADMITTED)
    );
    Ok(())
}

#[test]
fn control_2_admitted_route_runs() -> Result<(), String> {
    let spec = test_spec();
    let mut input = base_input();
    input.offered_command = Some(&spec);
    input.route_admitted = true;
    let action = select_canonical_next_action(&input)
        .map_err(|error| format!("admitted route runs: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::RunCommand);
    Ok(())
}

#[test]
fn control_3_diff_source_mode_preserved_verbatim() -> Result<(), String> {
    let spec = test_spec();
    for diff_source in [
        NextActionDiffSource::WorkingTree {
            head: Some("dirty-head".to_string()),
        },
        NextActionDiffSource::Committed {
            base: Some("base9".to_string()),
            head: Some("head9".to_string()),
        },
        NextActionDiffSource::Committed {
            base: None,
            head: None,
        },
    ] {
        let mut input = base_input();
        input.offered_command = Some(&spec);
        input.diff_source = diff_source.clone();
        let action = select_canonical_next_action(&input)
            .map_err(|error| format!("mode preserved: {error}"))?;
        assert_eq!(action.subject().diff_source, diff_source);
        assert_eq!(
            action.subject().diff_source.mode_label(),
            diff_source.mode_label()
        );
    }
    Ok(())
}

#[test]
fn control_4_root_bound_verbatim_never_from_cwd() -> Result<(), String> {
    let spec = test_spec();
    let mut input = base_input();
    input.offered_command = Some(&spec);
    // A foreign-looking root and a decoy item from elsewhere: the
    // selector binds exactly what the producer bound.
    input.root = "/decoy/checkout".to_string();
    input.item_id = "seam:elsewhere".to_string();
    input.card_item = Some("seam:elsewhere".to_string());
    let action = select_canonical_next_action(&input)
        .map_err(|error| format!("foreign root binds: {error}"))?;
    assert_eq!(action.subject().root, "/decoy/checkout");
    assert_eq!(action.subject().item.as_deref(), Some("seam:elsewhere"));

    let mut blank = base_input();
    blank.root = "   ".to_string();
    let Err(_) = select_canonical_next_action(&blank) else {
        return Err("blank-root selection must fail".to_string());
    };
    Ok(())
}

#[test]
fn control_5_stale_head_invalidates_and_names_restart() -> Result<(), String> {
    let spec = test_spec();
    let mut input = base_input();
    input.offered_command = Some(&spec);
    input.currentness.head_observed = Some("moved-head".to_string());
    let action =
        select_canonical_next_action(&input).map_err(|error| format!("stale is typed: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::RetryCurrentSubject);
    assert!(!action.is_executable());
    match action.stop() {
        Some(NextActionStop::RefreshCurrentness {
            observed,
            expected,
            restart_route,
        }) => {
            assert_eq!(observed, "moved-head");
            assert_eq!(expected, "head1");
            assert_eq!(restart_route, "ripr check --root .");
        }
        other => return Err(format!("expected refresh stop, got {other:?}")),
    }
    // The stale subject and the divergence survive on the DTO.
    assert_eq!(
        action.currentness().head_observed.as_deref(),
        Some("moved-head")
    );
    assert_eq!(
        action
            .expected_transition()
            .map(|transition| transition.to_state.as_str()),
        Some(TRANSITION_EVIDENCE_CURRENT)
    );

    // Without an offered command the early gate still names the retry:
    // staleness never degrades into a plain inspect.
    let mut unoffered = base_input();
    unoffered.currentness.head_observed = Some("moved-head".to_string());
    let action = select_canonical_next_action(&unoffered)
        .map_err(|error| format!("stale is typed: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::RetryCurrentSubject);
    assert_eq!(stop_kind(&action), "refresh_currentness");
    Ok(())
}

#[test]
fn control_5_config_mismatch_invalidates() -> Result<(), String> {
    let spec = test_spec();
    let mut input = base_input();
    input.offered_command = Some(&spec);
    input.currentness.config_expected = Some("config-a".to_string());
    input.currentness.config_observed = Some("config-b".to_string());
    let action = select_canonical_next_action(&input)
        .map_err(|error| format!("config drift is typed: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::RetryCurrentSubject);
    assert_eq!(stop_kind(&action), "refresh_config");
    match action.stop() {
        Some(NextActionStop::RefreshConfig { restart_route, .. }) => {
            assert_eq!(restart_route, "ripr check --root .");
        }
        other => return Err(format!("expected config refresh stop, got {other:?}")),
    }
    Ok(())
}

#[test]
fn control_5_fresh_currentness_proceeds() -> Result<(), String> {
    let spec = test_spec();
    let mut input = base_input();
    input.offered_command = Some(&spec);
    input.currentness.config_expected = Some("config-a".to_string());
    input.currentness.config_observed = Some("config-a".to_string());
    let action =
        select_canonical_next_action(&input).map_err(|error| format!("fresh runs: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::RunCommand);
    Ok(())
}

#[test]
fn control_6_zero_attempts_starts_or_inspects() -> Result<(), String> {
    let spec = test_spec();
    let mut running = base_input();
    running.producer = NextActionProducer::RepairAttemptStatus;
    running.offered_command = Some(&spec);
    running.transition_from = "no_attempt".to_string();
    let action =
        select_canonical_next_action(&running).map_err(|error| format!("start runs: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::RunCommand);

    let mut inspecting = base_input();
    inspecting.producer = NextActionProducer::RepairAttemptStatus;
    inspecting.transition_from = "no_attempt".to_string();
    let action = select_canonical_next_action(&inspecting)
        .map_err(|error| format!("start inspects: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::InspectDetails);
    assert_eq!(stop_kind(&action), "inspect_target");
    Ok(())
}

#[test]
fn control_6_several_attempts_force_choose_attempt() -> Result<(), String> {
    let mut input = base_input();
    input.producer = NextActionProducer::RepairAttemptStatus;
    input.attempts = vec![
        attempt_view("repair-attempt-01"),
        attempt_view("repair-attempt-02"),
    ];
    input.item_id = String::new();
    let action = select_canonical_next_action(&input)
        .map_err(|error| format!("ambiguity is typed: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::ChooseAttempt);
    assert!(action.subject().item.is_none());
    match action.stop() {
        Some(NextActionStop::SelectAttempt { candidates, total }) => {
            assert_eq!(
                candidates,
                &vec![
                    "repair-attempt-01".to_string(),
                    "repair-attempt-02".to_string()
                ]
            );
            assert_eq!(*total, 2);
        }
        other => return Err(format!("expected select-attempt stop, got {other:?}")),
    }
    Ok(())
}

#[test]
fn control_6_candidate_names_truncate_with_explicit_total() -> Result<(), String> {
    let mut input = base_input();
    input.attempts = (0..10)
        .map(|index| attempt_view(&format!("repair-attempt-{index:02}")))
        .collect();
    input.item_id = String::new();
    let action = select_canonical_next_action(&input)
        .map_err(|error| format!("ambiguity is typed: {error}"))?;
    match action.stop() {
        Some(NextActionStop::SelectAttempt { candidates, total }) => {
            assert_eq!(candidates.len(), MAX_NEXT_ACTION_STOP_CANDIDATES);
            assert_eq!(*total, 10);
        }
        other => return Err(format!("expected select-attempt stop, got {other:?}")),
    }
    Ok(())
}

#[test]
fn control_7_terminal_attempt_yields_no_continue_command() -> Result<(), String> {
    let mut input = base_input();
    input.producer = NextActionProducer::RepairAttemptStatus;
    let mut finished = attempt_view("repair-attempt-09");
    finished.terminal = true;
    finished.receipt_ref = Some("attempt.json#receipt".to_string());
    input.attempts = vec![finished];
    input.transition_from = "finished_current".to_string();
    let action = select_canonical_next_action(&input)
        .map_err(|error| format!("terminal is typed: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::TerminalNoAction);
    assert!(action.command().is_none());
    assert!(action.expected_transition().is_none());
    match action.stop() {
        Some(NextActionStop::TerminalComplete { receipt_ref }) => {
            assert_eq!(receipt_ref, "attempt.json#receipt");
        }
        other => return Err(format!("expected terminal stop, got {other:?}")),
    }
    assert_eq!(action.alternatives().len(), 1);
    assert_eq!(action.alternatives()[0].route, "attempt.json#receipt");
    Ok(())
}

#[test]
fn control_7_terminal_blocks_continue_specs_but_keeps_inspection() -> Result<(), String> {
    let mut verify_spec = test_spec();
    verify_spec.command_id = fixture_command_id("ripr:agent:verify");
    verify_spec.role = CommandRole::Verify;
    let mut blocked = base_input();
    blocked.producer = NextActionProducer::RepairAttemptStatus;
    let mut finished = attempt_view("repair-attempt-09");
    finished.terminal = true;
    blocked.attempts = vec![finished];
    blocked.offered_command = Some(&verify_spec);
    blocked.transition_from = "finished_current".to_string();
    let action = select_canonical_next_action(&blocked)
        .map_err(|error| format!("terminal blocks continue: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::TerminalNoAction);
    assert!(action.command().is_none());

    let inspect_spec = test_spec();
    let mut reading = base_input();
    reading.producer = NextActionProducer::RepairAttemptStatus;
    let mut finished = attempt_view("repair-attempt-09");
    finished.terminal = true;
    reading.attempts = vec![finished];
    reading.offered_command = Some(&inspect_spec);
    reading.transition_from = "finished_current".to_string();
    let action = select_canonical_next_action(&reading)
        .map_err(|error| format!("inspection reads results: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::RunCommand);
    Ok(())
}

#[test]
fn control_8_missing_platform_rendering_stays_unavailable() -> Result<(), String> {
    let mut spec = test_spec();
    spec.platforms = vec![CommandPlatform::Windows];
    let mut input = base_input();
    input.offered_command = Some(&spec);
    input.platform = Some(CommandPlatform::Linux);
    let action = select_canonical_next_action(&input)
        .map_err(|error| format!("platform gap is typed: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::UnsupportedOrLimited);
    assert!(action.command().is_none());
    match action.stop() {
        Some(NextActionStop::PlatformUnavailable {
            command_id,
            supported_platforms,
            alternative_route,
        }) => {
            assert_eq!(command_id.as_str(), "ripr:agent:packet");
            assert_eq!(supported_platforms, &vec![CommandPlatform::Windows]);
            assert_eq!(
                alternative_route,
                "ripr agent packet --seam-id seam:demo --json"
            );
        }
        other => return Err(format!("expected platform stop, got {other:?}")),
    }
    // The explicit alternative survives even though no command renders.
    assert_eq!(action.alternatives().len(), 1);
    Ok(())
}

#[test]
fn control_8_unknown_platform_fails_closed() -> Result<(), String> {
    let spec = test_spec();
    let mut input = base_input();
    input.offered_command = Some(&spec);
    input.platform = None;
    let action = select_canonical_next_action(&input)
        .map_err(|error| format!("unknown platform is typed: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::UnsupportedOrLimited);
    assert_eq!(stop_kind(&action), "platform_unavailable");
    assert!(action.command().is_none());
    Ok(())
}

#[test]
fn control_8_manual_steps_stay_qualified_prerequisites() -> Result<(), String> {
    let mut spec = test_spec();
    spec.execution_mode = CommandExecutionMode::Manual;
    spec.display = "open the packet and read the fix site".to_string();
    let mut input = base_input();
    input.offered_command = Some(&spec);
    let action = select_canonical_next_action(&input)
        .map_err(|error| format!("manual is typed: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::SatisfyPrerequisite);
    assert!(action.command().is_none());
    match action.stop() {
        Some(NextActionStop::ManualStep {
            command_id,
            instruction,
        }) => {
            assert_eq!(command_id.as_str(), "ripr:agent:packet");
            assert_eq!(instruction, "open the packet and read the fix site");
        }
        other => return Err(format!("expected manual stop, got {other:?}")),
    }
    Ok(())
}

/// Control 10: every gate owns one focused negative that violates exactly
/// that gate. Removing one prerequisite/currentness check changes that
/// case's decision and fails this battery.
#[test]
fn control_10_each_gate_owns_its_negative() -> Result<(), String> {
    struct Case {
        name: &'static str,
        mutate: fn(&mut NextActionInput<'_>),
        class: NextActionClass,
        kind: &'static str,
    }
    let spec = test_spec();
    // The platform case runs against a spec that omits macOS, the manual
    // case against a manual-mode spec; every other case runs against the
    // all-platform spec.
    let mut without_macos = test_spec();
    without_macos.platforms = vec![CommandPlatform::Linux, CommandPlatform::Windows];
    let mut manual_spec = test_spec();
    manual_spec.execution_mode = CommandExecutionMode::Manual;
    let cases = [
        Case {
            name: "stale head",
            mutate: |input| {
                // No offered command: only the early divergence gate
                // names the retry; the executable tail cannot backstop
                // it. Removing that gate yields inspect_target here.
                input.offered_command = None;
                input.currentness.head_observed = Some("moved".to_string());
            },
            class: NextActionClass::RetryCurrentSubject,
            kind: "refresh_currentness",
        },
        Case {
            name: "config drift",
            mutate: |input| {
                input.currentness.config_expected = Some("a".to_string());
                input.currentness.config_observed = Some("b".to_string());
            },
            class: NextActionClass::RetryCurrentSubject,
            kind: "refresh_config",
        },
        Case {
            name: "check/card disagreement",
            mutate: |input| {
                input.check_item = Some("finding:a".to_string());
                input.card_item = Some("seam:b".to_string());
            },
            class: NextActionClass::ChooseItem,
            kind: "resolve_disagreement",
        },
        Case {
            name: "declared limitation",
            mutate: |input| {
                input.limitation = Some("preview only".to_string());
            },
            class: NextActionClass::UnsupportedOrLimited,
            kind: "unsupported",
        },
        Case {
            name: "several attempts",
            mutate: |input| {
                input.attempts = vec![
                    attempt_view("repair-attempt-01"),
                    attempt_view("repair-attempt-02"),
                ];
                input.item_id = String::new();
            },
            class: NextActionClass::ChooseAttempt,
            kind: "select_attempt",
        },
        Case {
            name: "terminal attempt",
            mutate: |input| {
                let mut finished = attempt_view("repair-attempt-09");
                finished.terminal = true;
                input.attempts = vec![finished];
                input.offered_command = None;
            },
            class: NextActionClass::TerminalNoAction,
            kind: "terminal_complete",
        },
        Case {
            name: "awaiting edit",
            mutate: |input| {
                let mut awaiting = attempt_view("repair-attempt-03");
                awaiting.awaits_edit = true;
                input.attempts = vec![awaiting];
                input.offered_command = None;
            },
            class: NextActionClass::SatisfyPrerequisite,
            kind: "provide_input",
        },
        Case {
            name: "restart recommended",
            mutate: |input| {
                let mut stale = attempt_view("repair-attempt-04");
                stale.restart_recommended = true;
                stale.restart_route = "ripr agent repair --root .".to_string();
                input.attempts = vec![stale];
                input.offered_command = None;
            },
            class: NextActionClass::RetryCurrentSubject,
            kind: "restart_attempt",
        },
        Case {
            name: "several items",
            mutate: |input| {
                input.item_id = String::new();
                input.card_item = None;
                input.item_candidates = vec![
                    "item:a".to_string(),
                    "item:b".to_string(),
                    "item:c".to_string(),
                ];
            },
            class: NextActionClass::ChooseItem,
            kind: "select_item",
        },
        Case {
            name: "route refused",
            mutate: |input| {
                input.route_admitted = false;
            },
            class: NextActionClass::SatisfyPrerequisite,
            kind: "route_refused",
        },
        Case {
            name: "platform gap",
            mutate: |input| {
                input.platform = Some(CommandPlatform::Macos);
            },
            class: NextActionClass::UnsupportedOrLimited,
            kind: "platform_unavailable",
        },
        Case {
            name: "manual execution",
            mutate: |_| {},
            class: NextActionClass::SatisfyPrerequisite,
            kind: "manual_step",
        },
        Case {
            name: "pilot invention",
            mutate: |input| {
                input.producer = NextActionProducer::PilotDelegation;
            },
            class: NextActionClass::UnsupportedOrLimited,
            kind: "unsupported",
        },
        Case {
            name: "unbound head with offered command",
            mutate: |input| {
                input.currentness.head_observed = None;
            },
            class: NextActionClass::RetryCurrentSubject,
            kind: "refresh_currentness",
        },
        Case {
            name: "missing prerequisite input",
            mutate: |input| {
                input.offered_command = None;
                input.missing_input = Some("owner evidence".to_string());
            },
            class: NextActionClass::SatisfyPrerequisite,
            kind: "provide_input",
        },
        Case {
            name: "offered command wins over missing input",
            mutate: |input| {
                input.missing_input = Some("owner evidence".to_string());
            },
            class: NextActionClass::RunCommand,
            kind: "none",
        },
    ];
    for case in cases {
        let offered = match case.name {
            "platform gap" => &without_macos,
            "manual execution" => &manual_spec,
            _ => &spec,
        };
        let mut input = base_input();
        input.offered_command = Some(offered);
        (case.mutate)(&mut input);
        let action = select_canonical_next_action(&input)
            .map_err(|error| format!("{} must stay a valid result: {error}", case.name))?;
        assert_eq!(action.action_class(), case.class, "{}", case.name);
        assert_eq!(stop_kind(&action), case.kind, "{}", case.name);
        // The typed decision the Kani harnesses prove on agrees with the
        // rendered action on executability for every gate.
        let decision = decide_next_action(&input)
            .map_err(|error| format!("{} must decide: {error}", case.name))?;
        assert_eq!(
            decision.is_executable(),
            action.is_executable(),
            "{}",
            case.name
        );
        if case.class.is_executable() {
            assert!(action.command().is_some(), "{}", case.name);
        } else {
            assert!(!action.is_executable(), "{}", case.name);
            assert!(action.command().is_none(), "{}", case.name);
        }
    }
    // The unviolated twin of every case above stays executable: the
    // battery proves each gate fires, not that nothing ever runs.
    let mut clean = base_input();
    clean.offered_command = Some(&spec);
    let action = select_canonical_next_action(&clean)
        .map_err(|error| format!("clean input runs: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::RunCommand);
    assert_eq!(
        action
            .expected_transition()
            .map(|transition| transition.to_state.as_str()),
        Some("packet_inspected")
    );
    Ok(())
}

#[test]
fn check_cases_map_to_their_closed_classes() -> Result<(), String> {
    let rows = [
        (
            NextActionCheckCase::TopGap,
            NextActionClass::InspectDetails,
            None,
        ),
        (
            NextActionCheckCase::SuppressedByPolicy,
            NextActionClass::UnsupportedOrLimited,
            None,
        ),
        (
            NextActionCheckCase::CandidateFilterHidAll,
            NextActionClass::UnsupportedOrLimited,
            None,
        ),
        (
            NextActionCheckCase::NoDiffFinding,
            NextActionClass::TerminalNoAction,
            None,
        ),
        (
            NextActionCheckCase::StaticLimited,
            NextActionClass::UnsupportedOrLimited,
            None,
        ),
        (
            NextActionCheckCase::PreviewAdvisory,
            NextActionClass::UnsupportedOrLimited,
            None,
        ),
        (
            NextActionCheckCase::ScopeMissing,
            NextActionClass::SatisfyPrerequisite,
            Some(TRANSITION_SCOPE_PROVIDED),
        ),
    ];
    for (case, class, transition_to) in rows {
        let mut input = base_input();
        input.producer = NextActionProducer::CheckTopResult;
        input.check_case = Some(case);
        input.currentness = NextActionCurrentness {
            head_expected: None,
            head_observed: None,
            config_expected: None,
            config_observed: None,
        };
        input.transition_from = case.as_str().to_string();
        let action = select_canonical_next_action(&input)
            .map_err(|error| format!("case {} must select: {error}", case.as_str()))?;
        assert_eq!(action.action_class(), class, "case {}", case.as_str());
        assert!(!action.is_executable(), "case {}", case.as_str());
        assert_eq!(
            action
                .expected_transition()
                .map(|transition| transition.to_state.as_str()),
            transition_to,
            "case {}",
            case.as_str()
        );
        match action.stop() {
            Some(NextActionStop::CheckTriage {
                case: bound,
                detail_route,
                ..
            }) => {
                assert_eq!(*bound, case);
                assert_eq!(
                    detail_route,
                    &input.detail_route,
                    "check case {} must carry its inspect route",
                    case.as_str()
                );
            }
            other => {
                return Err(format!(
                    "case {} must stop typed, got {other:?}",
                    case.as_str()
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn check_producer_must_bind_its_triage_case() -> Result<(), String> {
    let mut input = base_input();
    input.producer = NextActionProducer::CheckTopResult;
    let Err(_) = select_canonical_next_action(&input) else {
        return Err("unbound check-case selection must fail".to_string());
    };
    Ok(())
}

#[test]
fn doctor_precise_recovery_is_a_satisfiable_prerequisite() -> Result<(), String> {
    let mut input = base_input();
    input.producer = NextActionProducer::Doctor;
    input.item_id = "tool_git".to_string();
    input.card_item = None;
    input.doctor_recovery = Some(NextActionDoctorRecovery {
        check_name: "tool_git".to_string(),
        recovery_route: "install git and rerun ripr doctor".to_string(),
    });
    input.transition_from = "doctor_check_failed".to_string();
    let action = select_canonical_next_action(&input)
        .map_err(|error| format!("precise recovery is typed: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::SatisfyPrerequisite);
    match action.stop() {
        Some(NextActionStop::DoctorRecovery {
            check_name,
            recovery_route,
        }) => {
            assert_eq!(check_name, "tool_git");
            assert_eq!(recovery_route, "install git and rerun ripr doctor");
        }
        other => return Err(format!("expected doctor stop, got {other:?}")),
    }
    assert_eq!(
        action
            .expected_transition()
            .map(|transition| transition.to_state.as_str()),
        Some(TRANSITION_RECOVERY_APPLIED)
    );
    Ok(())
}

#[test]
fn doctor_without_recovery_declares_its_limitation() -> Result<(), String> {
    let mut input = base_input();
    input.producer = NextActionProducer::Doctor;
    input.item_id = "root_directory".to_string();
    input.card_item = None;
    input.limitation = Some("no precise recovery is available".to_string());
    input.transition_from = "doctor_check_failed".to_string();
    let action = select_canonical_next_action(&input)
        .map_err(|error| format!("imprecise doctor is typed: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::UnsupportedOrLimited);
    assert_eq!(stop_kind(&action), "unsupported");

    let mut bare = base_input();
    bare.producer = NextActionProducer::Doctor;
    let Err(_) = select_canonical_next_action(&bare) else {
        return Err("bare doctor selection must fail".to_string());
    };
    Ok(())
}

#[test]
fn pilot_inspects_only_through_its_delegated_transaction() -> Result<(), String> {
    let mut input = base_input();
    input.producer = NextActionProducer::PilotDelegation;
    input.pilot_delegation = Some(NextActionPilotDelegation {
        transaction_ref: "check-artifact-1".to_string(),
        route: "ripr check --root . --json".to_string(),
    });
    input.transition_from = "pilot_top_seam".to_string();
    let action = select_canonical_next_action(&input)
        .map_err(|error| format!("delegation is typed: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::InspectDetails);
    match action.stop() {
        Some(NextActionStop::PilotDelegated {
            transaction_ref,
            route,
        }) => {
            assert_eq!(transaction_ref, "check-artifact-1");
            assert_eq!(route, "ripr check --root . --json");
        }
        other => return Err(format!("expected pilot stop, got {other:?}")),
    }

    let mut inventing = base_input();
    inventing.producer = NextActionProducer::PilotDelegation;
    inventing.transition_from = "pilot_top_seam".to_string();
    let action = select_canonical_next_action(&inventing)
        .map_err(|error| format!("invention is typed: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::UnsupportedOrLimited);
    assert_eq!(stop_kind(&action), "unsupported");
    Ok(())
}

#[test]
fn status_attempt_states_cover_the_lifecycle() -> Result<(), String> {
    // Awaiting edit: the focused test edit is the prerequisite.
    let mut awaiting = base_input();
    awaiting.producer = NextActionProducer::RepairAttemptStatus;
    let mut view = attempt_view("repair-attempt-03");
    view.awaits_edit = true;
    awaiting.attempts = vec![view];
    awaiting.transition_from = "awaiting_edit".to_string();
    let action = select_canonical_next_action(&awaiting)
        .map_err(|error| format!("awaiting edit is typed: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::SatisfyPrerequisite);
    assert_eq!(stop_kind(&action), "provide_input");

    // Ready to continue with no spec: inspect the recorded after phase.
    let mut ready = base_input();
    ready.producer = NextActionProducer::RepairAttemptStatus;
    ready.attempts = vec![attempt_view("repair-attempt-03")];
    ready.transition_from = "awaiting_edit".to_string();
    let action =
        select_canonical_next_action(&ready).map_err(|error| format!("ready is typed: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::InspectDetails);
    assert_eq!(stop_kind(&action), "inspect_target");

    // Failed/stale/incomparable/corrupt producers recommend a restart.
    let mut failed = base_input();
    failed.producer = NextActionProducer::RepairAttemptStatus;
    let mut view = attempt_view("repair-attempt-04");
    view.restart_recommended = true;
    view.restart_route = "ripr agent repair --root . --seam-id seam:demo".to_string();
    failed.attempts = vec![view];
    failed.transition_from = "failed".to_string();
    let action = select_canonical_next_action(&failed)
        .map_err(|error| format!("failed is typed: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::RetryCurrentSubject);
    match action.stop() {
        Some(NextActionStop::RestartAttempt {
            attempt_id,
            restart_route,
        }) => {
            assert_eq!(attempt_id, "repair-attempt-04");
            assert!(restart_route.contains("agent repair"));
        }
        other => return Err(format!("expected restart stop, got {other:?}")),
    }

    // Limited producers declare the bound.
    let mut limited = base_input();
    limited.producer = NextActionProducer::RepairAttemptStatus;
    limited.limitation = Some("head unreadable".to_string());
    limited.transition_from = "limited".to_string();
    let action = select_canonical_next_action(&limited)
        .map_err(|error| format!("limited is typed: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::UnsupportedOrLimited);
    Ok(())
}

#[test]
fn single_candidate_normalizes_to_the_bound_item() -> Result<(), String> {
    let mut input = base_input();
    input.item_id = String::new();
    input.card_item = None;
    input.item_candidates = vec!["item:only".to_string()];
    let action = select_canonical_next_action(&input)
        .map_err(|error| format!("one candidate binds: {error}"))?;
    assert_eq!(action.action_class(), NextActionClass::InspectDetails);
    assert_eq!(action.subject().item.as_deref(), Some("item:only"));
    Ok(())
}

#[test]
fn producer_input_validation_fails_closed() -> Result<(), String> {
    let spec = test_spec();
    let mut both = base_input();
    both.item_candidates = vec!["item:a".to_string()];
    let Err(_) = select_canonical_next_action(&both) else {
        return Err("bound-plus-candidates selection must fail".to_string());
    };

    let mut blank_state = base_input();
    blank_state.transition_from = String::new();
    let Err(_) = select_canonical_next_action(&blank_state) else {
        return Err("blank-state selection must fail".to_string());
    };

    let mut missing_effect = base_input();
    missing_effect.offered_command = Some(&spec);
    missing_effect.transition_to = None;
    let Err(_) = select_canonical_next_action(&missing_effect) else {
        return Err("command-without-effect selection must fail".to_string());
    };

    let mut bound_nothing = base_input();
    bound_nothing.item_id = String::new();
    bound_nothing.card_item = None;
    let Err(_) = select_canonical_next_action(&bound_nothing) else {
        return Err("unbound-item selection must fail".to_string());
    };
    Ok(())
}

#[test]
fn selector_added_alternatives_fill_room_only() -> Result<(), String> {
    let mut full = base_input();
    full.producer = NextActionProducer::RepairAttemptStatus;
    let mut finished = attempt_view("repair-attempt-09");
    finished.terminal = true;
    finished.receipt_ref = Some("receipt".to_string());
    full.attempts = vec![finished];
    full.transition_from = "finished_current".to_string();
    full.alternatives = (0..MAX_NEXT_ACTION_ALTERNATIVES)
        .map(|index| NextActionAlternative {
            label: format!("label-{index}"),
            route: format!("route-{index}"),
        })
        .collect();
    let action = select_canonical_next_action(&full)
        .map_err(|error| format!("full stays bounded: {error}"))?;
    // The receipt alternative is dropped but the stop keeps the ref, so
    // no identity is lost.
    assert_eq!(action.alternatives().len(), MAX_NEXT_ACTION_ALTERNATIVES);
    match action.stop() {
        Some(NextActionStop::TerminalComplete { receipt_ref }) => {
            assert_eq!(receipt_ref, "receipt");
        }
        other => return Err(format!("expected terminal stop, got {other:?}")),
    }
    Ok(())
}

#[test]
fn wire_spellings_match_their_accessors() -> Result<(), String> {
    for (class, spelling) in [
        (NextActionClass::RunCommand, "run_command"),
        (NextActionClass::InspectDetails, "inspect_details"),
        (NextActionClass::ChooseItem, "choose_item"),
        (NextActionClass::ChooseAttempt, "choose_attempt"),
        (NextActionClass::SatisfyPrerequisite, "satisfy_prerequisite"),
        (
            NextActionClass::RetryCurrentSubject,
            "retry_current_subject",
        ),
        (NextActionClass::TerminalNoAction, "terminal_no_action"),
        (
            NextActionClass::UnsupportedOrLimited,
            "unsupported_or_limited",
        ),
    ] {
        assert_eq!(class.as_str(), spelling);
        let rendered =
            serde_json::to_value(class).map_err(|error| format!("class serializes: {error}"))?;
        assert_eq!(rendered.as_str(), Some(spelling));
    }
    for (producer, spelling) in [
        (NextActionProducer::CheckTopResult, "check_top_result"),
        (NextActionProducer::RepairCard, "repair_card"),
        (
            NextActionProducer::RepairAttemptStatus,
            "repair_attempt_status",
        ),
        (NextActionProducer::Doctor, "doctor"),
        (NextActionProducer::PilotDelegation, "pilot_delegation"),
    ] {
        assert_eq!(producer.as_str(), spelling);
        let rendered = serde_json::to_value(producer)
            .map_err(|error| format!("producer serializes: {error}"))?;
        assert_eq!(rendered.as_str(), Some(spelling));
    }
    for (case, spelling) in [
        (NextActionCheckCase::TopGap, "top_gap"),
        (
            NextActionCheckCase::SuppressedByPolicy,
            "suppressed_by_policy",
        ),
        (
            NextActionCheckCase::CandidateFilterHidAll,
            "candidate_filter_hid_all",
        ),
        (NextActionCheckCase::NoDiffFinding, "no_diff_finding"),
        (NextActionCheckCase::StaticLimited, "static_limited"),
        (NextActionCheckCase::PreviewAdvisory, "preview_advisory"),
        (NextActionCheckCase::ScopeMissing, "scope_missing"),
    ] {
        assert_eq!(case.as_str(), spelling);
        let rendered =
            serde_json::to_value(case).map_err(|error| format!("case serializes: {error}"))?;
        assert_eq!(rendered.as_str(), Some(spelling));
    }
    Ok(())
}

#[test]
fn stop_kinds_match_their_serde_tags() -> Result<(), String> {
    let stops = vec![
        NextActionStop::SelectItem {
            candidates: vec!["a".to_string()],
            labels: Vec::new(),
            total: 1,
        },
        NextActionStop::SelectAttempt {
            candidates: vec!["a".to_string()],
            total: 1,
        },
        NextActionStop::ResolveDisagreement {
            check_item: "a".to_string(),
            card_item: "b".to_string(),
        },
        NextActionStop::RefreshCurrentness {
            observed: "a".to_string(),
            expected: "b".to_string(),
            restart_route: "r".to_string(),
        },
        NextActionStop::RefreshConfig {
            observed: "a".to_string(),
            expected: "b".to_string(),
            restart_route: "r".to_string(),
        },
        NextActionStop::ProvideInput {
            input: "i".to_string(),
            detail_route: "r".to_string(),
        },
        NextActionStop::RestartAttempt {
            attempt_id: "a".to_string(),
            restart_route: "r".to_string(),
        },
        NextActionStop::RouteRefused {
            command_id: fixture_command_id("c"),
            reason: "r".to_string(),
        },
        NextActionStop::PlatformUnavailable {
            command_id: fixture_command_id("c"),
            supported_platforms: vec![CommandPlatform::Linux],
            alternative_route: "r".to_string(),
        },
        NextActionStop::ManualStep {
            command_id: fixture_command_id("c"),
            instruction: "i".to_string(),
        },
        NextActionStop::TerminalComplete {
            receipt_ref: "r".to_string(),
        },
        NextActionStop::Unsupported {
            limitation: "l".to_string(),
            detail_route: "r".to_string(),
        },
        NextActionStop::InspectTarget {
            detail_route: "r".to_string(),
        },
        NextActionStop::CheckTriage {
            case: NextActionCheckCase::TopGap,
            detail_route: "ripr explain finding:top".to_string(),
            repair_route: String::new(),
            scope_route: String::new(),
        },
        NextActionStop::DoctorRecovery {
            check_name: "c".to_string(),
            recovery_route: "r".to_string(),
        },
        NextActionStop::PilotDelegated {
            transaction_ref: "t".to_string(),
            route: "r".to_string(),
        },
    ];
    assert_eq!(stops.len(), 16);
    for stop in &stops {
        let rendered =
            serde_json::to_value(stop).map_err(|error| format!("stop serializes: {error}"))?;
        assert_eq!(
            rendered.get("kind").and_then(|kind| kind.as_str()),
            Some(stop.kind())
        );
    }
    // Round trip: the DTO survives the wire unchanged.
    let spec = test_spec();
    let mut input = base_input();
    input.offered_command = Some(&spec);
    let action = select_canonical_next_action(&input)
        .map_err(|error| format!("clean input runs: {error}"))?;
    let rendered =
        serde_json::to_value(&action).map_err(|error| format!("action serializes: {error}"))?;
    assert_eq!(
        rendered
            .get("schema_version")
            .and_then(|version| version.as_str()),
        Some(CANONICAL_NEXT_ACTION_SCHEMA_VERSION)
    );
    let back: CanonicalNextActionV1 = serde_json::from_value(rendered)
        .map_err(|error| format!("action deserializes: {error}"))?;
    assert_eq!(back, action);
    Ok(())
}

fn repair_start_input<'a>(
    item_id: &str,
    candidates: Vec<String>,
    offered: Option<&'a CommandSpec>,
) -> NextActionInput<'a> {
    NextActionInput {
        producer: NextActionProducer::RepairStart,
        root: "/repo".to_string(),
        diff_source: NextActionDiffSource::WorkingTree {
            head: Some("head1".to_string()),
        },
        item_id: item_id.to_string(),
        check_item: None,
        card_item: None,
        item_candidates: candidates,
        item_candidate_labels: Vec::new(),
        attempts: Vec::new(),
        currentness: fresh_currentness(),
        offered_command: offered,
        route_admitted: true,
        route_refusal: None,
        missing_input: None,
        platform: Some(CommandPlatform::Linux),
        limitation: None,
        limitation_route: None,
        detail_route: "ripr pilot --root .".to_string(),
        transition_from: "one_eligible_seam".to_string(),
        transition_to: offered.map(|_| "repair_started".to_string()),
        restart_route: "ripr repair --root .".to_string(),
        check_case: None,
        check_repair_route: None,
        check_scope_route: None,
        doctor_recovery: None,
        pilot_delegation: None,
        alternatives: Vec::new(),
        limitations: Vec::new(),
    }
}

/// #6305: the repair-start producer offers the before-phase command
/// only for one bound subject with fresh heads; the selector runs it.
#[test]
fn repair_start_single_admitted_candidate_runs() -> Result<(), String> {
    let spec = crate::agent::command_specs::repair_start_command_spec(".", "seam:demo");
    spec.validate()
        .map_err(|error| format!("repair-start spec validates: {error:?}"))?;
    let input = repair_start_input("seam:demo", Vec::new(), Some(&spec));
    let action = select_canonical_next_action(&input)
        .map_err(|error| format!("single candidate runs: {error}"))?;
    if action.action_class() != NextActionClass::RunCommand {
        return Err(format!(
            "single candidate must run, got {}",
            action.action_class().as_str()
        ));
    }
    assert!(action.is_executable());
    let command = action
        .command()
        .ok_or_else(|| "run action carries no command".to_string())?;
    if command.command_id.as_str() != "ripr:repair:start" {
        return Err(format!(
            "unexpected command id {}",
            command.command_id.as_str()
        ));
    }
    if action.producer() != NextActionProducer::RepairStart {
        return Err("producer must survive the decision".to_string());
    }
    Ok(())
}

/// #6305: the repair-start producer never selects implicitly —
/// several candidates choose. (Zero candidates never reach the
/// selector: with no suitable subject the anti-invention law leaves
/// nothing to bind, so the producer owns the honest outcome.)
#[test]
fn repair_start_several_candidates_choose() -> Result<(), String> {
    let several = repair_start_input(
        "",
        vec!["seam:one".to_string(), "seam:two".to_string()],
        None,
    );
    let action = select_canonical_next_action(&several)
        .map_err(|error| format!("several candidates decide: {error}"))?;
    if action.action_class() != NextActionClass::ChooseItem || stop_kind(&action) != "select_item" {
        return Err(format!(
            "several candidates must choose, got {}",
            action.action_class().as_str()
        ));
    }
    assert!(!action.is_executable());
    Ok(())
}

/// #6305: an unreadable HEAD unbinds currentness, so one candidate
/// cannot execute until the evidence is recomputed.
#[test]
fn repair_start_unreadable_head_cannot_execute() -> Result<(), String> {
    let spec = crate::agent::command_specs::repair_start_command_spec(".", "seam:demo");
    let mut input = repair_start_input("seam:demo", Vec::new(), Some(&spec));
    input.currentness.head_expected = None;
    input.currentness.head_observed = None;
    let action = select_canonical_next_action(&input)
        .map_err(|error| format!("unbound heads decide: {error}"))?;
    if action.action_class() != NextActionClass::RetryCurrentSubject
        || stop_kind(&action) != "refresh_currentness"
    {
        return Err(format!(
            "unbound heads must retry currentness, got {}",
            action.action_class().as_str()
        ));
    }
    assert!(!action.is_executable());
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn current_platform_names_linux() {
    assert_eq!(current_command_platform(), Some(CommandPlatform::Linux));
}

#[cfg(target_os = "windows")]
#[test]
fn current_platform_names_windows() {
    assert_eq!(current_command_platform(), Some(CommandPlatform::Windows));
}

#[cfg(target_os = "macos")]
#[test]
fn current_platform_names_macos() {
    assert_eq!(current_command_platform(), Some(CommandPlatform::Macos));
}
