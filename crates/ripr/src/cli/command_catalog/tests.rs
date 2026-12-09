#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
use super::*;
use crate::cli::agent::parse_agent_args;
use crate::cli::command::CliCommand;
use crate::cli::commands;

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

fn entry_with(
    path: &'static str,
    class: CommandClass,
    discovery: DiscoveryPosture,
    relation: CommandRelation,
) -> CommandCatalogEntry {
    CommandCatalogEntry {
        id: "cmd:test",
        path,
        aliases: &[],
        class,
        dispatch: CommandDispatch::Check,
        parser_owner: PARSER_TOP,
        dispatch_owner: DISPATCH_TOP,
        help_owner: HELP_TOP,
        discovery,
        relation,
    }
}

#[test]
fn expected_subcommands_mine_backtick_expected_lists() -> Result<(), String> {
    let message =
        "unknown policy subcommand \"x\"; expected `readiness`, `operations`, or `history`";
    assert_eq!(
        expected_subcommands_from_unknown_error(message)?,
        vec!["readiness", "operations", "history"]
    );
    Ok(())
}

#[test]
fn expected_subcommands_mine_unknown_value_accepted_lists() -> Result<(), String> {
    let far = "unknown cache subcommand \"__catalog_probe__\". Accepted: status, export, clear.";
    assert_eq!(
        expected_subcommands_from_unknown_error(far)?,
        vec!["status", "export", "clear"]
    );
    let near = "unknown cache subcommand \"stat\". Did you mean `status`? Accepted: status, export, clear.";
    assert_eq!(
        expected_subcommands_from_unknown_error(near)?,
        vec!["status", "export", "clear"]
    );
    Ok(())
}

#[test]
fn expected_subcommands_reject_a_message_without_a_list() {
    let result = expected_subcommands_from_unknown_error("unknown cache subcommand \"x\"");
    assert!(
        matches!(result, Err(ref error) if error.contains("did not list expected tokens")),
        "missing list must fail, got {result:?}"
    );
}

#[test]
fn production_catalog_is_well_formed() {
    let violations = catalog_violations(catalog());
    assert!(
        violations.is_empty(),
        "production catalog violations: {violations:?}"
    );
}

#[test]
fn catalog_lookup_is_pure_static_data() {
    let rows = catalog();
    assert!(
        !rows.is_empty(),
        "the public command catalog must contain the current parser surface"
    );
    assert!(resolve_top_level("check").is_some());
    assert!(resolve_top_level("start-here").is_some());
    assert!(resolve_top_level("agent repair").is_none());
    assert!(resolve_top_level("unknown-command").is_none());
}

#[test]
fn reordered_source_rows_are_byte_stable_when_normalized() {
    let production = normalized_catalog_text(catalog());
    let mut reversed: Vec<CommandCatalogEntry> = catalog().to_vec();
    reversed.reverse();
    assert_eq!(normalized_catalog_text(&reversed), production);
    let mid = reversed.len() / 3;
    reversed.rotate_left(mid);
    assert_eq!(normalized_catalog_text(&reversed), production);
}

#[test]
fn typo_suggestions_derive_from_the_catalog() {
    let spellings = typo_suggestable_spellings();
    assert!(spellings.contains(&"check"));
    assert!(spellings.contains(&"start-here"));
    assert!(spellings.contains(&"help"));
    assert!(spellings.contains(&"mcp"));
    assert!(
        !spellings.iter().any(|spelling| spelling.contains(' ')),
        "typo suggestions stay top-level: {spellings:?}"
    );
}

