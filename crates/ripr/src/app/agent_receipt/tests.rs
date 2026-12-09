#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "app"))]
use super::*;

#[test]
fn receipt_verify_rejects_unsupported_schema_before_any_io() -> Result<(), String> {
    // The schema gate fires before path, artifact, or Git work, so an
    // unsupported document is rejected for one bounded reason even when
    // nothing else about the input could be read (#2922 PR B).
    for (case, document) in [
        ("missing schema_version", r#"{"tool":"ripr"}"#),
        ("older schema 0.1", r#"{"schema_version":"0.1"}"#),
        // A 0.2 verify document — canonical in every other way — is not
        // current evidence after the #3027 vocabulary correction; it is
        // rejected, never migrated.
        ("older schema 0.2", r#"{"schema_version":"0.2"}"#),
        ("newer schema", r#"{"schema_version":"9.9"}"#),
        ("non-string schema", r#"{"schema_version":2}"#),
    ] {
        match validate_agent_receipt_verify_json(Path::new("."), document) {
            Err(error) if error.contains("[unsupported_schema]") => {}
            Err(error) => {
                return Err(format!(
                    "{case}: expected [unsupported_schema], got a different rejection: {error}"
                ));
            }
            Ok(_) => {
                return Err(format!(
                    "{case}: unsupported verify schema must be rejected, not validated"
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn receipt_verify_malformed_json_stays_typed_malformed() -> Result<(), String> {
    match validate_agent_receipt_verify_json(Path::new("."), "{not json") {
        Err(error) if error.contains("[malformed]") => Ok(()),
        Err(error) => Err(format!("expected [malformed], got: {error}")),
        Ok(_) => Err("malformed verify JSON must be rejected".to_string()),
    }
}
