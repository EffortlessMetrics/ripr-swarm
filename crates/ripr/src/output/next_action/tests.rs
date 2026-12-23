#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use crate::domain::{
    CommandPlatform, CommandRole, NextActionAlternative, NextActionCommandRef,
    NextActionCurrentness, NextActionProducer, NextActionSubject, NextActionTransition,
};

#[derive(Clone, Debug, Eq, PartialEq)]
enum SelectItemTokenMatch {
    Exact(usize),
    Unknown,
    Ambiguous(Vec<usize>),
}

fn match_select_item_token(token: &str, candidates: &[String]) -> SelectItemTokenMatch {
    let token = token.trim();
    if token.is_empty() {
        return SelectItemTokenMatch::Unknown;
    }
    let hits = candidates
        .iter()
        .enumerate()
        .filter_map(|(index, candidate)| {
            select_item_token_matches_candidate(token, candidate).then_some(index)
        })
        .collect::<Vec<_>>();
    match hits.len() {
        0 => SelectItemTokenMatch::Unknown,
        1 => SelectItemTokenMatch::Exact(hits[0]),
        _ => SelectItemTokenMatch::Ambiguous(hits),
    }
}

fn select_item_token_matches_candidate(token: &str, candidate: &str) -> bool {
    if token == candidate {
        return true;
    }
    if token.contains(':') {
        return false;
    }
    candidate.ends_with(&format!(":{token}"))
}

fn test_subject(item: Option<&str>) -> NextActionSubject {
    NextActionSubject {
        root: "/repo".to_string(),
        diff_source: NextActionDiffSource::Committed {
            base: Some("base1".to_string()),
            head: Some("head1".to_string()),
        },
        item: item.map(str::to_string),
    }
}

fn test_currentness() -> NextActionCurrentness {
    NextActionCurrentness {
        head_expected: Some("head1".to_string()),
        head_observed: Some("head1".to_string()),
        config_expected: None,
        config_observed: None,
    }
}

fn run_action() -> Result<CanonicalNextActionV1, String> {
    CanonicalNextActionV1::new(
        NextActionProducer::RepairCard,
        test_subject(Some("seam:demo")),
        test_currentness(),
        crate::domain::NextActionClass::RunCommand,
        Some(NextActionCommandRef {
            command_id: crate::testing::fixture_command_id("ripr:agent:packet"),
            role: CommandRole::Inspection,
            display: "ripr agent packet --seam-id seam:demo --json".to_string(),
        }),
        None,
        Some(NextActionTransition {
            from_state: "fix_site_ready".to_string(),
            to_state: "packet_inspected".to_string(),
        }),
        Vec::new(),
        vec!["advisory only".to_string()],
    )
}

fn stopped_action(stop: NextActionStop) -> Result<CanonicalNextActionV1, String> {
    // Render tests pair each stop with a constructor-valid class; the
    // selector's own pairing is pinned in the domain battery.
    let class = match &stop {
        NextActionStop::SelectItem { .. } => crate::domain::NextActionClass::ChooseItem,
        NextActionStop::SelectAttempt { .. } => crate::domain::NextActionClass::ChooseAttempt,
        _ => crate::domain::NextActionClass::InspectDetails,
    };
    let chooses = matches!(
        class,
        crate::domain::NextActionClass::ChooseItem | crate::domain::NextActionClass::ChooseAttempt
    );
    CanonicalNextActionV1::new(
        NextActionProducer::RepairAttemptStatus,
        test_subject(if chooses { None } else { Some("seam:demo") }),
        test_currentness(),
        class,
        None,
        Some(stop),
        None,
        vec![NextActionAlternative {
            label: "receipt".to_string(),
            route: "attempt.json#receipt".to_string(),
        }],
        vec!["head was reread".to_string()],
    )
}