#[test]
fn catalog_retains_the_pre_c1_known_command_surface() {
    // Frozen snapshot of the `KNOWN_COMMANDS` list this slice replaced.
    // It is a regression control, not a second live authority.
    const PRE_C1_KNOWN_COMMANDS: &[&str] = &[
        "init",
        "config",
        "help",
        "pilot",
        "outcome",
        "evidence-health",
        "review-comments",
        "gate",
        "baseline",
        "zero",
        "policy",
        "pr-ledger",
        "pr-comments",
        "pr-review",
        "coverage-grip",
        "assistant-loop",
        "first-pr",
        "start-here",
        "first-action",
        "reports",
        "calibrate",
        "receipt",
        "feedback",
        "agent",
        "swarm",
        "diff",
        "check",
        "explain",
        "context",
        "doctor",
        "lsp",
        "cache",
        "pr-summary",
        "annotations",
        "pr-evidence",
        "impacted-evidence",
        "plus",
        "rerun",
        "mcp",
    ];
    let spellings = typo_suggestable_spellings();
    let missing: Vec<&str> = PRE_C1_KNOWN_COMMANDS
        .iter()
        .copied()
        .filter(|command| !spellings.contains(command))
        .collect();
    assert!(
        missing.is_empty(),
        "catalog typo surface omitted a previously parser-accepted command: {missing:?}"
    );
}

#[test]
fn public_inventory_excludes_compatibility_and_advanced() {
    let public = public_inventory_paths(catalog());
    assert!(public.contains(&"first-pr"));
    // #6305: the task-first façade is the ordinary public repair route;
    // the agent spellings stay supported as advanced routes.
    assert!(public.contains(&"repair"));
    assert!(public.contains(&"continue"));
    assert!(public.contains(&"status"));
    assert!(
        !public.contains(&"agent repair"),
        "advanced repair route leaked into the ordinary public inventory: {public:?}"
    );
    assert!(
        !public.contains(&"agent status"),
        "advanced status route leaked into the ordinary public inventory: {public:?}"
    );
    assert!(
        !public.contains(&"start-here"),
        "compatibility alias leaked into the ordinary public inventory: {public:?}"
    );
    assert!(
        !public.contains(&"agent brief"),
        "advanced command leaked into the ordinary public inventory: {public:?}"
    );
    assert!(public.windows(2).all(|pair| pair[0] <= pair[1]));
}

fn catalog_path(path: &str) -> Result<&'static CommandCatalogEntry, String> {
    catalog()
        .iter()
        .find(|entry| entry.path == path)
        .ok_or_else(|| format!("catalog missing path {path:?}"))
}

fn require_top_level(spelling: &str) -> Result<&'static CommandCatalogEntry, String> {
    resolve_top_level(spelling)
        .ok_or_else(|| format!("catalog missing top-level spelling {spelling:?}"))
}

#[test]
fn nested_and_top_level_same_spelling_keep_distinct_identities() -> Result<(), String> {
    assert_ne!(
        catalog_path("receipt")?.id,
        catalog_path("agent receipt")?.id
    );
    assert_ne!(catalog_path("check")?.id, catalog_path("receipt check")?.id);
    assert_ne!(catalog_path("diff")?.id, catalog_path("baseline diff")?.id);
    Ok(())
}

#[test]
fn start_here_parses_to_first_pr() -> Result<(), String> {
    let alias = require_top_level("start-here")?;
    let canonical = require_top_level("first-pr")?;
    assert_eq!(alias.dispatch, canonical.dispatch);
    assert_eq!(alias.class, CommandClass::Compatibility);
    assert_eq!(alias.relation, CommandRelation::AliasOf("first-pr"));
    assert_eq!(
        CliCommand::from_parts(Some("start-here"), Vec::new()),
        Ok(CliCommand::StartHere(Vec::new()))
    );
    Ok(())
}

#[test]
fn every_catalog_top_level_spelling_is_accepted_by_the_parser() {
    for entry in catalog() {
        if entry.path.contains(' ') {
            continue;
        }
        assert!(
            CliCommand::from_parts(Some(entry.path), Vec::new()).is_ok(),
            "catalog path {:?} is not accepted by from_parts",
            entry.path
        );
        for alias in entry.aliases {
            assert!(
                CliCommand::from_parts(Some(alias), Vec::new()).is_ok(),
                "catalog alias {alias:?} is not accepted by from_parts"
            );
        }
    }
}

