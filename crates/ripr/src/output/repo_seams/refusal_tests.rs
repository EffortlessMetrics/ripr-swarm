#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
/// #14499: the hand-written refusal envelope escapes the message.
#[test]
fn refusal_json_escapes_the_message() -> Result<(), String> {
    let notice = crate::core_error::RefusalNotice {
        identity: "base_unresolvable",
        repair_route: "analysis/base-resolution",
        message: "quote \" backslash \\ newline \n tab \t".to_string(),
        remedy: crate::domain::RefusalRemedy::from_prose("no command"),
    };
    let value: serde_json::Value = serde_json::from_str(&super::render_refusal_json(&notice))
        .map_err(|err| err.to_string())?;
    assert_eq!(value["limitations"][0]["message"], notice.message.as_str());
    assert_eq!(value["run_status"], "refused");
    Ok(())
}
