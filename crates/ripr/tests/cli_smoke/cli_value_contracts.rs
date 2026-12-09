use super::run_ripr;
use std::process::Output;

fn assert_usage_error(output: Output, diagnostic: &str) {
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        format!("ripr: {diagnostic}\n")
    );
}

#[test]
fn misplaced_agent_pilot_preserves_usage_refusal_and_suggests_top_level() -> Result<(), String> {
    let accepted = "Accepted: start, brief, packet, card, stub, verify, verify-execute, receipt, status, review-summary, repair.";
    let hint = " `pilot` is a top-level command. Try `ripr pilot --root <dir>`.";
    for (token, suffix) in [("pilot", hint), ("other", "")] {
        let message = format!("unknown agent subcommand {token:?}. {accepted}{suffix}");
        assert_usage_error(run_ripr(&["agent", token, "--root", "."]), &message);

        let output = run_ripr(&["agent", token, "--root", ".", "--json"]);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            format!("ripr: {message}\n")
        );
        let document: serde_json::Value =
            serde_json::from_slice(&output.stdout).map_err(|err| format!("{err}: {output:?}"))?;
        assert_eq!(document["schema_version"], "0.1", "{document}");
        assert_eq!(document["status"], "refused", "{document}");
        assert_eq!(document["tool"], "ripr", "{document}");
        assert_eq!(document["error"]["code"], "unknown_value", "{document}");
        assert_eq!(document["error"]["token"], token, "{document}");
        assert_eq!(document["error"]["message"], message, "{document}");
        assert_eq!(
            document["error"].get("next"),
            Some(&serde_json::Value::Null),
            "{document}"
        );
    }
    Ok(())
}

#[test]
fn diff_format_errors_preserve_exit_and_suggestions() {
    for (value, diagnostic) in [
        (
            "xml",
            "unknown diff format \"xml\". Accepted: human, text, md, markdown, json.",
        ),
        (
            "jsonn",
            "unknown diff format \"jsonn\". Did you mean `json`? Accepted: human, text, md, markdown, json.",
        ),
    ] {
        assert_usage_error(run_ripr(&["diff", "--format", value]), diagnostic);
    }
    assert_usage_error(
        run_ripr(&["diff", "--format"]),
        "missing value for --format; pass a value right after it",
    );
}

#[test]
fn diff_format_aliases_reach_revision_validation() -> Result<(), String> {
    // A later, deterministic argv refusal proves each value reached the
    // parser without requiring a repository or doing analysis. `--help`
    // would bypass diff's parser and could falsely accept every spelling.
    for value in ["human", "text", "md", "markdown"] {
        assert_usage_error(
            run_ripr(&["diff", "--format", value, "--head", ""]),
            "diff --head requires a non-empty revision",
        );
    }
    // #14859: the JSON format reaches the same refusal, which then writes
    // the typed `cli_refusal` document beside the unchanged stderr.
    let json = run_ripr(&["diff", "--format", "json", "--head", ""]);
    assert_eq!(json.status.code(), Some(2), "{json:?}");
    assert_eq!(
        String::from_utf8_lossy(&json.stderr),
        "ripr: diff --head requires a non-empty revision\n"
    );
    let document: serde_json::Value =
        serde_json::from_slice(&json.stdout).map_err(|err| format!("{err}: {json:?}"))?;
    assert_eq!(document["error"]["code"], "missing_value", "{document}");
    assert_eq!(document["error"]["token"], "--head", "{document}");
    Ok(())
}

#[test]
fn explain_format_errors_list_aliases_and_suggest_near_misses() {
    for (value, diagnostic) in [
        (
            "xml",
            "unknown explain format \"xml\". Accepted: human, text, agent.",
        ),
        (
            "agen",
            "unknown explain format \"agen\". Did you mean `agent`? Accepted: human, text, agent.",
        ),
    ] {
        assert_usage_error(run_ripr(&["explain", "--format", value]), diagnostic);
    }
}