#[test]
fn two_way_top_level_parity_matches_parser_and_catalog() {
    let catalog_paths: Vec<&str> = catalog()
        .iter()
        .filter(|entry| !entry.path.contains(' '))
        .map(|entry| entry.path)
        .collect();
    let mut parser_paths = Vec::new();
    for path in &catalog_paths {
        if CliCommand::from_parts(Some(path), Vec::new()).is_ok() {
            parser_paths.push(*path);
        }
    }
    let violations = two_way_path_violations(&catalog_paths, &parser_paths);
    assert!(
        violations.is_empty(),
        "top-level parser/catalog drift: {violations:?}"
    );
}

#[test]
fn parser_only_and_catalog_only_paths_fail_closed() {
    let catalog = ["check", "doctor"];
    let parser_only = two_way_path_violations(&catalog, &["check", "doctor", "ghost"]);
    assert!(
        parser_only.iter().any(|row| row.contains("parser-only")),
        "parser-only extra path must fail: {parser_only:?}"
    );
    let catalog_only = two_way_path_violations(&["check", "doctor", "ghost"], &["check", "doctor"]);
    assert!(
        catalog_only.iter().any(|row| row.contains("catalog-only")),
        "catalog-only extra path must fail: {catalog_only:?}"
    );
}

#[test]
fn duplicate_alias_and_cycle_fail_closed() {
    let duplicate_alias = [
        CommandCatalogEntry {
            aliases: &["twin"],
            ..entry_with(
                "alpha",
                CommandClass::Public,
                DiscoveryPosture::OrdinaryPublic,
                CommandRelation::Canonical,
            )
        },
        CommandCatalogEntry {
            id: "cmd:beta",
            path: "beta",
            aliases: &["twin"],
            class: CommandClass::Public,
            dispatch: CommandDispatch::Doctor,
            parser_owner: PARSER_TOP,
            dispatch_owner: DISPATCH_TOP,
            help_owner: HELP_TOP,
            discovery: DiscoveryPosture::OrdinaryPublic,
            relation: CommandRelation::Canonical,
        },
    ];
    let duplicate = catalog_violations(&duplicate_alias);
    assert!(
        duplicate.iter().any(|row| row.contains("collision")),
        "duplicate alias must fail: {duplicate:?}"
    );

    let cycle = [
        CommandCatalogEntry {
            id: "cmd:a",
            relation: CommandRelation::AliasOf("b"),
            class: CommandClass::Compatibility,
            discovery: DiscoveryPosture::CompatibilityAlias,
            ..entry_with(
                "a",
                CommandClass::Compatibility,
                DiscoveryPosture::CompatibilityAlias,
                CommandRelation::AliasOf("b"),
            )
        },
        CommandCatalogEntry {
            id: "cmd:b",
            path: "b",
            aliases: &[],
            class: CommandClass::Compatibility,
            dispatch: CommandDispatch::Doctor,
            parser_owner: PARSER_TOP,
            dispatch_owner: DISPATCH_TOP,
            help_owner: HELP_TOP,
            discovery: DiscoveryPosture::CompatibilityAlias,
            relation: CommandRelation::AliasOf("a"),
        },
    ];
    let cycle_violations = catalog_violations(&cycle);
    assert!(
        cycle_violations.iter().any(|row| row.contains("cycle")),
        "alias cycle must fail: {cycle_violations:?}"
    );
}

