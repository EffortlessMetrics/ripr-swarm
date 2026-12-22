//! #17795: a weak Python preview finding with no concrete missing
//! discriminator still carries the producer's repair placement (suggested
//! test, verify command) and missing-check guidance. Human and JSON print
//! them; the agent, GitHub and SARIF formats must carry the same facts from
//! the one shared route projection, while the agent `missing=` field stays
//! limited to concrete discriminators.
//!
//! Every format runs on the same checked-in fixture and is compared with the
//! JSON `repair_placement`, the producer-owned reference. Two controls bound
//! the change: a repair-card finding keeps its card (the route adds only the
//! agent `place=` line and keeps the concrete `missing=`), and a
//! static-limited finding gets no route on any format.

#![cfg(all(feature = "lang-python", not(windows)))]

use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

fn ripr(args: &[&str]) -> Result<String, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    // `check` exits non-zero when findings remain; only stdout matters here.
    String::from_utf8(output.stdout).map_err(|error| format!("utf-8 stdout: {error}"))
}

fn check(name: &str, format: &str) -> Result<String, String> {
    let dir = fixture(name);
    let root = dir.join("input");
    let diff = dir.join("diff.patch");
    ripr(&[
        "check",
        "--root",
        root.to_str().ok_or("root path")?,
        "--diff",
        diff.to_str().ok_or("diff path")?,
        "--format",
        format,
    ])
}

fn explain(name: &str, id: &str) -> Result<String, String> {
    let dir = fixture(name);
    let root = dir.join("input");
    let diff = dir.join("diff.patch");
    ripr(&[
        "explain",
        "--root",
        root.to_str().ok_or("root path")?,
        "--diff",
        diff.to_str().ok_or("diff path")?,
        "--format",
        "agent",
        id,
    ])
}

fn only_finding(name: &str) -> Result<Value, String> {
    let json: Value = serde_json::from_str(&check(name, "json")?)
        .map_err(|error| format!("check json: {error}"))?;
    let findings = json["findings"].as_array().ok_or("findings array")?;
    match findings.as_slice() {
        [finding] => Ok(finding.clone()),
        other => Err(format!("{name}: expected one finding, got {}", other.len())),
    }
}

fn line_with<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    text.lines().find(|line| line.starts_with(prefix))
}

fn sarif_result(name: &str) -> Result<Value, String> {
    let sarif: Value = serde_json::from_str(&check(name, "sarif")?)
        .map_err(|error| format!("sarif json: {error}"))?;
    let results = sarif["runs"][0]["results"]
        .as_array()
        .ok_or("sarif results")?;
    match results.as_slice() {
        [result] => Ok(result.clone()),
        other => Err(format!(
            "{name}: expected one SARIF result, got {}",
            other.len()
        )),
    }
}