#[test]
fn explain_format_aliases_and_json_recovery_keep_their_contracts() {
    // A later parse error proves accepted spellings pass format validation;
    // --help would bypass that validation and could accept invalid values.
    for value in ["human", "text", "agent"] {
        assert_usage_error(
            run_ripr(&["explain", "--format", value, "--root"]),
            "missing value for --root; pass a value right after it",
        );
    }
    // #11584: an explicit JSON format request also gets the cli_refusal document.
    let refused = run_ripr(&["explain", "--format", "json"]);
    assert_eq!(refused.status.code(), Some(2), "{refused:?}");
    assert!(
        String::from_utf8_lossy(&refused.stdout).contains("\"status\": \"refused\""),
        "{refused:?}"
    );
    assert_eq!(
        String::from_utf8_lossy(&refused.stderr),
        "ripr: `ripr explain --format json` is not offered; use `ripr context --at <finding-id>` for the JSON packet, or `--format agent` for compact lines\n"
    );
    assert_usage_error(
        run_ripr(&["explain", "--format"]),
        "missing value for --format; pass a value right after it",
    );
}

#[test]
fn explain_format_help_names_the_existing_text_alias() {
    let output = run_ripr(&["explain", "--help"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(
        help.lines().any(|line| {
            line.starts_with("  --format F")
                && line.contains("human (default; text is an alias) or agent")
        }),
        "{help}"
    );
}

#[test]
fn pilot_format_help_agrees_with_accepted_values() -> Result<(), String> {
    let output = run_ripr(&["pilot", "--help"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    let help = String::from_utf8_lossy(&output.stdout);
    // A long usage form wraps at 80 columns onto indented continuation
    // lines (#17342), so read the `Usage:` line together with them.
    let usage = help
        .lines()
        .skip_while(|line| !line.starts_with("Usage:"))
        .enumerate()
        .take_while(|(index, line)| *index == 0 || line.starts_with(' '))
        .map(|(_, line)| line.trim())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(usage.contains("[--format FORMAT]"), "{help}");
    assert!(
        help.lines().any(|line| {
            line.starts_with("  --format FORMAT") && line.contains("human (default) or json")
        }),
        "{help}"
    );
    let max_seams =
        "--max-seams requires a positive integer; pass a whole number of 1 or more, got \"0\"";
    assert_usage_error(
        run_ripr(&["pilot", "--format", "human", "--max-seams", "0"]),
        max_seams,
    );
    // #11979: the JSON format is accepted and reaches the numeric parser,
    // whose refusal then writes the typed `cli_refusal` document.
    let json = run_ripr(&["pilot", "--format", "json", "--max-seams", "0"]);
    assert_eq!(json.status.code(), Some(2), "{json:?}");
    assert_eq!(
        String::from_utf8_lossy(&json.stderr),
        format!("ripr: {max_seams}\n")
    );
    let document: serde_json::Value =
        serde_json::from_slice(&json.stdout).map_err(|err| format!("{err}: {json:?}"))?;
    assert_eq!(document["error"]["code"], "invalid_value", "{document}");
    assert_eq!(document["error"]["token"], "0", "{document}");
    assert_usage_error(
        run_ripr(&["pilot", "--format", "jsonn"]),
        "unknown format \"jsonn\". Did you mean `json`? Accepted: human, json.",
    );
    Ok(())
}

#[test]
fn doctor_profile_help_agrees_with_accepted_values() {
    let output = run_ripr(&["doctor", "--help"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(
        help.lines().any(|line| {
            line.starts_with("  --profile NAME") && line.contains("analysis (default")
        }),
        "{help}"
    );
    assert!(
        help.contains("or source-build (prerequisites for"),
        "{help}"
    );
    for value in ["analysis", "source-build"] {
        assert_usage_error(
            run_ripr(&["doctor", "--profile", value, "--root"]),
            "missing value for --root; pass a value right after it",
        );
    }
    assert_usage_error(
        run_ripr(&["doctor", "--profile", "foo"]),
        "unknown doctor profile \"foo\". Accepted: analysis, source-build.",
    );
    assert_usage_error(
        run_ripr(&["doctor", "--profile"]),
        "missing value for --profile; pass a value right after it",
    );
}
