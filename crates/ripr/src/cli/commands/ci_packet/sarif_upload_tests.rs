use super::{OMITTED_EXPOSED_PROPERTY, OMITTED_PROPERTY, Omitted, judged_only};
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
fn unjudged_and_exposed_findings_leave_the_upload_and_gaps_stay() -> Result<(), String> {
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
    assert_eq!(
        omitted,
        Omitted {
            unjudged: 3,
            exposed: 1
        }
    );
    let document: Value = serde_json::from_str(&text).map_err(|err| err.to_string())?;
    assert_eq!(
        rules(&document),
        [
            "ripr.finding.weakly_exposed",
            "ripr.finding.no_static_path",
            "ripr.finding.reachable_unrevealed",
        ]
    );
    let properties = &document["runs"][0]["properties"];
    assert_eq!(properties[OMITTED_PROPERTY], json!(3));
    assert_eq!(properties[OMITTED_EXPOSED_PROPERTY], json!(1));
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
    assert_eq!(omitted, Omitted::default());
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
    assert_eq!(
        document["runs"][0]["properties"][OMITTED_EXPOSED_PROPERTY],
        json!(0)
    );
    Ok(())
}

/// #18963: one line can carry a gap from one probe and an `exposed` reading
/// from another. Only the gap is uploaded, and a file whose findings are all
/// `exposed` uploads no result, so code scanning has nothing to comment on.
#[test]
fn a_mixed_line_uploads_only_the_gap_and_an_all_exposed_file_uploads_nothing() -> Result<(), String>
{
    let mixed = json!({
        "version": "2.1.0",
        "runs": [{"results": [
            result("ripr.finding.weakly_exposed", 257),
            result("ripr.finding.exposed", 257),
        ]}],
    });
    let (text, omitted) = judged_only(&mixed.to_string())?;
    assert_eq!(
        omitted,
        Omitted {
            unjudged: 0,
            exposed: 1
        }
    );
    let document: Value = serde_json::from_str(&text).map_err(|err| err.to_string())?;
    assert_eq!(rules(&document), ["ripr.finding.weakly_exposed"]);

    let covered = json!({
        "version": "2.1.0",
        "runs": [{"results": [
            result("ripr.finding.exposed", 10),
            result("ripr.finding.exposed", 20),
        ]}],
    });
    let (text, omitted) = judged_only(&covered.to_string())?;
    assert_eq!(omitted.exposed, 2);
    let document: Value = serde_json::from_str(&text).map_err(|err| err.to_string())?;
    assert!(rules(&document).is_empty(), "{text}");
    assert_eq!(
        document["runs"][0]["properties"][OMITTED_EXPOSED_PROPERTY],
        json!(2)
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
