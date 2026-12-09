#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
use super::*;

const BODY: &str = "Do a thing.\n\nUsage: ripr thing --need VALUE [--root PATH] [--path GLOB] [--json]\n\nOptions:\n  --root PATH      Workspace root. Defaults to the\n                   current directory.\n  --need VALUE     A required value.\n  --path GLOB      Analyze matching files (repeatable).\n  --format FORMAT  Output format.\n  --json           Print JSON.\n  -q, --quiet      Silence progress.\n  --help, -h       Print this help.\n  - a bullet that is not an option\n";

fn flag<'a>(flags: &'a [FlagJson], name: &str) -> Result<&'a FlagJson, String> {
    flags
        .iter()
        .find(|candidate| candidate.name == name)
        .ok_or_else(|| format!("flag {name} not parsed: {flags:?}"))
}

/// No shipped help body writes `--name=VALUE`, but a value-taking flag
/// spelled that way must not read as a boolean switch.
#[test]
fn an_equals_spelled_flag_takes_a_value() -> Result<(), String> {
    let body = "Do a thing.\n\nUsage: ripr thing [--depth=N] [--json]\n\nOptions:\n  --depth=N        How deep.\n  --json           Print JSON.\n";
    let flags = flags_for("thing", body);
    assert!(flag(&flags, "--depth")?.takes_value, "{flags:?}");
    assert!(!flag(&flags, "--json")?.takes_value, "{flags:?}");
    Ok(())
}

/// `--phase before|after|verify` documents a value, not a switch, so
/// `--phase=after` is split like `--phase after` (#14292 review).
#[test]
fn a_lowercase_choice_list_takes_a_value() -> Result<(), String> {
    let body = "Do a thing.\n\nUsage: ripr thing [--phase before|after] [--json]\n\nOptions:\n  --phase before|after   Which phase.\n  --json                 Print JSON.\n";
    let flags = flags_for("thing", body);
    assert!(flag(&flags, "--phase")?.takes_value, "{flags:?}");
    assert!(!flag(&flags, "--json")?.takes_value, "{flags:?}");
    let production = flags_for(
        "agent repair",
        crate::cli::help::help_text_for("agent repair").ok_or("agent repair help")?,
    );
    assert!(flag(&production, "--phase")?.takes_value, "{production:?}");
    Ok(())
}

#[test]
fn parses_value_required_repeatable_and_env() -> Result<(), String> {
    let flags = flags_for("thing", BODY);
    let root = flag(&flags, "--root")?;
    if !root.takes_value || root.required || root.repeatable {
        return Err(format!("--root: {root:?}"));
    }
    let need = flag(&flags, "--need")?;
    if !need.takes_value || !need.required {
        return Err(format!("--need must be required with a value: {need:?}"));
    }
    let path = flag(&flags, "--path")?;
    if !path.repeatable || path.required {
        return Err(format!("--path must be repeatable and optional: {path:?}"));
    }
    let json = flag(&flags, "--json")?;
    if json.takes_value || json.required {
        return Err(format!("--json is an optional switch: {json:?}"));
    }
    let quiet = flag(&flags, "--quiet")?;
    if quiet.takes_value || quiet.env != Some("RIPR_QUIET") {
        return Err(format!("--quiet carries RIPR_QUIET: {quiet:?}"));
    }
    // Negative: a bullet line is not an option, and each flag appears once.
    if flags.iter().any(|flag| !flag.name.starts_with("--")) {
        return Err(format!("only long flags are listed: {flags:?}"));
    }
    if flags.len() != 7 {
        return Err(format!("expected 7 flags, got {}: {flags:?}", flags.len()));
    }
    Ok(())
}