#[test]
fn control_9_human_and_json_agree_from_one_dto() -> Result<(), String> {
    let actions = vec![
        run_action()?,
        stopped_action(NextActionStop::RouteRefused {
            command_id: crate::testing::fixture_command_id("ripr:agent:after"),
            reason: "head moved".to_string(),
        })?,
        stopped_action(NextActionStop::TerminalComplete {
            receipt_ref: "attempt.json#receipt".to_string(),
        })?,
    ];
    for action in &actions {
        let json = render_next_action_json(action)?;
        assert!(json.ends_with('\n') && !json.ends_with("\n\n"));
        let value: serde_json::Value = serde_json::from_str(&json)
            .map_err(|error| format!("canonical JSON must parse: {error}"))?;
        assert_eq!(
            value
                .get("schema_version")
                .and_then(|version| version.as_str()),
            Some("canonical_next_action.v1")
        );
        assert_eq!(
            value.get("action_class").and_then(|class| class.as_str()),
            Some(action.action_class().as_str())
        );
        let human = render_next_action_human(action);
        // Subject, class, command identity, reason, and limitations
        // agree across both projections.
        let subject = action.subject();
        assert_eq!(
            value
                .pointer("/subject/root")
                .and_then(|root| root.as_str()),
            Some(subject.root.as_str())
        );
        assert!(human.contains(&subject.root));
        if let Some(item) = &subject.item {
            assert_eq!(
                value
                    .pointer("/subject/item")
                    .and_then(|item| item.as_str()),
                Some(item.as_str())
            );
            assert!(human.contains(item));
        }
        assert!(human.contains(action.action_class().as_str()));
        match action.command() {
            Some(command) => {
                assert_eq!(
                    value
                        .pointer("/command/command_id")
                        .and_then(|id| id.as_str()),
                    Some(command.command_id.as_str())
                );
                assert!(human.contains(command.command_id.as_str()));
                assert!(human.contains(&command.display));
            }
            None => {
                assert!(value.get("command").is_none());
            }
        }
        match action.stop() {
            Some(stop) => {
                assert_eq!(
                    value.pointer("/stop/kind").and_then(|kind| kind.as_str()),
                    Some(stop.kind())
                );
                assert!(human.contains(stop.kind()));
            }
            None => {
                assert!(value.get("stop").is_none());
            }
        }
        for limitation in action.limitations() {
            assert!(
                value
                    .get("limitations")
                    .and_then(|limitations| limitations.as_array())
                    .is_some_and(|limitations| limitations
                        .iter()
                        .any(|entry| entry.as_str() == Some(limitation.as_str())))
            );
            assert!(human.contains(limitation));
        }
    }
    Ok(())
}

#[test]
fn control_8_stopped_renders_omit_command_strings() -> Result<(), String> {
    let marker = "DO-NOT-EMIT-AS-COMMAND";
    let action = CanonicalNextActionV1::new(
        NextActionProducer::RepairCard,
        test_subject(Some("seam:demo")),
        test_currentness(),
        crate::domain::NextActionClass::UnsupportedOrLimited,
        None,
        Some(NextActionStop::PlatformUnavailable {
            command_id: crate::testing::fixture_command_id("ripr:agent:packet"),
            supported_platforms: vec![CommandPlatform::Windows],
            alternative_route: "ripr agent packet --seam-id seam:demo --json".to_string(),
        }),
        None,
        Vec::new(),
        Vec::new(),
    )?;
    // The offered spec's display carried the marker; the stop must not
    // repeat it anywhere.
    let json = render_next_action_json(&action)?;
    let human = render_next_action_human(&action);
    assert!(!json.contains(marker), "{json}");
    assert!(!human.contains(marker), "{human}");
    assert!(human.contains("platform_unavailable"));
    assert!(human.contains("instead:"));

    // Manual instructions render qualified, never as a runnable command.
    let manual = stopped_action(NextActionStop::ManualStep {
        command_id: crate::testing::fixture_command_id("ripr:agent:packet"),
        instruction: "open the packet and read".to_string(),
    })?;
    let human = render_next_action_human(&manual);
    assert!(human.contains("manual step, not a runnable command"));
    Ok(())
}

