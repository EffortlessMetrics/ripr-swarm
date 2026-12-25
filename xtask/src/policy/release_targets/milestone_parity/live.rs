//! Observe complete repository connections before handing rows to the fixture comparator.
use std::collections::BTreeSet;

use super::{
    FIXTURE_SCHEMA_VERSION, RELEASE_TARGETS_MANIFEST_PATH, REPOSITORY, Report, Scope, Status,
    evaluate_scope, write_result,
};
use crate::release_authority::{LiveReader, MilestoneStream, Unavailable};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

#[derive(serde::Serialize)]
pub(super) struct ObservationIdentity {
    pub(super) repository_id: &'static str,
    pub(super) api: &'static str,
    pub(super) manifest_semantic_sha256: String,
    pub(super) observation_sha256: String,
}

const REPOSITORY_ID: &str = "R_kgDOSiSx0Q";
const PAGE_LIMIT: usize = 100;

fn malformed(detail: &str) -> Unavailable {
    Unavailable::new("malformed_live_state", detail)
}

fn identity(repo: &Value) -> Result<(), Unavailable> {
    if repo["id"].as_str() != Some(REPOSITORY_ID)
        || !repo["nameWithOwner"]
            .as_str()
            .is_some_and(|name| name.eq_ignore_ascii_case(REPOSITORY))
    {
        return Err(Unavailable::new(
            "repository_unavailable",
            "repository identity missing or different",
        ));
    }
    Ok(())
}

fn number(value: &Value) -> Result<u32, Unavailable> {
    value["number"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .filter(|&n| n > 0)
        .ok_or_else(|| malformed("missing positive object number"))
}

fn text<'a>(row: &'a Value, key: &str) -> Result<&'a str, Unavailable> {
    row[key]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| malformed(key))
}

fn nested(connection: &Value) -> Result<&Vec<Value>, Unavailable> {
    let nodes = connection["nodes"]
        .as_array()
        .ok_or_else(|| malformed("missing nested nodes"))?;
    if connection["pageInfo"]["hasNextPage"].as_bool() != Some(false)
        || connection["totalCount"].as_u64() != Some(nodes.len() as u64)
    {
        return Err(Unavailable::new(
            "partial_observation",
            "nested connection incomplete",
        ));
    }
    Ok(nodes)
}

fn normalize(stream: MilestoneStream, row: &Value) -> Result<Value, Unavailable> {
    let n = number(row)?;
    if matches!(stream, MilestoneStream::Milestones) {
        let description = match row.get("description") {
            Some(Value::Null) => "",
            Some(Value::String(s)) => s,
            _ => return Err(malformed("missing description")),
        };
        let title = text(row, "title")?;
        // #3013 records these three descriptions as carrying the canonical
        // nonclaim. Only strip the exact approved prefix for its own title.
        let prefix = match title {
            "0.11.1 candidate" => Some("Compatibility-preserving patch. Source: #3004. "),
            "0.12.0 candidate" => Some("One durable repair transaction. Source: #3005. "),
            "0.13.0 candidate" => Some("Agent-native LSP. Source: #3006. "),
            _ => None,
        };
        let description = prefix
            .and_then(|prefix| description.strip_prefix(prefix))
            .unwrap_or(description);
        return Ok(json!({"number":n,"title":title,"description":description}));
    }
    let milestone = match row.get("milestone") {
        Some(Value::Null) => None,
        Some(value) => Some(number(value)?),
        None => return Err(malformed("missing milestone field")),
    };
    let closed = row["closed"]
        .as_bool()
        .ok_or_else(|| malformed("missing closed state"))?;
    let mut result = json!({"number":n,"closed":closed,"milestone":milestone});
    match stream {
        MilestoneStream::Issues => {
            let nodes = nested(&row["labels"])?;
            let labels = nodes
                .iter()
                .map(|node| text(node, "name"))
                .collect::<Result<BTreeSet<_>, _>>()?;
            if labels.len() != nodes.len() {
                return Err(malformed("duplicate label"));
            }
            result["labels"] = json!(labels);
        }
        MilestoneStream::OpenPullRequests => {
            if closed {
                return Err(malformed("closed pull request in open connection"));
            }
            let mut closes = BTreeSet::new();
            let mut references = BTreeSet::new();
            for node in nested(&row["closingIssuesReferences"])? {
                let repo = &node["repository"];
                let id = text(repo, "id")?;
                let name = text(repo, "nameWithOwner")?;
                let issue = number(node)?;
                if !references.insert((id, issue)) {
                    return Err(malformed("duplicate closing issue reference"));
                }
                if id == REPOSITORY_ID || name.eq_ignore_ascii_case(REPOSITORY) {
                    identity(repo)?;
                    closes.insert(issue);
                }
            }
            result["closes"] = json!(closes);
        }
        MilestoneStream::Milestones => {}
    }
    Ok(result)
}