/// #14086: a `--a, --b, --c` line refers to flags defined elsewhere in
/// the body. It must neither define its first member as a valueless
/// switch nor shadow the real definition that follows.
#[test]
fn a_flag_reference_list_defines_nothing() -> Result<(), String> {
    let body = "Do a thing.\n\nUsage: ripr thing [--root PATH]\n\nFirst options:\n  --mode MODE      A mode.\n  --root, --label, --out\n                   As for the other one.\n\nSecond options:\n  --root PATH      Workspace root.\n  --label LABEL    Repeatable label.\n  --help, -h       Print this help.\n";
    let flags = flags_for("thing", body);
    let root = flag(&flags, "--root")?;
    if !root.takes_value {
        return Err(format!("the list shadowed --root PATH: {root:?}"));
    }
    let label = flag(&flags, "--label")?;
    if !label.takes_value || !label.repeatable {
        return Err(format!("--label keeps its own row: {label:?}"));
    }
    if flag(&flags, "--mode")?.repeatable {
        return Err("the list's description leaked into --mode".to_string());
    }
    // `--out` has no defining row, so it is not invented; `--help, -h`
    // is one flag with a short form, not a list.
    if flags.iter().any(|flag| flag.name == "--out") {
        return Err(format!("--out was invented from the list: {flags:?}"));
    }
    if flag(&flags, "--help")?.takes_value {
        return Err("--help is a switch".to_string());
    }
    Ok(())
}

#[test]
fn the_gate_body_reports_value_taking_flags_as_such() -> Result<(), String> {
    let body = crate::cli::help::help_text_for("gate check").ok_or("gate check has a body")?;
    let flags = flags_for("gate check", body);
    for name in [
        "--base",
        "--mode",
        "--root",
        "--gap-ledger",
        "--agent-verify",
        "--out-md",
    ] {
        if !flag(&flags, name)?.takes_value {
            return Err(format!("gate {name} takes a value: {flags:?}"));
        }
    }
    if !flag(&flags, "--label")?.repeatable {
        return Err("gate --label is repeatable".to_string());
    }
    Ok(())
}

#[test]
fn spelled_out_alternatives_are_a_value_and_its_closed_set() -> Result<(), String> {
    let body = "Usage: ripr demo --phase before|after [--loud]\n\nOptions:\n  --phase before|after\n                 Which phase to run.\n  --loud         Say more. Use a|b carefully.\n  --out PATH|-   Output path.\n";
    let flags = flags_for("demo", body);
    let phase = flag(&flags, "--phase")?;
    assert!(phase.takes_value, "{phase:?}");
    assert_eq!(phase.values, vec!["before", "after"]);
    // Prose that starts the description is not a value set, and neither
    // is an uppercase placeholder that offers `-`.
    let loud = flag(&flags, "--loud")?;
    assert!(!loud.takes_value && loud.values.is_empty(), "{loud:?}");
    let out = flag(&flags, "--out")?;
    assert!(out.takes_value && out.values.is_empty(), "{out:?}");
    for token in ["a", "a|", "|a", "A|b", "a|B", "a b", "-a|b", "a||b"] {
        assert!(!is_literal_alternatives(token), "{token}");
    }
    Ok(())
}

#[test]
fn closed_values_come_from_typed_owners_only() -> Result<(), String> {
    let check = flags_for("check", BODY);
    let format = flag(&check, "--format")?;
    let expected: Vec<String> = crate::OutputFormat::accepted_cli_names()
        .into_iter()
        .map(str::to_string)
        .collect();
    if format.values != expected {
        return Err(format!("check --format values: {:?}", format.values));
    }
    let thing = flags_for("thing", BODY);
    if !flag(&thing, "--format")?.values.is_empty() {
        return Err("an unknown command gets no invented value set".to_string());
    }
    Ok(())
}

#[test]
fn production_bodies_yield_the_documented_flags() -> Result<(), String> {
    let body = crate::cli::help::help_text_for("check").ok_or("check has a help body")?;
    let flags = flags_for("check", body);
    for (name, takes_value, repeatable, env) in [
        ("--root", true, false, None),
        ("--base", true, false, None),
        ("--path", true, true, None),
        ("--exclude", true, true, None),
        ("--worktree", false, false, None),
        ("--quiet", false, false, Some("RIPR_QUIET")),
        ("--timeout", true, false, Some("RIPR_CHECK_TIMEOUT")),
    ] {
        let parsed = flag(&flags, name)?;
        if parsed.takes_value != takes_value || parsed.repeatable != repeatable || parsed.env != env
        {
            return Err(format!("check {name}: {parsed:?}"));
        }
    }
    let mode = flag(&flags, "--mode")?;
    if mode.values != ["instant", "draft", "fast", "deep", "ready"] {
        return Err(format!("check --mode values: {:?}", mode.values));
    }
    Ok(())
}