#[test]
fn internal_and_retired_rows_cannot_leak_into_public_or_typo_surfaces() {
    let leaked = [
        entry_with(
            "check",
            CommandClass::Public,
            DiscoveryPosture::OrdinaryPublic,
            CommandRelation::Canonical,
        ),
        CommandCatalogEntry {
            id: "cmd:internal.secret",
            path: "secret-internal",
            aliases: &[],
            class: CommandClass::Internal,
            dispatch: CommandDispatch::Doctor,
            parser_owner: PARSER_TOP,
            dispatch_owner: DISPATCH_TOP,
            help_owner: HELP_TOP,
            discovery: DiscoveryPosture::Hidden,
            relation: CommandRelation::Canonical,
        },
        CommandCatalogEntry {
            id: "cmd:retired.old",
            path: "old-command",
            aliases: &[],
            class: CommandClass::Internal,
            dispatch: CommandDispatch::Doctor,
            parser_owner: PARSER_TOP,
            dispatch_owner: DISPATCH_TOP,
            help_owner: HELP_TOP,
            discovery: DiscoveryPosture::Hidden,
            relation: CommandRelation::Retired {
                replacement: Some("check"),
            },
        },
    ];
    assert!(catalog_violations(&leaked).is_empty());
    let public = public_inventory_paths(&leaked);
    assert_eq!(public, vec!["check"]);
    let typos = typo_suggestable_spellings_from(&leaked);
    assert_eq!(typos, vec!["check"]);
    assert!(!typos.contains(&"secret-internal"));
    assert!(!typos.contains(&"old-command"));
}

fn probe_family(
    family: &str,
    parse: impl Fn(&[String]) -> Result<(), String>,
) -> Result<Vec<String>, String> {
    match parse(&args(&["__catalog_probe__"])) {
        Err(error) => expected_subcommands_from_unknown_error(&error)
            .map_err(|parse_error| format!("{family}: {parse_error}")),
        Ok(()) => Err(format!(
            "{family} accepted an unknown nested probe instead of listing expected subcommands"
        )),
    }
}

fn catalog_children(family: &str) -> Vec<&'static str> {
    let prefix = format!("{family} ");
    catalog()
        .iter()
        .filter_map(|entry| entry.path.strip_prefix(&prefix))
        .filter(|child| !child.contains(' '))
        .collect()
}

#[test]
fn agent_subcommand_typos_suggest_every_catalog_child() -> Result<(), String> {
    let children = catalog_children("agent");
    assert!(!children.is_empty());
    for child in children {
        // A trailing extra character is one edit, without prefix matching.
        let typo = format!("{child}x");
        let error = match parse_agent_args(&args(&[&typo])) {
            Err(error) => error,
            Ok(command) => return Err(format!("agent {typo} was accepted: {command:?}")),
        };
        assert!(
            error.contains(&format!("Did you mean `{child}`?")),
            "agent {typo}: {error}"
        );
        // Mine the production error through the same catalog consumer used
        // by the far-miss parity sweep below, including suggested errors.
        let accepted = expected_subcommands_from_unknown_error(&error)?;
        let accepted_refs: Vec<&str> = accepted.iter().map(String::as_str).collect();
        assert!(two_way_path_violations(&catalog_children("agent"), &accepted_refs).is_empty());
    }
    Ok(())
}

