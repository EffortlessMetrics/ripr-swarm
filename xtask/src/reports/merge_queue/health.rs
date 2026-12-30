//! `cargo xtask merge-queue health`: a read-only report on how the merge queue
//! behaved over a recent window (#20587).
//!
//! This module owns the command line, the GitHub reads and the saved pages.
//! `summary` turns those pages into the report and does no I/O, so a live run
//! and an `--input` replay go through the same code.

mod summary;

use crate::branch_inventory::{
    now_epoch_seconds, parse_rfc3339_epoch_seconds, rfc3339_from_epoch_seconds,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::Duration;

pub(super) const USAGE: &str =
    "cargo xtask merge-queue health [--hours <n>] [--out <dir>] [--input <saved.json>]";
const REPO: &str = "EffortlessMetrics/ripr-swarm";
const RUNS_PATH: &str = "repos/EffortlessMetrics/ripr-swarm/actions/workflows/routed-rust.yml/runs";
const DEFAULT_OUT: &str = "target/ripr/reports/merge-queue";
const JSON_NAME: &str = "queue-health.json";
const MD_NAME: &str = "queue-health.md";
const PAGES_NAME: &str = "queue-health-pages.json";
const PAGES_KIND: &str = "merge_queue_health_pages";
const SCHEMA_VERSION: &str = "0.1";
const DEFAULT_HOURS: u64 = 24;
const MAX_HOURS: u64 = 168;
const MAX_QUEUE_PAGES: usize = 10;
const MAX_EVENT_PAGES: usize = 40;
/// GitHub returns at most 1,000 rows for a filtered run list.
const MAX_RUN_PAGES: usize = 10;
const ROWS_PER_PAGE: usize = 100;
const MAX_JOB_READS: usize = 100;
const READ_TIMEOUT: Duration = Duration::from_mins(1);

const QUEUE_QUERY: &str = r#"query($after:String){rateLimit{cost remaining resetAt}
  repository(owner:"EffortlessMetrics",name:"ripr-swarm"){nameWithOwner
  mergeQueue(branch:"main"){entries(first:100,after:$after){totalCount pageInfo{hasNextPage endCursor}
  nodes{position state enqueuedAt pullRequest{number}}}}}}"#;
const EVENTS_QUERY: &str = r#"query($after:String){rateLimit{cost remaining resetAt}
  repository(owner:"EffortlessMetrics",name:"ripr-swarm"){nameWithOwner
  pullRequests(first:50,after:$after,baseRefName:"main",orderBy:{field:UPDATED_AT,direction:DESC}){
  pageInfo{hasNextPage endCursor} nodes{number updatedAt mergedAt
  timelineItems(last:50,itemTypes:[ADDED_TO_MERGE_QUEUE_EVENT,REMOVED_FROM_MERGE_QUEUE_EVENT]){
  pageInfo{hasPreviousPage} nodes{__typename
  ... on AddedToMergeQueueEvent{id createdAt}
  ... on RemovedFromMergeQueueEvent{id createdAt reason actor{__typename login}}}}}}}}"#;

/// Run and job fields the report reads. The rest of each row (commit authors
/// and repository records) is dropped before the pages are saved.
const RUN_FIELDS: &[&str] = &[
    "id",
    "event",
    "head_branch",
    "status",
    "conclusion",
    "created_at",
    "run_started_at",
    "updated_at",
    "run_attempt",
];
const JOB_FIELDS: &[&str] = &["name", "status", "conclusion"];
const STEP_FIELDS: &[&str] = &["name", "conclusion"];

/// Every GitHub answer the report uses, saved so `--input` can replay it.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Capture {
    schema_version: String,
    packet_kind: String,
    repo: String,
    captured_at: String,
    hours: u64,
    queue_pages: Vec<Value>,
    event_pages: Vec<Value>,
    /// The newest pull requests, read again after `event_pages`: one that was
    /// updated during paging moves to the front, past the cursor.
    event_recheck: Option<Value>,
    run_pages: Vec<Value>,
    jobs: BTreeMap<String, Value>,
    /// Reads GitHub refused or answered with something unreadable, by section.
    failures: BTreeMap<String, String>,
}

#[derive(Debug, Eq, PartialEq)]
struct Options {
    hours: Option<u64>,
    out: PathBuf,
    input: Option<PathBuf>,
}