fn observe(
    mut read: impl FnMut(MilestoneStream, Option<&str>) -> Result<Value, Unavailable>,
) -> Result<Value, Unavailable> {
    let mut snapshot = json!({"schema_version":FIXTURE_SCHEMA_VERSION,"repository":REPOSITORY,"complete":true,"pagination":{}});
    let mut object_ids = BTreeSet::new();
    for (stream, key) in [
        (MilestoneStream::Milestones, "milestones"),
        (MilestoneStream::Issues, "issues"),
        (MilestoneStream::OpenPullRequests, "pull_requests"),
    ] {
        let mut rows = Vec::new();
        let mut pages = Vec::new();
        let mut cursors = BTreeSet::new();
        let mut cursor = None::<String>;
        let mut total = None;
        for page in 1..=PAGE_LIMIT {
            let response = read(stream, cursor.as_deref())?;
            if response
                .get("errors")
                .is_some_and(|v| !v.as_array().is_some_and(Vec::is_empty))
            {
                return Err(Unavailable::new(
                    "partial_observation",
                    "GraphQL reported errors",
                ));
            }
            let repo = &response["data"]["repository"];
            identity(repo)?;
            let connection = &repo[stream.field()];
            let count = connection["totalCount"]
                .as_u64()
                .ok_or_else(|| malformed("missing totalCount"))?;
            if total
                .replace(count)
                .is_some_and(|previous| previous != count)
            {
                return Err(Unavailable::new(
                    "partial_observation",
                    "connection count changed",
                ));
            }
            let more = connection["pageInfo"]["hasNextPage"]
                .as_bool()
                .ok_or_else(|| malformed("missing hasNextPage"))?;
            let nodes = connection["nodes"]
                .as_array()
                .ok_or_else(|| malformed("missing nodes"))?;
            let mut ids = Vec::new();
            for node in nodes {
                if !object_ids.insert(text(node, "id")?.to_owned()) {
                    return Err(malformed("duplicate node identity"));
                }
                ids.push(number(node)?);
                rows.push(normalize(stream, node)?);
            }
            pages.push(json!({"page":page,"next_page":more.then_some(page+1),"ids":ids}));
            if !more {
                if count != rows.len() as u64 {
                    return Err(Unavailable::new(
                        "partial_observation",
                        "terminal count mismatch",
                    ));
                }
                break;
            }
            let end = text(&connection["pageInfo"], "endCursor")?.to_owned();
            if nodes.is_empty() || page == PAGE_LIMIT || !cursors.insert(end.clone()) {
                return Err(Unavailable::new(
                    "partial_observation",
                    "page bound or invalid continuation",
                ));
            }
            cursor = Some(end);
        }
        snapshot[key] = json!(rows);
        snapshot["pagination"][key] = json!(pages);
    }
    Ok(snapshot)
}

fn live_report(manifest: &str, snapshot: &Value) -> Result<Report, String> {
    let mut report = evaluate_scope(manifest, &snapshot.to_string(), Scope::Live);
    let parsed: toml::Value =
        toml::from_str(manifest).map_err(|e| format!("invalid manifest: {e}"))?;
    let semantic = serde_json::to_vec(&parsed).map_err(|e| e.to_string())?;
    let mut observation = serde_json::Map::new();
    for field in ["milestones", "issues", "pull_requests"] {
        let mut rows = snapshot[field]
            .as_array()
            .ok_or("missing normalized rows")?
            .clone();
        rows.sort_by_key(|row| row["number"].as_u64());
        observation.insert(field.to_string(), Value::Array(rows));
    }
    report.live = Some(ObservationIdentity {
        repository_id: REPOSITORY_ID,
        api: "github_graphql_v4",
        manifest_semantic_sha256: format!("{:x}", Sha256::digest(semantic)),
        observation_sha256: format!(
            "{:x}",
            Sha256::digest(Value::Object(observation).to_string())
        ),
    });
    report.evidence = "github_api";
    Ok(report)
}

pub(crate) fn check_live() -> Result<(), String> {
    let mut report = Report::new();
    match std::fs::read_to_string(RELEASE_TARGETS_MANIFEST_PATH) {
        Err(error) => report.finding("manifest_unreadable", error.to_string()),
        Ok(manifest) => {
            report.manifest_sha256 = Some(format!("{:x}", Sha256::digest(manifest.as_bytes())));
            let reader = LiveReader::new();
            match observe(|stream, cursor| reader.milestone_page(stream, cursor)) {
                Ok(snapshot) => match live_report(&manifest, &snapshot) {
                    Ok(comparison) => report = comparison,
                    Err(error) => report.finding("invalid_manifest", error),
                },
                Err(error) => report.finding(error.kind, error.detail),
            }
        }
    }
    if report.status == Status::NotComparable {
        report.status = Status::NotProven;
    }
    report.evidence = "github_api";
    write_result(report, "release-milestone-live", "live")
}

#[cfg(test)]
mod tests;
