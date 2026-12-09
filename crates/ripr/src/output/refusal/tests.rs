#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::*;

#[test]
fn block_carries_status_and_error_beside_existing_keys() {
    let mut document = json!({ "schema_version": "0.2", "findings": [] });
    RefusalBlock::from_prose("base_unresolvable", "base is gone; run `ripr check --help`")
        .insert_into(&mut document);
    assert_eq!(document["schema_version"], "0.2");
    assert_eq!(document["status"], "refused");
    assert_eq!(document["error"]["code"], "base_unresolvable");
    assert_eq!(document["error"]["next"]["command"], "ripr check --help");
    assert_eq!(document["error"]["next"]["purpose"], PURPOSE_STATED_STEP);
    assert!(document["error"].get("token").is_none());
}

#[test]
fn prose_without_a_complete_command_yields_null_next() {
    for message in [
        "nothing to run here",
        "run `ripr check --base <ref>` after choosing a ref",
    ] {
        let block = RefusalBlock::from_prose("x", message);
        assert_eq!(block.next, None, "{message}");
        let mut document = json!({});
        block.insert_into(&mut document);
        assert_eq!(document["error"]["next"], Value::Null, "{message}");
    }
}

#[test]
fn cli_refusal_document_is_minimal_and_names_the_token_only_when_given() -> Result<(), String> {
    let mut block = RefusalBlock {
        code: "unknown_argument".to_string(),
        message: "unknown check argument \"--bogus\".".to_string(),
        token: Some("--bogus".to_string()),
        next: Some(RefusalNext {
            purpose: PURPOSE_LIST_ARGUMENTS,
            command: "ripr check --help --all".to_string(),
        }),
        disposition: None,
        choices: None,
    };
    let value: Value =
        serde_json::from_str(&block.render_cli_refusal()?).map_err(|error| error.to_string())?;
    let mut keys: Vec<&str> = value
        .as_object()
        .ok_or("document must be an object")?
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["error", "schema_version", "status", "tool"]);
    assert_eq!(value["schema_version"], "0.1");
    assert_eq!(value["error"]["token"], "--bogus");
    block.token = None;
    let value: Value =
        serde_json::from_str(&block.render_cli_refusal()?).map_err(|error| error.to_string())?;
    assert!(value["error"].get("token").is_none());
    assert!(value["error"].get("choices").is_none());
    Ok(())
}

/// #14980: a selection refusal's choices render with their full count,
/// and a PowerShell line only where PowerShell needs a different one.
#[test]
fn choices_render_total_items_and_only_a_differing_powershell_line() -> Result<(), String> {
    let block = RefusalBlock {
        code: "several_eligible_seams".to_string(),
        message: "no repair started; run one of the commands above".to_string(),
        token: None,
        next: None,
        disposition: Some("needs_selection"),
        choices: Some(RefusalChoices {
            total: 3,
            items: vec![
                RefusalChoice::new("plain".to_string(), "ripr repair a --root .".to_string()),
                RefusalChoice::new(
                    "apostrophe root".to_string(),
                    "ripr repair b --root '/tmp/it'\\''s'".to_string(),
                ),
            ],
        }),
    };
    let value: Value =
        serde_json::from_str(&block.render_cli_refusal()?).map_err(|error| error.to_string())?;
    let choices = &value["error"]["choices"];
    assert_eq!(choices["total"], 3);
    assert_eq!(choices["items"][0]["label"], "plain");
    assert_eq!(choices["items"][0]["command"], "ripr repair a --root .");
    assert!(choices["items"][0].get("powershell_command").is_none());
    let translated = choices["items"][1]["powershell_command"]
        .as_str()
        .ok_or("an apostrophe root needs a PowerShell line")?;
    assert_ne!(
        translated,
        choices["items"][1]["command"].as_str().unwrap_or_default()
    );
    assert_eq!(value["error"]["next"], Value::Null);
    Ok(())
}