#[test]
fn cardless_weak_python_finding_carries_the_same_route_on_every_format() -> Result<(), String> {
    let name = "python_assertion_helper_wrong_field";
    let finding = only_finding(name)?;
    // Fixture construction: the subject this test is about.
    assert_eq!(finding["classification"], "weakly_exposed");
    assert_eq!(finding["language_status"], "preview");
    let discriminators = finding["activation"]["missing_discriminators"]
        .as_array()
        .map_or(0, Vec::len);
    assert_eq!(discriminators, 0, "the fixture must name no discriminator");
    assert!(finding.get("python_repair_card").is_none());
    let placement = &finding["repair_placement"];
    let node = placement["suggested_test_node_id"]
        .as_str()
        .ok_or("JSON names a test node")?;
    let file = placement["suggested_test_file"]
        .as_str()
        .ok_or("test file")?;
    let test_name = placement["suggested_test_name"]
        .as_str()
        .ok_or("test name")?;
    let verify = placement["verify_command"]
        .as_str()
        .ok_or("verify command")?;
    let confidence = placement["verify_command_confidence"]
        .as_str()
        .ok_or("verify confidence")?;
    let missing = finding["missing"][0].as_str().ok_or("JSON missing text")?;
    let id = finding["id"].as_str().ok_or("finding id")?;

    // Human names the same route (the reference the other formats follow).
    let human = check(name, "human")?;
    assert!(human.contains(&format!("Test node: {node}")), "{human}");
    assert!(human.contains("Missing check: "), "{human}");

    // Agent check (#18397): the finding prints a record without `missing=`
    // (no concrete discriminator, #13594), followed by the same route; its
    // `next=` drill-in is the explain record below.
    let check_agent = check(name, "agent")?;
    let check_record = line_with(&check_agent, "weakly_exposed|").ok_or("check agent record")?;
    assert!(!check_record.contains("missing="), "{check_agent}");
    assert!(
        check_record.ends_with(&format!("|id={id}")),
        "{check_agent}"
    );
    let check_place = line_with(&check_agent, "place=").ok_or("check place= line")?;
    assert!(
        check_place.starts_with(&format!("place={node}|run=(cd -P -- ")),
        "{check_place}"
    );
    let next = line_with(&check_agent, "next=ripr explain ").ok_or("check next= drill-in")?;
    assert!(next.ends_with(&format!("--format agent {id}")), "{next}");

    // Agent explain: an `open=` terminal, the route on `place=`, the guidance
    // on `advice=`, and `missing=` still limited to a concrete value.
    let agent = explain(name, id)?;
    let record = line_with(&agent, "weakly_exposed|").ok_or("explain record")?;
    assert!(record.contains("|missing=-|"), "{agent}");
    let place = line_with(&agent, "place=").ok_or("place= line")?;
    assert!(
        place.starts_with(&format!("place={node}|run=(cd -P -- ")),
        "{place}"
    );
    assert!(
        place.ends_with(&format!(" && {verify})|confidence={confidence}")),
        "{place}"
    );
    let advice = line_with(&agent, "advice=").ok_or("advice= line")?;
    assert_eq!(
        advice,
        format!(
            "advice={}",
            missing.split_whitespace().collect::<Vec<_>>().join(" ")
        )
    );
    assert!(line_with(&agent, "open=").is_some(), "{agent}");
    assert!(
        !agent.contains("no test-side gap is offered"),
        "the stop must not deny the route human prints: {agent}"
    );

    // GitHub: the route instead of only the generic fallback.
    let github = check(name, "github")?;
    assert!(
        github.contains("Python repair route: missing check: "),
        "{github}"
    );
    assert!(
        github.contains(&format!(
            "strengthen `{test_name}` in `{file}`; verify `{verify}`"
        )),
        "{github}"
    );

    // SARIF: the message leads with the missing check and names the test;
    // the properties carry the JSON placement facts.
    let result = sarif_result(name)?;
    let message = result["message"]["text"].as_str().ok_or("SARIF message")?;
    assert!(message.starts_with("Missing check: "), "{message}");
    assert!(
        message.contains(&format!("Suggested test: `{node}`; verify `{verify}`")),
        "{message}"
    );
    let route = &result["properties"]["python_repair_route"];
    assert_eq!(route["suggested_location"]["pytest_node_id"], node);
    assert_eq!(route["suggested_location"]["test_file"], file);
    assert_eq!(route["suggested_location"]["test_name"], test_name);
    assert_eq!(route["verify"]["command"], verify);
    assert_eq!(route["verify"]["confidence"], confidence);
    assert_eq!(route["missing_check"], missing);
    assert_eq!(route["repair_card_present"], false);
    assert_eq!(route["repair_packet_ready"], false);
    Ok(())
}

#[test]
fn repair_card_finding_keeps_its_card_and_concrete_missing_value() -> Result<(), String> {
    let name = "python_boundary_gap";
    let finding = only_finding(name)?;
    assert!(
        finding.get("python_repair_card").is_some(),
        "control needs a card"
    );
    let node = finding["repair_placement"]["suggested_test_node_id"]
        .as_str()
        .ok_or("test node")?;
    let value = finding["activation"]["missing_discriminators"][0]["value"]
        .as_str()
        .ok_or("discriminator value")?;
    let id = finding["id"].as_str().ok_or("finding id")?;

    let check_agent = check(name, "agent")?;
    assert!(
        check_agent.contains(&format!("|missing={value}|")),
        "{check_agent}"
    );
    let place = line_with(&check_agent, "place=").ok_or("check place= line")?;
    assert!(place.starts_with(&format!("place={node}|run=")), "{place}");

    let agent = explain(name, id)?;
    assert!(agent.contains(&format!("|missing={value}|")), "{agent}");
    assert!(line_with(&agent, "place=").is_some(), "{agent}");
    // A concrete discriminator needs no prose advice line.
    assert!(line_with(&agent, "advice=").is_none(), "{agent}");

    let result = sarif_result(name)?;
    assert!(result["properties"].get("python_repair_card").is_some());
    assert!(result["properties"].get("python_repair_route").is_none());
    let github = check(name, "github")?;
    assert!(github.contains("Python repair card: "), "{github}");
    assert!(!github.contains("Python repair route:"), "{github}");
    Ok(())
}

#[test]
fn static_limited_finding_gets_no_route_on_any_format() -> Result<(), String> {
    let name = "python_adversarial_changed_sink_non_delta_operand";
    let finding = only_finding(name)?;
    assert!(
        finding["static_limit_kind"].is_string(),
        "control is static-limited"
    );
    let id = finding["id"].as_str().ok_or("finding id")?;

    let agent = explain(name, id)?;
    assert!(line_with(&agent, "place=").is_none(), "{agent}");
    assert!(line_with(&agent, "advice=").is_none(), "{agent}");
    assert!(line_with(&agent, "stop=").is_some(), "{agent}");
    let result = sarif_result(name)?;
    assert!(result["properties"].get("python_repair_route").is_none());
    assert!(!check(name, "github")?.contains("Python repair route:"));
    Ok(())
}