pub(super) fn run(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("usage: {USAGE}");
        return Ok(());
    }
    let options = parse_options(args)?;
    let capture = match &options.input {
        Some(path) => {
            let text = std::fs::read_to_string(path)
                .map_err(|err| format!("failed to read {}: {err}", path.display()))?;
            load_capture(&text, options.hours)
                .map_err(|err| format!("{} is not usable: {err}", path.display()))?
        }
        None => {
            let capture = collect(
                now_epoch_seconds()?,
                options.hours.unwrap_or(DEFAULT_HOURS),
                &mut read_github,
            );
            let pages = serde_json::to_string_pretty(&capture).map_err(|err| err.to_string())?;
            crate::write_report_in(&options.out, PAGES_NAME, &pages)?;
            println!("Wrote {}", options.out.join(PAGES_NAME).display());
            capture
        }
    };
    let health = summary::summarize(&capture)?;
    let json = serde_json::to_string_pretty(&health.json).map_err(|err| err.to_string())?;
    crate::write_report_in(&options.out, JSON_NAME, &json)?;
    crate::write_report_in(
        &options.out,
        MD_NAME,
        &summary::render_markdown(&health.json),
    )?;
    println!("Wrote {}", options.out.join(JSON_NAME).display());
    println!("Wrote {}", options.out.join(MD_NAME).display());
    if health.unreadable.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "merge-queue health could not read everything; the report shows those sections as null:\n- {}",
            health.unreadable.join("\n- ")
        ))
    }
}

fn parse_options(args: &[String]) -> Result<Options, String> {
    let mut options = Options {
        hours: None,
        out: PathBuf::from(DEFAULT_OUT),
        input: None,
    };
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        if !matches!(flag.as_str(), "--hours" | "--out" | "--input") {
            return Err(format!(
                "unknown merge-queue health argument `{flag}`\nusage: {USAGE}"
            ));
        }
        let value = rest
            .next()
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| format!("missing value for {flag}\nusage: {USAGE}"))?;
        match flag.as_str() {
            "--hours" => {
                let hours = value
                    .parse::<u64>()
                    .ok()
                    .filter(|hours| (1..=MAX_HOURS).contains(hours))
                    .ok_or_else(|| {
                        format!(
                            "--hours must be a whole number from 1 to {MAX_HOURS}, not `{value}`"
                        )
                    })?;
                options.hours = Some(hours);
            }
            "--out" => options.out = PathBuf::from(value),
            _ => options.input = Some(PathBuf::from(value)),
        }
    }
    Ok(options)
}

/// Load saved pages. A replay keeps the saved clock, so it may narrow the
/// window but cannot ask about hours that were never read.
fn load_capture(text: &str, hours: Option<u64>) -> Result<Capture, String> {
    let mut capture: Capture = serde_json::from_str(text).map_err(|err| err.to_string())?;
    if capture.schema_version != SCHEMA_VERSION
        || capture.packet_kind != PAGES_KIND
        || capture.repo != REPO
    {
        return Err(format!(
            "expected {PAGES_KIND} {SCHEMA_VERSION} pages for {REPO}"
        ));
    }
    if !(1..=MAX_HOURS).contains(&capture.hours) {
        return Err(format!(
            "saved window of {} hours is invalid",
            capture.hours
        ));
    }
    if let Some(hours) = hours {
        if hours > capture.hours {
            return Err(format!(
                "--hours {hours} is longer than the saved {}-hour window",
                capture.hours
            ));
        }
        capture.hours = hours;
    }
    Ok(capture)
}

fn hours_to_seconds(hours: u64) -> i64 {
    // Callers keep hours within MAX_HOURS, so the fallback is never reached.
    i64::try_from(hours.saturating_mul(3_600)).unwrap_or(i64::MAX)
}

/// Read everything the report needs through `read`, which answers one `gh`
/// argument list. A refused read ends its own section only and is recorded.
fn collect(
    now: i64,
    hours: u64,
    read: &mut dyn FnMut(&[String]) -> Result<Value, String>,
) -> Capture {
    let start = now - hours_to_seconds(hours);
    let mut capture = Capture {
        schema_version: SCHEMA_VERSION.to_string(),
        packet_kind: PAGES_KIND.to_string(),
        repo: REPO.to_string(),
        captured_at: rfc3339_from_epoch_seconds(now),
        hours,
        ..Capture::default()
    };

    if let Err(err) = read_connection(
        QUEUE_QUERY,
        "/data/repository/mergeQueue/entries",
        MAX_QUEUE_PAGES,
        &mut capture.queue_pages,
        &|_| false,
        read,
    ) {
        capture.failures.insert("queue".to_string(), err);
    }

    let events = read_connection(
        EVENTS_QUERY,
        summary::PULL_REQUESTS,
        MAX_EVENT_PAGES,
        &mut capture.event_pages,
        &|page| summary::reaches_back_to(page, start),
        read,
    )
    .and_then(|()| read(&graphql_args(EVENTS_QUERY, None)));
    match events {
        Ok(page) => capture.event_recheck = Some(page),
        Err(err) => {
            capture.failures.insert("events".to_string(), err);
        }
    }

    if let Err(err) = read_runs(start, &mut capture.run_pages, read) {
        capture.failures.insert("runs".to_string(), err);
    }
    // An unreadable run list leaves nothing to inspect; `summarize` reports it.
    for id in summary::runs_to_inspect(&capture)
        .unwrap_or_default()
        .into_iter()
        .take(MAX_JOB_READS)
    {
        let path = format!("repos/{REPO}/actions/runs/{id}/jobs?per_page=100");
        match read(&rest_args(&path)) {
            Ok(mut page) => {
                trim_rows(&mut page, "jobs", JOB_FIELDS, Some(("steps", STEP_FIELDS)));
                capture.jobs.insert(id.to_string(), page);
            }
            Err(err) => {
                capture.failures.insert("jobs".to_string(), err);
                break;
            }
        }
    }
    capture
}

