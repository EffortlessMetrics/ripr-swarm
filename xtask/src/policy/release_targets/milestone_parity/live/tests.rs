use super::*;

fn captured() -> Result<Value, String> {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/release-milestone-live/page.json"
    )))
    .map_err(|e| e.to_string())
}

// The archive contains one genuine page per connection. For a success
// control, declare a small population consisting of exactly the captured rows.
fn small_population() -> Result<Value, String> {
    let mut response = captured()?;
    for field in ["issues", "pullRequests"] {
        let connection = &mut response["data"]["repository"][field];
        connection["totalCount"] = json!(2);
        connection["pageInfo"]["hasNextPage"] = json!(false);
    }
    Ok(response)
}

#[test]
fn captured_pages_feed_normalized_comparator() -> Result<(), String> {
    let mut response = small_population()?;
    let snapshot = observe(|_, _| Ok(response.clone())).map_err(|e| e.detail)?;
    assert_eq!(snapshot["milestones"].as_array().map(Vec::len), Some(5));
    assert_eq!(snapshot["issues"].as_array().map(Vec::len), Some(2));
    assert_eq!(snapshot["pull_requests"].as_array().map(Vec::len), Some(2));
    let before = live_report(
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../policy/release-targets.toml"
        )),
        &snapshot,
    )?;
    assert!(
        before
            .findings
            .iter()
            .any(|finding| finding.code == "issue_unavailable")
    );
    for key in ["milestones", "issues", "pullRequests"] {
        response["data"]["repository"][key]["nodes"]
            .as_array_mut()
            .ok_or("nodes")?
            .reverse();
    }
    let reordered = observe(|_, _| Ok(response.clone())).map_err(|e| e.detail)?;
    let after = live_report(
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../policy/release-targets.toml"
        )),
        &reordered,
    )?;
    assert_eq!(before.markdown(), after.markdown());
    assert_eq!(
        serde_json::to_value(&before).ok(),
        serde_json::to_value(&after).ok()
    );
    Ok(())
}

#[test]
fn partial_pages_identity_and_api_failures_refuse_comparison() -> Result<(), String> {
    let mut case_variant = small_population()?;
    case_variant["data"]["repository"]["nameWithOwner"] = json!(REPOSITORY.to_ascii_uppercase());
    observe(|_, _| Ok(case_variant.clone())).map_err(|error| error.detail)?;
    case_variant["data"]["repository"]["id"] = json!("different");
    assert_eq!(
        observe(|_, _| Ok(case_variant.clone()))
            .err()
            .map(|error| error.kind),
        Some("repository_unavailable")
    );
    let archive = captured()?;
    let failed = observe(|_, cursor| {
        if cursor.is_some() {
            return Err(Unavailable::new("rate_limited", "capture interrupted"));
        }
        Ok(archive.clone())
    });
    assert_eq!(failed.err().map(|e| e.kind), Some("rate_limited"));
    for (pointer, value, reason) in [
        (
            "/data/repository/id",
            json!("different"),
            "repository_unavailable",
        ),
        (
            "/data/repository/nameWithOwner",
            json!("other/ripr-swarm"),
            "repository_unavailable",
        ),
        (
            "/data/repository/issues/nodes/0/id",
            Value::Null,
            "malformed_live_state",
        ),
        (
            "/data/repository/issues/totalCount",
            json!(3),
            "partial_observation",
        ),
        (
            "/data/repository/issues/nodes/0/labels/pageInfo/hasNextPage",
            json!(true),
            "partial_observation",
        ),
        (
            "/data/repository/pullRequests/nodes/0/closingIssuesReferences/pageInfo/hasNextPage",
            json!(true),
            "partial_observation",
        ),
    ] {
        let mut response = small_population()?;
        *response.pointer_mut(pointer).ok_or(pointer)? = value;
        assert_eq!(
            observe(|_, _| Ok(response.clone())).err().map(|e| e.kind),
            Some(reason),
            "{pointer}"
        );
    }
    let mut partial = small_population()?;
    partial["errors"] = json!([{"type":"FORBIDDEN"}]);
    assert_eq!(
        observe(|_, _| Ok(partial.clone()))
            .err()
            .map(|error| error.kind),
        Some("partial_observation")
    );
    Ok(())
}

#[test]
fn cursor_chain_preserves_tail_and_refuses_repeated_cursor() -> Result<(), String> {
    let archive = small_population()?;
    let issues = &archive["data"]["repository"]["issues"];
    let next_cursor = text(&issues["pageInfo"], "endCursor").map_err(|e| e.detail)?;
    let read = |stream: MilestoneStream, cursor: Option<&str>, repeat| {
        let mut response = archive.clone();
        if matches!(stream, MilestoneStream::Issues) {
            let conn = &mut response["data"]["repository"]["issues"];
            let index = match cursor {
                None => 0,
                Some(actual) if actual == next_cursor => 1,
                _ => return Err(malformed("wrong cursor forwarded")),
            };
            conn["nodes"] = json!([issues["nodes"][index]]);
            conn["pageInfo"]["hasNextPage"] = json!(repeat || index == 0);
        }
        Ok(response)
    };
    let snapshot = observe(|s, c| read(s, c, false)).map_err(|e| e.detail)?;
    assert_eq!(snapshot["pagination"]["issues"][0]["next_page"], json!(2));
    assert_eq!(
        snapshot["pagination"]["issues"][1]["ids"],
        json!([issues["nodes"][1]["number"]])
    );
    assert_eq!(
        observe(|s, c| read(s, c, true)).err().map(|e| e.kind),
        Some("partial_observation")
    );
    Ok(())
}

