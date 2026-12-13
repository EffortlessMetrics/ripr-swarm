use super::{OMITTED_PROPERTY, judged_only};
use serde_json::{Value, json};

fn result(rule: &str, line: u64) -> Value {
    json!({
        "ruleId": rule,
        "level": "note",
        "message": {"text": format!("{rule} at {line}")},
        "locations": [{"physicalLocation": {"artifactLocation": {"uri": "src/lib.rs"}, "region": {"startLine": line}}}],
    })
}

fn rules(document: &Value) -> Vec<String> {
    document["runs"][0]["results"]
        .as_array()
        .map(|results| {
            results
                .iter()
                .filter_map(|result| result["ruleId"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn unjudged_findings_leave_the_upload_and_judged_ones_stay() -> Result<(), String> {
    let sarif = json!({
        "version": "2.1.0",
        "runs": [{
            "tool": {"driver": {"name": "ripr"}},
            "results": [
                result("ripr.finding.static_unknown", 473),
                result("ripr.finding.weakly_exposed", 480),
                result("ripr.finding.infection_unknown", 214),
                result("ripr.finding.propagation_unknown", 215),
                result("ripr.finding.no_static_path", 216),
                result("ripr.finding.reachable_unrevealed", 217),
                result("ripr.finding.exposed", 218),
            ],
            "properties": {"existing": true},
        }],
    });
    let (text, omitted) = judged_only(&sarif.to_string())?;
    assert_eq!(omitted, 3);
    let document: Value = serde_json::from_str(&text).map_err(|err| err.to_string())?;
    assert_eq!(
        rules(&document),
        [
            "ripr.finding.weakly_exposed",
            "ripr.finding.no_static_path",
            "ripr.finding.reachable_unrevealed",
            "ripr.finding.exposed",
        ]
    );
    let properties = &document["runs"][0]["properties"];
    assert_eq!(properties[OMITTED_PROPERTY], json!(3));
    assert_eq!(properties["existing"], json!(true), "{properties}");
    assert_eq!(document["runs"][0]["tool"], sarif["runs"][0]["tool"]);
    assert!(text.ends_with("}\n"));
    Ok(())
}

#[test]
fn a_judged_only_file_is_kept_and_states_zero() -> Result<(), String> {
    let sarif = json!({
        "version": "2.1.0",
        "runs": [{"results": [result("ripr.finding.weakly_exposed", 1)]}, {"results": []}],
    });
    let (text, omitted) = judged_only(&sarif.to_string())?;
    assert_eq!(omitted, 0);
    let document: Value = serde_json::from_str(&text).map_err(|err| err.to_string())?;
    assert_eq!(rules(&document), ["ripr.finding.weakly_exposed"]);
    assert_eq!(
        document["runs"][0]["properties"][OMITTED_PROPERTY],
        json!(0)
    );
    assert_eq!(
        document["runs"][1]["properties"][OMITTED_PROPERTY],
        json!(0)
    );
    Ok(())
}

#[test]
fn a_file_that_is_not_sarif_is_refused() -> Result<(), String> {
    for (input, reason) in [
        ("{bad", "not valid JSON"),
        ("{}", "no `runs` array"),
        (r#"{"runs": [1]}"#, "run is not an object"),
        (
            r#"{"runs": [{"properties": 1}]}"#,
            "`properties` is not an object",
        ),
    ] {
        match judged_only(input) {
            Ok(_) => return Err(format!("{input} was accepted")),
            Err(err) => assert!(err.contains(reason), "{input}: {err}"),
        }
    }
    Ok(())
}