#[test]
fn nested_parser_families_have_two_way_parity_with_the_catalog() {
    let mut failures = Vec::new();
    type NestedParse = fn(&[String]) -> Result<(), String>;
    let families: &[(&str, NestedParse)] = &[
        ("config", commands::config),
        ("baseline", commands::baseline),
        ("zero", commands::zero),
        ("policy", commands::policy),
        ("pr-ledger", commands::pr_ledger),
        ("pr-comments", commands::pr_comments),
        ("pr-review", commands::pr_review),
        ("coverage-grip", commands::coverage_grip),
        ("assistant-loop", commands::assistant_loop),
        ("reports", commands::reports),
        ("calibrate", commands::calibrate),
        ("receipt", commands::receipt),
        ("feedback", commands::feedback),
        ("swarm", commands::swarm),
        ("cache", commands::cache),
    ];
    for (family, parse) in families {
        match probe_family(family, parse) {
            Ok(parser_children) => {
                let catalog_children = catalog_children(family);
                let parser_refs: Vec<&str> = parser_children.iter().map(String::as_str).collect();
                let violations = two_way_path_violations(&catalog_children, &parser_refs);
                if !violations.is_empty() {
                    failures.push(format!("{family}: {violations:?}"));
                }
                for child in &catalog_children {
                    if let Err(error) = parse(&args(&[child, "--help"])) {
                        failures.push(format!("{family} {child} --help was rejected: {error}"));
                    }
                }
            }
            Err(error) => failures.push(error),
        }
    }

    match probe_family("gate", |args| {
        commands::gate(args).map_err(|error| error.to_string())
    }) {
        Ok(parser_children) => {
            let catalog_children = catalog_children("gate");
            let parser_refs: Vec<&str> = parser_children.iter().map(String::as_str).collect();
            let violations = two_way_path_violations(&catalog_children, &parser_refs);
            if !violations.is_empty() {
                failures.push(format!("gate: {violations:?}"));
            }
            for child in &catalog_children {
                if let Err(error) =
                    commands::gate(&args(&[child, "--help"])).map_err(|error| error.to_string())
                {
                    failures.push(format!("gate {child} --help was rejected: {error}"));
                }
            }
        }
        Err(error) => failures.push(error),
    }

    match parse_agent_args(&args(&["__catalog_probe__"])) {
        Err(error) => match expected_subcommands_from_unknown_error(&error) {
            Ok(parser_children) => {
                let catalog_children = catalog_children("agent");
                let parser_refs: Vec<&str> = parser_children.iter().map(String::as_str).collect();
                let violations = two_way_path_violations(&catalog_children, &parser_refs);
                if !violations.is_empty() {
                    failures.push(format!("agent: {violations:?}"));
                }
                for child in catalog_children {
                    if let Err(error) = parse_agent_args(&args(&[child, "--help"])) {
                        failures.push(format!("agent {child} --help was rejected: {error}"));
                    }
                }
            }
            Err(error) => failures.push(error),
        },
        Ok(_) => failures.push(
            "agent accepted an unknown nested probe instead of listing expected subcommands"
                .to_string(),
        ),
    }

    assert!(
        failures.is_empty(),
        "nested parser/catalog drift: {failures:?}"
    );
}

fn distance_one_typo(name: &str) -> String {
    let mut chars: Vec<char> = name.chars().collect();
    let Some(last) = chars.last_mut() else {
        return "x".to_string();
    };
    *last = if *last == 'x' { 'z' } else { 'x' };
    chars.into_iter().collect()
}

#[test]
fn slice_b_nested_subcommand_typos_suggest_catalog_children() {
    type NestedParse = fn(&[String]) -> Result<(), String>;
    let families: &[(&str, NestedParse)] = &[
        ("zero", commands::zero),
        ("policy", commands::policy),
        ("pr-ledger", commands::pr_ledger),
        ("pr-comments", commands::pr_comments),
        ("pr-review", commands::pr_review),
        ("coverage-grip", commands::coverage_grip),
        ("assistant-loop", commands::assistant_loop),
        ("reports", commands::reports),
        ("calibrate", commands::calibrate),
        ("receipt", commands::receipt),
    ];
    let mut failures = Vec::new();
    for (family, parse) in families {
        let children = catalog_children(family);
        if children.is_empty() {
            failures.push(format!("{family}: catalog listed no nested children"));
            continue;
        }
        for child in children {
            let typo = distance_one_typo(child);
            match parse(&args(&[&typo])) {
                Err(error) => {
                    let expected = format!("Did you mean `{child}`?");
                    if !error.contains(&expected) {
                        failures.push(format!(
                            "{family} {typo:?}: missing {expected:?} in {error:?}"
                        ));
                    }
                    if !error.contains("Accepted:") {
                        failures.push(format!(
                            "{family} {typo:?}: missing Accepted list in {error:?}"
                        ));
                    }
                }
                Ok(()) => failures.push(format!(
                    "{family} accepted distance-1 typo {typo:?} for {child}"
                )),
            }
        }
    }
    assert!(
        failures.is_empty(),
        "slice B nested typo suggestions: {failures:?}"
    );
}