#[test]
fn bound_render_binds_rootless_packet_routes_for_paste() -> Result<(), String> {
    // #6304 paste-robustness: a stopped card action embeds the portable
    // packet route in its stop text; the CLI-bound render must splice the
    // selected root in (#3999) so a foreign paste still analyzes the
    // selected repository.
    let rootless = "ripr agent packet --seam-id seam:demo --json".to_string();
    let action = stopped_action(NextActionStop::ProvideInput {
        input: "repair readiness for this seam".to_string(),
        detail_route: rootless.clone(),
    })?;
    let portable = render_next_action_human(&action);
    assert!(portable.contains(&rootless), "{portable}");
    let bound = render_next_action_human_at_root(&action, Path::new("/repo/checkout"));
    let expected = format!(
        "ripr agent packet --root {} --seam-id seam:demo --json",
        bound_root("/repo/checkout")
    );
    assert!(bound.contains(&expected), "{bound}");
    assert!(!bound.contains(&format!("; see {rootless}")), "{bound}");
    // Interior whitespace inside quoted arguments survives the splice
    // byte-for-byte.
    let spaced = stopped_action(NextActionStop::ProvideInput {
        input: "readiness".to_string(),
        detail_route: "ripr agent packet  --seam-id 'a  b' --json".to_string(),
    })?;
    let bound = render_next_action_human_at_root(&spaced, Path::new("/repo/checkout"));
    assert!(bound.contains("--seam-id 'a  b' --json"), "{bound}");
    // A hostile root (apostrophe) pairs the bash route with its
    // PowerShell spelling on the next line, the plain-text convention.
    let hostile = render_next_action_human_at_root(&action, Path::new("/repo/check'out"));
    assert!(hostile.contains("(PowerShell)"), "{hostile}");
    assert!(!render_next_action_human(&action).contains("(PowerShell)"));
    Ok(())
}

#[test]
fn bound_render_leaves_bound_and_non_command_strings_unchanged() -> Result<(), String> {
    let action = stopped_action(NextActionStop::Unsupported {
        limitation: "limited".to_string(),
        detail_route: "ripr agent packet --root /repo --seam-id seam:demo --json".to_string(),
    })?;
    let bound = render_next_action_human_at_root(&action, Path::new("/repo/checkout"));
    assert!(
        bound.contains("ripr agent packet --root /repo --seam-id seam:demo --json"),
        "{bound}"
    );
    // `--root=value` is already bound; a quoted prefix is not a route
    // shape, so both pass through without a second splice.
    for unchanged in [
        "ripr agent packet --root=/repo --seam-id seam:demo --json",
        "ripr 'a b' c",
        "ripr agent",
    ] {
        let action = stopped_action(NextActionStop::ProvideInput {
            input: "readiness".to_string(),
            detail_route: unchanged.to_string(),
        })?;
        let bound = render_next_action_human_at_root(&action, Path::new("/repo/checkout"));
        assert!(bound.contains(unchanged), "{bound}");
    }
    // Receipt routes and recovery instructions are not `ripr` commands.
    assert!(bound.contains("attempt.json#receipt"), "{bound}");
    let recovery = stopped_action(NextActionStop::DoctorRecovery {
        check_name: "git".to_string(),
        recovery_route: "install git and rerun ripr doctor".to_string(),
    })?;
    let bound = render_next_action_human_at_root(&recovery, Path::new("/repo/checkout"));
    assert!(
        bound.contains("install git and rerun ripr doctor"),
        "{bound}"
    );
    Ok(())
}

#[test]
fn human_block_shape_is_stable() -> Result<(), String> {
    let human = render_next_action_human(&run_action()?);
    let lines: Vec<&str> = human.lines().collect();
    assert_eq!(lines[0], "  next action: run_command");
    assert_eq!(lines[1], "  producer: repair_card");
    assert_eq!(
        lines[2],
        "  subject: seam:demo @ /repo (committed base1..head1)"
    );
    assert_eq!(
        lines[3],
        "  command: ripr:agent:packet [inspection]: ripr agent packet --seam-id seam:demo --json"
    );
    assert_eq!(lines[4], "  transition: fix_site_ready -> packet_inspected");
    assert_eq!(lines[5], "  limitations: advisory only");
    assert!(lines[6].starts_with("  non-claim: "));
    Ok(())
}

