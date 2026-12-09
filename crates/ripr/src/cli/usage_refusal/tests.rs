#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
use super::*;

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

#[test]
fn json_request_is_explicit_json_or_a_json_format() {
    for yes in [
        &["ripr", "check", "--json"][..],
        &["ripr", "check", "--format", "json"],
        &["ripr", "check", "--format=json-compact"],
        &["ripr", "check", "--format", "json-terse"],
        &["ripr", "check", "--format", "check-findings-json"],
        &["ripr", "check", "--format", "agent-seam-packets-json"],
        &["ripr", "--json", "chekc"],
    ] {
        assert!(json_requested(&args(yes)), "{yes:?}");
    }
    for no in [
        &["ripr", "check"][..],
        &["ripr", "check", "--format", "human"],
        &["ripr", "check", "--format", "sarif"],
        &["ripr", "check", "--format", "badge-shields"],
        &["ripr", "check", "--format", "yaml-json"],
        &["ripr", "check", "--format"],
        &["ripr", "check", "--formatjson"],
    ] {
        assert!(!json_requested(&args(no)), "{no:?}");
    }
}

#[test]
fn document_requires_the_noted_message_to_be_the_escaped_failure() {
    let message = "unknown command \"chekc\". Run `ripr --help`.";
    reset();
    note_unknown_command("chekc", message);
    let other = CommandError::Failure("some other failure".to_string());
    assert_eq!(document_for(&args(&["ripr", "--json"]), &other), None);

    // No JSON request: nothing is written, and the note is consumed.
    note_unknown_command("chekc", message);
    let same = CommandError::Failure(message.to_string());
    assert_eq!(document_for(&args(&["ripr", "chekc"]), &same), None);

    note_unknown_command("chekc", message);
    let document = document_for(&args(&["ripr", "chekc", "--json"]), &same);
    assert!(document.is_some_and(|text| text.contains("\"unknown_command\"")));
    // The note is consumed: a second failure cannot reuse it.
    assert_eq!(document_for(&args(&["ripr", "--json"]), &same), None);
}

#[test]
fn value_refusals_name_the_two_word_help_route_from_argv() -> Result<(), String> {
    let message = "missing value for --attempt; pass a value right after it";
    reset();
    note_missing_value("--attempt", message);
    let failure = CommandError::Failure(message.to_string());
    let document = document_for(
        &args(&["ripr", "agent", "status", "--json", "--attempt"]),
        &failure,
    )
    .ok_or("a JSON-requested missing value must write a document")?;
    let value: serde_json::Value =
        serde_json::from_str(&document).map_err(|err| err.to_string())?;
    assert_eq!(value["error"]["code"], CODE_MISSING_VALUE);
    assert_eq!(value["error"]["token"], "--attempt");
    assert_eq!(
        value["error"]["next"]["command"],
        "ripr agent status --help"
    );

    // A second word without its own help falls back to the command.
    note_missing_value("--attempt", message);
    let document = document_for(&args(&["ripr", "status", "nosuch", "--json"]), &failure)
        .ok_or("the fallback still writes a document")?;
    assert!(document.contains("\"ripr status --help\""), "{document}");

    // The global verbosity flag between command words is not a word.
    for verbose in ["-v", "--verbose"] {
        note_missing_value("--attempt", message);
        let document = document_for(
            &args(&["ripr", "agent", verbose, "status", "--json", "--attempt"]),
            &failure,
        )
        .ok_or("a verbose run still writes a document")?;
        assert!(
            document.contains("\"ripr agent status --help\""),
            "{verbose}: {document}"
        );
    }
    Ok(())
}

#[test]
fn an_empty_invalid_value_carries_no_token() -> Result<(), String> {
    let message = "--top requires a positive integer; pass a whole number of 1 or more, got \"\"";
    reset();
    note_invalid_value("", message);
    let failure = CommandError::Failure(message.to_string());
    let document = document_for(&args(&["ripr", "swarm", "queue", "--json"]), &failure)
        .ok_or("a JSON-requested invalid value must write a document")?;
    let value: serde_json::Value =
        serde_json::from_str(&document).map_err(|err| err.to_string())?;
    assert_eq!(value["error"]["code"], CODE_INVALID_VALUE);
    assert!(value["error"].get("token").is_none(), "{value}");
    Ok(())
}

/// #15985: `ripr "" --json` used to publish `"token": ""`, which the
/// refusal schema rejects (`minLength: 1`). The empty name carries none.
#[test]
fn an_empty_command_name_publishes_no_token() -> Result<(), String> {
    reset();
    let message = "the command name is empty. Run `ripr --help`.";
    note_unknown_command("", message);
    let error = CommandError::Failure(message.to_string());
    let document = document_for(&args(&["ripr", "", "--json"]), &error)
        .ok_or("a JSON-requested unknown command must write a document")?;
    let value: serde_json::Value =
        serde_json::from_str(&document).map_err(|err| err.to_string())?;
    assert_eq!(value["error"]["code"], CODE_UNKNOWN_COMMAND);
    assert!(value["error"].get("token").is_none(), "{value}");
    Ok(())
}

#[test]
fn decision_exits_never_become_usage_documents() {
    reset();
    note_unknown_command("x", "unknown command \"x\".");
    let decision = CommandError::Decision("unknown command \"x\".".to_string());
    assert_eq!(document_for(&args(&["ripr", "--json"]), &decision), None);
}