/// Page one GraphQL connection until it ends, `done` accepts a page, or the
/// page cap is reached. A page without usable paging fields also ends the
/// loop: `summarize` names what is wrong with it.
fn read_connection(
    query: &str,
    connection: &str,
    max_pages: usize,
    pages: &mut Vec<Value>,
    done: &dyn Fn(&Value) -> bool,
    read: &mut dyn FnMut(&[String]) -> Result<Value, String>,
) -> Result<(), String> {
    let mut cursors = BTreeSet::new();
    let mut after: Option<String> = None;
    while pages.len() < max_pages {
        let page = read(&graphql_args(query, after.as_deref()))?;
        let info = page
            .pointer(connection)
            .map(|rows| rows["pageInfo"].clone())
            .unwrap_or_default();
        let finished = done(&page) || info["hasNextPage"].as_bool() != Some(true);
        pages.push(page);
        if finished {
            break;
        }
        let cursor = info["endCursor"]
            .as_str()
            .filter(|cursor| !cursor.is_empty())
            .ok_or("GitHub reported another page without a cursor")?;
        if !cursors.insert(cursor.to_string()) {
            return Err("GitHub repeated a pagination cursor".to_string());
        }
        after = Some(cursor.to_string());
    }
    Ok(())
}

fn read_runs(
    start: i64,
    pages: &mut Vec<Value>,
    read: &mut dyn FnMut(&[String]) -> Result<Value, String>,
) -> Result<(), String> {
    let since = rfc3339_from_epoch_seconds(start);
    for number in 1..=MAX_RUN_PAGES {
        let mut page = read(&rest_args(&format!(
            "{RUNS_PATH}?event=merge_group&created=%3E%3D{since}&per_page={ROWS_PER_PAGE}&page={number}"
        )))?;
        trim_rows(&mut page, "workflow_runs", RUN_FIELDS, None);
        let rows = page["workflow_runs"].as_array().map_or(0, Vec::len);
        pages.push(page);
        if rows < ROWS_PER_PAGE {
            break;
        }
    }
    Ok(())
}

fn trim_rows(page: &mut Value, key: &str, fields: &[&str], nested: Option<(&str, &[&str])>) {
    let Some(rows) = page.get_mut(key).and_then(Value::as_array_mut) else {
        return;
    };
    for row in rows.iter_mut().filter_map(Value::as_object_mut) {
        row.retain(|name, _| {
            fields.contains(&name.as_str()) || nested.is_some_and(|(inner, _)| inner == name)
        });
        if let Some((inner, inner_fields)) = nested
            && let Some(items) = row.get_mut(inner).and_then(Value::as_array_mut)
        {
            for item in items.iter_mut().filter_map(Value::as_object_mut) {
                item.retain(|name, _| inner_fields.contains(&name.as_str()));
            }
        }
    }
}

fn graphql_args(query: &str, after: Option<&str>) -> Vec<String> {
    let mut args: Vec<String> = ["api", "graphql", "--hostname", "github.com", "-f"]
        .map(str::to_string)
        .to_vec();
    args.push(format!("query={query}"));
    if let Some(cursor) = after {
        args.push("-f".to_string());
        args.push(format!("after={cursor}"));
    }
    args
}

fn rest_args(path: &str) -> Vec<String> {
    ["api", "--hostname", "github.com", "--method", "GET", path]
        .map(str::to_string)
        .to_vec()
}

fn read_github(args: &[String]) -> Result<Value, String> {
    let what = match args.last().filter(|_| args.iter().any(|arg| arg == "GET")) {
        Some(path) => format!("gh api GET {path}"),
        None => "gh api graphql".to_string(),
    };
    let output = crate::run::capture_output_with_timeout("gh", args, &[], READ_TIMEOUT, &what)?;
    if output.timed_out {
        return Err(format!(
            "{what} gave no answer within {} seconds",
            READ_TIMEOUT.as_secs()
        ));
    }
    let success = output.status.is_some_and(|status| status.success());
    decode_answer(&what, success, &output.stdout, &output.stderr)
}

fn decode_answer(what: &str, success: bool, stdout: &str, stderr: &str) -> Result<Value, String> {
    if !success {
        let detail: String = if stderr.trim().is_empty() {
            stdout
        } else {
            stderr
        }
        .trim()
        .chars()
        .take(300)
        .collect();
        return Err(format!("{what} was refused: {detail}"));
    }
    serde_json::from_str(stdout)
        .map_err(|err| format!("{what} returned something other than JSON: {err}"))
}

#[cfg(test)]
mod tests;