#[test]
fn every_stop_renders_one_nonempty_line() -> Result<(), String> {
    let stops = vec![
        NextActionStop::SelectItem {
            candidates: vec!["a".to_string(), "b".to_string()],
            labels: vec!["src/a.rs:1".to_string(), "src/b.rs:2".to_string()],
            total: 3,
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
            command_id: crate::testing::fixture_command_id("c"),
            reason: "r".to_string(),
        },
        NextActionStop::PlatformUnavailable {
            command_id: crate::testing::fixture_command_id("c"),
            supported_platforms: vec![CommandPlatform::Linux],
            alternative_route: "r".to_string(),
        },
        NextActionStop::ManualStep {
            command_id: crate::testing::fixture_command_id("c"),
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
            case: crate::domain::NextActionCheckCase::TopGap,
            detail_route: "r".to_string(),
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
    for stop in stops {
        let lines = render_stop(&stop, None);
        assert_eq!(lines.len(), 1, "kind {}", stop.kind());
        let line = &lines[0];
        assert!(!line.trim().is_empty(), "kind {}", stop.kind());
        assert!(!line.contains('\n'), "kind {}", stop.kind());
        let human = render_next_action_human(&stopped_action(stop.clone())?);
        assert!(human.contains(&format!("stop [{}]", stop.kind())));
    }
    Ok(())
}

#[test]
fn select_item_stop_lists_locations_beside_ids() -> Result<(), String> {
    let stop = NextActionStop::SelectItem {
        candidates: vec!["seam:a".to_string(), "seam:b".to_string()],
        labels: vec!["src/a.rs:1 `x`".to_string(), "src/b.rs:2 `y`".to_string()],
        total: 2,
    };
    let human = render_next_action_human(&stopped_action(stop)?);
    assert!(
        human.contains("seam:a (src/a.rs:1 `x`)"),
        "human must carry the location label:\n{human}"
    );
    assert!(
        human.contains("seam:b (src/b.rs:2 `y`)"),
        "human must carry both labels:\n{human}"
    );
    Ok(())
}

#[test]
fn match_select_item_token_cases() {
    let candidates = [
        "67fc764ba37d77bd".to_string(),
        "probe:src_lib.rs:predicate:e4b79a1b".to_string(),
        "probe:src_lib.rs:return_value:c7c856d1".to_string(),
    ];
    assert_eq!(
        match_select_item_token("67fc764ba37d77bd", &candidates),
        SelectItemTokenMatch::Exact(0)
    );
    assert_eq!(
        match_select_item_token("probe:src_lib.rs:predicate:e4b79a1b", &candidates),
        SelectItemTokenMatch::Exact(1)
    );
    assert_eq!(
        match_select_item_token("e4b79a1b", &candidates),
        SelectItemTokenMatch::Exact(1)
    );
    assert_eq!(
        match_select_item_token("missing", &candidates),
        SelectItemTokenMatch::Unknown
    );
    let twin = [
        "probe:src_lib.rs:predicate:e4b79a1b".to_string(),
        "probe:src_other.rs:predicate:e4b79a1b".to_string(),
    ];
    assert_eq!(
        match_select_item_token("e4b79a1b", &twin),
        SelectItemTokenMatch::Ambiguous(vec![0, 1])
    );
}

#[test]
fn scope_missing_stop_names_the_last_commit_rerun_in_both_views() -> Result<(), String> {
    let stop = NextActionStop::CheckTriage {
        case: crate::domain::NextActionCheckCase::ScopeMissing,
        detail_route: String::new(),
        repair_route: String::new(),
        scope_route: "ripr check --root . --base HEAD~1".to_string(),
    };
    let verbose = render_stop(&stop, None);
    if verbose.len() != 1
        || !verbose[0].ends_with("; check the last commit: ripr check --root . --base HEAD~1")
    {
        return Err(format!("verbose stop must name the rerun: {verbose:?}"));
    }
    let plain = render_next_action_plain_at_root(&stopped_action(stop)?, None);
    if !plain
        .iter()
        .any(|line| line.contains("check the last commit") && line.contains("--base HEAD~1"))
    {
        return Err(format!("plain view must name the rerun: {plain:?}"));
    }
    Ok(())
}

#[test]
fn append_canonical_next_action_member_keeps_one_json_document() -> Result<(), String> {
    let action = stopped_action(NextActionStop::CheckTriage {
        case: crate::domain::NextActionCheckCase::TopGap,
        detail_route: "ripr explain finding:top".to_string(),
        repair_route: String::new(),
        scope_route: String::new(),
    })?;
    let rendered = "{\n  \"schema_version\": \"0.2\",\n  \"findings\": []\n}\n".to_string();
    let attached = append_canonical_next_action_member(rendered, &action);
    let parsed: serde_json::Value = serde_json::from_str(&attached)
        .map_err(|error| format!("appended document must stay JSON: {error}"))?;
    if parsed["canonical_next_action"]["action_class"] != "inspect_details" {
        return Err(format!("appended action is wrong: {parsed}"));
    }
    if parsed["findings"].as_array().map(Vec::len) != Some(0) {
        return Err("existing members must survive the append".to_string());
    }
    Ok(())
}