#[test]
fn live_normalization_distinguishes_clean_membership_from_drift() -> Result<(), String> {
    const MANIFEST: &str = r#"schema_version = "0.1"
non_claim = "no publication"
control_issue = 9000

[[release]]
version = "0.11.1"
milestone = "0.11.1 candidate"
goal_issue = 17
claim_blockers = []
proof_blockers = []
companions = []
conditional_issues = []
"#;
    let mut response = small_population()?;
    let repo = &mut response["data"]["repository"];
    let goal = &mut repo["issues"]["nodes"][0];
    goal["milestone"] = json!({"number":2});
    goal["labels"] =
        json!({"totalCount":1,"nodes":[{"name":"target/0.11.1"}],"pageInfo":{"hasNextPage":false}});
    let compare = |response: &Value| {
        let snapshot = observe(|_, _| Ok(response.clone())).map_err(|e| e.detail)?;
        live_report(MANIFEST, &snapshot)
    };
    let pr = &mut response["data"]["repository"]["pullRequests"]["nodes"][0];
    pr["milestone"] = json!({"number":2});
    pr["closingIssuesReferences"] = json!({
        "totalCount":1,"pageInfo":{"hasNextPage":false},
        "nodes":[{"number":17,"repository":{"id":REPOSITORY_ID,"nameWithOwner":REPOSITORY}}]
    });
    let clean = compare(&response)?;
    assert_eq!(
        clean.status,
        super::super::Status::InSync,
        "{}",
        clean.markdown()
    );
    let pr_path = "/data/repository/pullRequests/nodes/0";
    let pr = response.pointer_mut(pr_path).ok_or("missing PR")?;
    pr["milestone"] = Value::Null;
    let missing = compare(&response)?;
    assert_eq!(missing.findings.len(), 1);
    assert!(
        missing
            .findings
            .iter()
            .any(|f| f.code == "pull_request_milestone")
    );
    let reference_path =
        "/data/repository/pullRequests/nodes/0/closingIssuesReferences/nodes/0/repository";
    *response
        .pointer_mut(reference_path)
        .ok_or("missing reference")? = json!({"id":"foreign","nameWithOwner":"other/repo"});
    assert_eq!(compare(&response)?.status, super::super::Status::InSync);
    response
        .pointer_mut(reference_path)
        .ok_or("missing reference")?["id"] = json!(REPOSITORY_ID);
    assert_eq!(
        observe(|_, _| Ok(response.clone())).err().map(|e| e.kind),
        Some("repository_unavailable")
    );
    response
        .pointer_mut(reference_path)
        .ok_or("missing reference")?["nameWithOwner"] = json!(REPOSITORY);
    response["data"]["repository"]["issues"]["nodes"][0]["milestone"] = Value::Null;
    let drift = compare(&response)?;
    assert_eq!(drift.status, super::super::Status::Drift);
    response["data"]["repository"]["milestones"]["nodes"][1]["description"] =
        json!("Compatibility-preserving patch. Source: #3004. Completion authorizes publication.");
    assert!(
        compare(&response)?
            .findings
            .iter()
            .any(|finding| finding.code == "milestone_nonclaim")
    );
    Ok(())
}

#[test]
fn live_scope_excludes_only_the_packet_governed_release() -> Result<(), String> {
    let archive = small_population()?;
    let snapshot = observe(|_, _| Ok(archive.clone())).map_err(|e| e.detail)?;
    let manifest = r#"schema_version = "0.1"
non_claim = "no publication"
control_issue = 3013

[[release]]
version = "0.11.0"
milestone = "0.11.0 candidate"
goal_issue = 2379
claim_blockers = []
proof_blockers = []
companions = []
conditional_issues = []

[[release]]
version = "0.14.0"
milestone = "0.14.0 candidate"
goal_issue = 17
claim_blockers = []
proof_blockers = []
companions = []
conditional_issues = []
"#;
    let live = live_report(manifest, &snapshot)?;
    assert!(
        live.findings
            .iter()
            .any(|f| f.code == "milestone_missing" && f.detail.contains("0.14.0"))
    );
    assert!(
        !live
            .findings
            .iter()
            .any(|f| f.detail.contains("0.11.0") || f.detail.contains("#2379"))
    );
    let fixture = super::super::evaluate(manifest, &snapshot.to_string());
    assert!(
        fixture
            .findings
            .iter()
            .any(|f| f.code == "issue_unavailable" && f.detail.contains("#2379"))
    );
    Ok(())
}
