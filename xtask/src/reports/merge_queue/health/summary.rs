//! Turns the saved GitHub pages into the queue health report. No I/O.

use super::{
    Capture, MAX_EVENT_PAGES, MAX_JOB_READS, MAX_RUN_PAGES, REPO, ROWS_PER_PAGE, SCHEMA_VERSION,
    hours_to_seconds, parse_rfc3339_epoch_seconds, rfc3339_from_epoch_seconds,
};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const PULL_REQUESTS: &str = "/data/repository/pullRequests";
const QUEUE_ENTRIES: &str = "/data/repository/mergeQueue/entries";
const QUEUE_BRANCH: &str = "gh-readonly-queue/main/pr-";
const QUEUE_BOT: &str = "github-merge-queue";
/// Step names every queue guard in the routed workflows starts with. The guard
/// fails its job when the group is obsolete, or when a group ahead of it has
/// already failed, so its failure is not a failure of the group's own checks.
pub(super) const GUARD_STEP: &str = "Check native queue group";
pub(super) const RESULT_JOB: &str = "Ripr Rust Small Result";
pub(super) const VERIFY_JOB: &str = "Rust test shards verify";
pub(super) const SWEEP_JOB: &str = "Cancel superseded merge-group runs";
pub(super) const STOP_JOB: &str = "Stop the merge group after a hosted ";

pub(super) struct Health {
    pub(super) json: Value,
    /// Sections missing because a read was refused or could not be understood.
    pub(super) unreadable: Vec<String>,
}

/// Why a section has no numbers.
#[derive(Clone, Debug)]
pub(super) struct Gap {
    reason: String,
    /// GitHub refused or garbled the read, as opposed to a cap being reached.
    unreadable: bool,
}

impl Gap {
    fn partial(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            unreadable: false,
        }
    }
}

impl From<String> for Gap {
    fn from(reason: String) -> Self {
        Self {
            reason,
            unreadable: true,
        }
    }
}

impl From<&str> for Gap {
    fn from(reason: &str) -> Self {
        reason.to_string().into()
    }
}

#[derive(Clone, Copy)]
struct Window {
    start: i64,
    end: i64,
    hours: u64,
}

impl Window {
    fn contains(self, at: i64) -> bool {
        (self.start..=self.end).contains(&at)
    }
}

struct Removal {
    pr: u64,
    at: i64,
    reason: String,
    actor: Actor,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Actor {
    QueueBot,
    OtherBot,
    Person,
    Unknown,
}

impl Removal {
    fn is(&self, reason: &str) -> bool {
        self.reason.eq_ignore_ascii_case(reason)
    }
}

#[derive(Default)]
struct Events {
    /// Pull request and time, for every merge in the window.
    merges: Vec<(u64, i64)>,
    /// All known additions, including ones before the window, because they
    /// decide which stay in the queue a run belongs to.
    additions: Vec<(u64, i64)>,
    removals: Vec<Removal>,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Class {
    Failed,
    FailedThenCancelled,
    Superseded,
    CancelledUnknown,
    /// Superseded or cause unknown: only the missing queue events can say.
    NeedsEvents,
}

struct Run {
    id: u64,
    pr: u64,
    base: String,
    /// `None` while the run has not completed.
    conclusion: Option<String>,
    created: i64,
    started: i64,
    updated: i64,
    attempt: u64,
}

impl Run {
    /// These conclusions do not say by themselves why the group ended.
    fn needs_jobs(&self) -> bool {
        matches!(
            self.conclusion.as_deref(),
            Some("cancelled" | "failure" | "timed_out")
        )
    }
}

pub(super) fn summarize(capture: &Capture) -> Result<Health, String> {
    let end = parse_rfc3339_epoch_seconds(&capture.captured_at)?;
    let window = Window {
        start: end - hours_to_seconds(capture.hours),
        end,
        hours: capture.hours,
    };
    let queue = section(capture, "queue", read_queue);
    let events = section(capture, "events", |capture| read_events(capture, window));
    let runs = section(capture, "runs", |capture| read_run_list(capture, window));
    let outcomes = match (&runs, capture.failures.get("jobs")) {
        (Err(gap), _) => Err(gap.clone()),
        (Ok(_), Some(reason)) => Err(Gap::from(reason.clone())),
        (Ok(runs), None) => read_outcomes(capture, runs, events.as_ref().ok()),
    };
    let undecided = outcomes.as_ref().map_or(0, |classes| {
        classes
            .values()
            .filter(|class| **class == Class::NeedsEvents)
            .count()
    });
    let restarts = match (&events, &runs) {
        (Ok(events), Ok(runs)) => Ok(restarts_json(events, runs)),
        (Err(gap), _) | (_, Err(gap)) => Err(gap),
    };

    let mut reasons = Vec::new();
    let mut unreadable = Vec::new();
    for (name, gap) in [
        ("queue", queue.as_ref().err()),
        ("events", events.as_ref().err()),
        ("runs", runs.as_ref().err()),
        // The run list's own gap is already listed.
        (
            "run_outcomes",
            outcomes.as_ref().err().filter(|_| runs.is_ok()),
        ),
    ] {
        if let Some(gap) = gap {
            let line = format!("{name}: {}", gap.reason);
            if gap.unreadable {
                unreadable.push(line.clone());
            }
            reasons.push(line);
        }
    }
    if undecided > 0 {
        reasons.push(format!(
            "run_outcomes: {undecided} cancelled runs need the missing queue events to tell superseded from cause unknown"
        ));
    }

    let mut report = json!({
        "schema_version": SCHEMA_VERSION,
        "packet_kind": "merge_queue_health",
        "report_state": "advisory-report-only",
        "repo": REPO,
        "window": {
            "start": rfc3339_from_epoch_seconds(window.start),
            "end": rfc3339_from_epoch_seconds(window.end),
            "hours": window.hours,
        },
        "completeness": {
            "queue": queue.is_ok(),
            "events": events.is_ok(),
            "runs": runs.is_ok(),
            "run_outcomes": outcomes.is_ok() && undecided == 0,
            "reasons": reasons,
        },
        "queue": queue.unwrap_or_default(),
        "groups": runs.as_ref().ok().map(|runs| groups_json(capture, runs, outcomes.as_ref())),
        "restarts": restarts.ok(),
        "run_time_seconds": runs.as_ref().ok().map(|runs| run_times_json(runs, outcomes.as_ref().ok())),
        "api": api_json(capture),
    });
    let from_events = match &events {
        Ok(events) => events_json(events, window),
        Err(_) => [
            "merges",
            "additions",
            "ejections",
            "net_flow_per_hour",
            "hourly",
        ]
        .into_iter()
        .map(|key| (key.to_string(), Value::Null))
        .collect(),
    };
    if let Some(report) = report.as_object_mut() {
        report.extend(from_events);
    }
    Ok(Health {
        json: report,
        unreadable,
    })
}

fn section<T>(
    capture: &Capture,
    name: &str,
    read: impl FnOnce(&Capture) -> Result<T, Gap>,
) -> Result<T, Gap> {
    match capture.failures.get(name) {
        Some(reason) => Err(Gap::from(reason.clone())),
        None => read(capture),
    }
}

fn text<'a>(row: &'a Value, key: &str) -> Result<&'a str, String> {
    row[key]
        .as_str()
        .ok_or_else(|| format!("a row has no readable `{key}`"))
}

fn number(row: &Value, key: &str) -> Result<u64, String> {
    row[key]
        .as_u64()
        .ok_or_else(|| format!("a row has no readable `{key}`"))
}

fn time(row: &Value, key: &str) -> Result<i64, String> {
    parse_rfc3339_epoch_seconds(text(row, key)?)
}

fn rows<'a>(page: &'a Value, key: &str) -> Result<&'a Vec<Value>, String> {
    page[key].as_array().ok_or_else(|| {
        let said: String = page["message"]
            .as_str()
            .unwrap_or("no message")
            .chars()
            .take(200)
            .collect();
        format!("GitHub returned no `{key}` list ({said})")
    })
}

/// The rows of one GraphQL page and whether another page follows. Any `errors`
/// entry refuses the page: GitHub can send partial data beside it.
fn connection<'a>(page: &'a Value, pointer: &str) -> Result<(&'a Value, bool), String> {
    if let Some(errors) = page.get("errors") {
        let said: String = errors[0]["message"]
            .as_str()
            .unwrap_or("no message")
            .chars()
            .take(200)
            .collect();
        return Err(format!("GitHub answered the query with an error ({said})"));
    }
    if page["data"]["repository"]["nameWithOwner"] != REPO {
        return Err(format!("the answer is not for {REPO}"));
    }
    let found = page
        .pointer(pointer)
        .filter(|found| found.is_object())
        .ok_or_else(|| format!("the answer has no {pointer}"))?;
    let more = found["pageInfo"]["hasNextPage"]
        .as_bool()
        .ok_or("the answer has no paging state")?;
    Ok((found, more))
}

fn read_queue(capture: &Capture) -> Result<Value, Gap> {
    let mut total = None;
    let mut seen = BTreeSet::new();
    let mut by_state: BTreeMap<&str, u64> = BTreeMap::new();
    let mut oldest: Option<i64> = None;
    let mut more = true;
    for page in &capture.queue_pages {
        let (entries, next) = connection(page, QUEUE_ENTRIES)?;
        more = next;
        let count = number(entries, "totalCount")?;
        if *total.get_or_insert(count) != count {
            return Err(Gap::partial(
                "the queue changed while its pages were being read",
            ));
        }
        for entry in rows(entries, "nodes")? {
            if !seen.insert(number(&entry["pullRequest"], "number")?) {
                return Err(Gap::partial(
                    "the queue changed while its pages were being read",
                ));
            }
            *by_state.entry(text(entry, "state")?).or_default() += 1;
            let enqueued = time(entry, "enqueuedAt")?;
            oldest = Some(oldest.map_or(enqueued, |oldest| oldest.min(enqueued)));
        }
    }
    let total = total.ok_or("no queue page was read")?;
    if more || seen.len() as u64 != total {
        return Err(Gap::partial(format!(
            "read {} of {total} queue entries",
            seen.len()
        )));
    }
    Ok(json!({
        "length": total,
        "by_state": by_state,
        "oldest_enqueued_at": oldest.map(rfc3339_from_epoch_seconds),
    }))
}

/// Whether an events page already contains a pull request last updated before
/// `at`. The pages are ordered newest first, so nothing after it matters.
pub(super) fn reaches_back_to(page: &Value, at: i64) -> bool {
    page.pointer(PULL_REQUESTS)
        .and_then(|found| found["nodes"].as_array())
        .is_some_and(|nodes| {
            nodes
                .iter()
                .any(|node| time(node, "updatedAt").is_ok_and(|updated| updated < at))
        })
}

fn read_events(capture: &Capture, window: Window) -> Result<Events, Gap> {
    let recheck = capture
        .event_recheck
        .as_ref()
        .ok_or("the newest pull requests were not read again after paging")?;
    let last = capture.event_pages.last().ok_or("no event page was read")?;
    if connection(last, PULL_REQUESTS)?.1 && !reaches_back_to(last, window.start) {
        return Err(Gap::partial(format!(
            "the page cap of {MAX_EVENT_PAGES} was reached before the start of the window"
        )));
    }
    if connection(recheck, PULL_REQUESTS)?.1 && !reaches_back_to(recheck, window.end) {
        return Err(Gap::partial(
            "more pull requests changed during the read than one page can recheck",
        ));
    }

    let mut events = Events::default();
    let mut merged = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for page in capture.event_pages.iter().chain([recheck]) {
        for node in rows(connection(page, PULL_REQUESTS)?.0, "nodes")? {
            let pr = number(node, "number")?;
            if !node["mergedAt"].is_null() {
                merged.insert(pr, time(node, "mergedAt")?);
            }
            let timeline = &node["timelineItems"];
            let mut first = i64::MAX;
            for event in rows(timeline, "nodes")? {
                let at = time(event, "createdAt")?;
                first = first.min(at);
                if !seen.insert(text(event, "id")?) || at > window.end {
                    continue;
                }
                match text(event, "__typename")? {
                    "AddedToMergeQueueEvent" => events.additions.push((pr, at)),
                    "RemovedFromMergeQueueEvent" => events.removals.push(Removal {
                        pr,
                        at,
                        reason: event["reason"].as_str().unwrap_or("unknown").to_string(),
                        actor: read_actor(&event["actor"]),
                    }),
                    other => return Err(format!("unexpected queue event `{other}`").into()),
                }
            }
            let truncated = timeline["pageInfo"]["hasPreviousPage"]
                .as_bool()
                .ok_or("a pull request has no timeline paging state")?;
            let empty = rows(timeline, "nodes")?.is_empty();
            if truncated && (empty || first >= window.start) {
                return Err(Gap::partial(format!(
                    "pull request {pr} has more queue events in the window than were read"
                )));
            }
        }
    }
    events.merges = merged
        .into_iter()
        .filter(|(_, at)| window.contains(*at))
        .collect();
    events
        .removals
        .retain(|removal| window.contains(removal.at));
    Ok(events)
}

fn read_actor(actor: &Value) -> Actor {
    let login = actor["login"]
        .as_str()
        .map(|login| login.trim_end_matches("[bot]"));
    match (login, actor["__typename"].as_str()) {
        (Some(QUEUE_BOT), _) => Actor::QueueBot,
        (Some(_), Some("Bot")) => Actor::OtherBot,
        (Some(_), Some("User")) => Actor::Person,
        _ => Actor::Unknown,
    }
}

/// The run list, newest first, without the window or completeness checks.
fn parse_runs(capture: &Capture) -> Result<Vec<Run>, String> {
    let mut runs = BTreeMap::new();
    for page in &capture.run_pages {
        for row in rows(page, "workflow_runs")? {
            let id = number(row, "id")?;
            let branch = text(row, "head_branch")?;
            let (pr, base) = branch
                .strip_prefix(QUEUE_BRANCH)
                .and_then(|rest| rest.split_once('-'))
                .and_then(|(pr, base)| Some((pr.parse::<u64>().ok()?, base)))
                .filter(|(_, base)| {
                    !base.is_empty() && base.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
                .ok_or_else(|| format!("run {id} is not on a merge queue branch"))?;
            if text(row, "event")? != "merge_group" {
                return Err(format!("run {id} is not a merge queue run"));
            }
            let conclusion = match text(row, "status")? {
                "completed" => Some(text(row, "conclusion")?.to_string()),
                _ => None,
            };
            let run = Run {
                id,
                pr,
                base: base.to_string(),
                conclusion,
                created: time(row, "created_at")?,
                started: time(row, "run_started_at")?,
                updated: time(row, "updated_at")?,
                attempt: number(row, "run_attempt")?,
            };
            if run.conclusion.is_some() && run.updated < run.started {
                return Err(format!("run {id} ends before it starts"));
            }
            runs.insert(id, run);
        }
    }
    let mut runs: Vec<Run> = runs.into_values().collect();
    runs.sort_by_key(|run| std::cmp::Reverse((run.created, run.id)));
    Ok(runs)
}

/// Runs whose jobs decide their class: cancelled ones first, then newest first.
pub(super) fn runs_to_inspect(capture: &Capture) -> Result<Vec<u64>, String> {
    let mut runs = parse_runs(capture)?;
    runs.retain(Run::needs_jobs);
    runs.sort_by_key(|run| run.conclusion.as_deref() != Some("cancelled"));
    Ok(runs.iter().map(|run| run.id).collect())
}

fn read_run_list(capture: &Capture, window: Window) -> Result<Vec<Run>, Gap> {
    let mut runs = parse_runs(capture)?;
    let first = capture.run_pages.first().ok_or("no run page was read")?;
    let total = number(first, "total_count")?;
    if (runs.len() as u64) < total {
        let limit = MAX_RUN_PAGES * ROWS_PER_PAGE;
        return Err(Gap::partial(format!(
            "read {} of {total} merge queue runs (limit {limit})",
            runs.len()
        )));
    }
    runs.retain(|run| window.contains(run.created));
    Ok(runs)
}

fn read_outcomes(
    capture: &Capture,
    runs: &[Run],
    events: Option<&Events>,
) -> Result<BTreeMap<u64, Class>, Gap> {
    let classes = classify_inspected(capture, runs, events)?;
    let missing = runs.iter().filter(|run| run.needs_jobs()).count() - classes.len();
    if missing > 0 {
        return Err(Gap::partial(format!(
            "{missing} failed or cancelled runs were not inspected (limit {MAX_JOB_READS})"
        )));
    }
    Ok(classes)
}

fn classify_inspected(
    capture: &Capture,
    runs: &[Run],
    events: Option<&Events>,
) -> Result<BTreeMap<u64, Class>, String> {
    let mut classes = BTreeMap::new();
    for run in runs.iter().filter(|run| run.needs_jobs()) {
        if let Some(page) = capture.jobs.get(&run.id.to_string()) {
            let class = classify(run, page, runs, events)
                .map_err(|err| format!("jobs of run {}: {err}", run.id))?;
            classes.insert(run.id, class);
        }
    }
    Ok(classes)
}

fn classify(
    run: &Run,
    page: &Value,
    runs: &[Run],
    events: Option<&Events>,
) -> Result<Class, String> {
    let jobs = rows(page, "jobs")?;
    if number(page, "total_count")? > jobs.len() as u64 {
        return Err("the job list is incomplete".to_string());
    }
    let mut guard_stopped = false;
    let mut job_failed = false;
    let mut step_failed = false;
    for job in jobs {
        let name = text(job, "name")?;
        let conclusion = job["conclusion"].as_str();
        if name == SWEEP_JOB || name == RESULT_JOB {
            continue;
        }
        if name.starts_with(STOP_JOB) {
            job_failed |= conclusion == Some("success");
            continue;
        }
        job_failed |= matches!(conclusion, Some("failure" | "timed_out"));
        for step in rows(job, "steps")? {
            if step["conclusion"].as_str() == Some("failure") {
                if text(step, "name")?.starts_with(GUARD_STEP) {
                    guard_stopped = true;
                } else if !name.ends_with(VERIFY_JOB) {
                    step_failed = true;
                }
            }
        }
    }
    // A guard failure also fails its job, the shard check and the stop job, so
    // once a guard has fired only another failed step counts against the group.
    let failed = if guard_stopped {
        step_failed
    } else {
        job_failed
    };
    let cancelled = run.conclusion.as_deref() == Some("cancelled");
    Ok(match (failed, cancelled) {
        (true, true) => Class::FailedThenCancelled,
        (true, false) => Class::Failed,
        (false, _) if guard_stopped => Class::Superseded,
        // Only the Result job failed: that is the group's own verdict.
        (false, false) => Class::Failed,
        (false, true) => match rebuilt_later(run, runs, events) {
            Some(true) => Class::Superseded,
            Some(false) => Class::CancelledUnknown,
            None => Class::NeedsEvents,
        },
    })
}

/// Whether the same stay in the queue has a later group on another base.
/// `None` when there is such a group but no events to compare the stays with.
fn rebuilt_later(run: &Run, runs: &[Run], events: Option<&Events>) -> Option<bool> {
    let mut later = runs
        .iter()
        .filter(|other| other.pr == run.pr && other.base != run.base && other.created > run.created)
        .peekable();
    if later.peek().is_none() {
        return Some(false);
    }
    events.map(|events| later.any(|other| stay(events, other) == stay(events, run)))
}

/// Which stay in the queue a run belongs to: the number of additions before it.
/// A pull request without known events was not added or removed in the window.
fn stay(events: &Events, run: &Run) -> usize {
    events
        .additions
        .iter()
        .filter(|(pr, at)| *pr == run.pr && *at <= run.created)
        .count()
}

fn restarts_json(events: &Events, runs: &[Run]) -> Value {
    let mut bases: BTreeMap<(u64, usize), BTreeSet<&str>> = BTreeMap::new();
    for run in runs {
        bases
            .entry((run.pr, stay(events, run)))
            .or_default()
            .insert(&run.base);
    }
    let mut per_pr: BTreeMap<u64, usize> = BTreeMap::new();
    for ((pr, _), bases) in &bases {
        *per_pr.entry(*pr).or_default() += bases.len() - 1;
    }
    json!({
        "count": per_pr.values().sum::<usize>(),
        "prs_affected": per_pr.values().filter(|count| **count > 0).count(),
        "max_per_pr": per_pr.values().max().copied().unwrap_or(0),
    })
}

fn per_hour(count: f64, window: Window) -> f64 {
    (count / window.hours as f64 * 100.0).round() / 100.0
}

fn events_json(events: &Events, window: Window) -> Map<String, Value> {
    let additions: Vec<(u64, i64)> = events
        .additions
        .iter()
        .copied()
        .filter(|(_, at)| window.contains(*at))
        .collect();
    let (merged, ejected): (Vec<&Removal>, Vec<&Removal>) = events
        .removals
        .iter()
        .partition(|removal| removal.is("merged"));
    let mut by_reason: BTreeMap<&str, u64> = BTreeMap::new();
    for removal in &ejected {
        *by_reason.entry(&removal.reason).or_default() += 1;
    }
    let manual = |actor: Actor| {
        ejected
            .iter()
            .filter(|removal| removal.is("manual") && removal.actor == actor)
            .count()
    };
    let merged_prs: BTreeSet<u64> = events.merges.iter().map(|(pr, _)| *pr).collect();
    let removed_prs: BTreeSet<u64> = merged.iter().map(|removal| removal.pr).collect();
    let hours = usize::try_from(window.hours).unwrap_or_default();
    let mut hourly = vec![[0_u64; 3]; hours];
    let times = [
        events.merges.iter().map(|(_, at)| *at).collect::<Vec<_>>(),
        additions.iter().map(|(_, at)| *at).collect(),
        ejected.iter().map(|removal| removal.at).collect(),
    ];
    for (column, times) in times.iter().enumerate() {
        for at in times {
            // The window's last second belongs to its last hour.
            let index = usize::try_from((at - window.start) / 3_600).unwrap_or_default();
            if let Some(row) = hourly.get_mut(index.min(hours.saturating_sub(1))) {
                row[column] += 1;
            }
        }
    }
    let hourly: Vec<Value> = (0_i64..)
        .zip(&hourly)
        .map(|(index, [merges, additions, ejections])| {
            json!({
                "start": rfc3339_from_epoch_seconds(window.start + index * 3_600),
                "merges": merges,
                "additions": additions,
                "ejections": ejections,
            })
        })
        .collect();
    let net = additions.len() as f64 - events.merges.len() as f64 - ejected.len() as f64;
    [
        (
            "merges",
            json!({
                "count": events.merges.len(),
                "per_hour": per_hour(events.merges.len() as f64, window),
                "merged_removals": merged.len(),
                "prs_merged_without_removal_event": merged_prs.difference(&removed_prs).collect::<Vec<_>>(),
                "prs_with_removal_event_not_merged_in_window": removed_prs.difference(&merged_prs).collect::<Vec<_>>(),
            }),
        ),
        (
            "additions",
            json!({
                "events": additions.len(),
                "distinct_prs": additions.iter().map(|(pr, _)| pr).collect::<BTreeSet<_>>().len(),
                "per_hour": per_hour(additions.len() as f64, window),
            }),
        ),
        (
            "ejections",
            json!({
                "count": ejected.len(),
                "by_reason": by_reason,
                "manual_by_queue_bot": manual(Actor::QueueBot),
                "manual_by_other_bot": manual(Actor::OtherBot),
                "manual_by_person": manual(Actor::Person),
                "manual_by_unknown": manual(Actor::Unknown),
            }),
        ),
        ("net_flow_per_hour", json!(per_hour(net, window))),
        ("hourly", json!(hourly)),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_string(), value))
    .collect()
}

fn groups_json(
    capture: &Capture,
    runs: &[Run],
    outcomes: Result<&BTreeMap<u64, Class>, &Gap>,
) -> Value {
    let mut by_conclusion: BTreeMap<&str, u64> = BTreeMap::new();
    for run in runs {
        *by_conclusion
            .entry(run.conclusion.as_deref().unwrap_or("in_progress"))
            .or_default() += 1;
    }
    let count = |class: Class| {
        outcomes
            .ok()
            .map(|classes| classes.values().filter(|found| **found == class).count())
    };
    // One undecided run makes both of its possible counts incomplete.
    let split = |class: Class| count(class).filter(|_| count(Class::NeedsEvents) == Some(0));
    let inspected = |run: &&Run| capture.jobs.contains_key(&run.id.to_string());
    json!({
        "runs": runs.len(),
        "success": by_conclusion.get("success").copied().unwrap_or(0),
        "in_progress": by_conclusion.get("in_progress").copied().unwrap_or(0),
        "by_conclusion": by_conclusion,
        "failure": count(Class::Failed),
        "failed_then_cancelled": count(Class::FailedThenCancelled),
        "superseded": split(Class::Superseded),
        "cancelled_unknown": split(Class::CancelledUnknown),
        "inspected": runs.iter().filter(|run| run.needs_jobs()).filter(inspected).count(),
        "not_inspected": runs.iter().filter(|run| run.needs_jobs()).filter(|run| !inspected(run)).count(),
        "with_more_than_one_attempt": runs.iter().filter(|run| run.attempt > 1).count(),
    })
}

fn run_times_json(runs: &[Run], outcomes: Option<&BTreeMap<u64, Class>>) -> Value {
    let stats = |keep: &dyn Fn(&Run) -> bool| {
        let mut seconds: Vec<i64> = runs
            .iter()
            .filter(|run| run.conclusion.is_some() && keep(run))
            .map(|run| run.updated - run.started)
            .collect();
        seconds.sort_unstable();
        json!({
            "n": seconds.len(),
            "min": seconds.first(),
            "median": seconds.get(seconds.len().saturating_sub(1) / 2),
            "max": seconds.last(),
        })
    };
    json!({
        "success": stats(&|run| run.conclusion.as_deref() == Some("success")),
        "failed": outcomes.map(|classes| stats(&|run| {
            matches!(classes.get(&run.id), Some(Class::Failed | Class::FailedThenCancelled))
        })),
    })
}

fn api_json(capture: &Capture) -> Value {
    let limits: Vec<&Value> = capture
        .queue_pages
        .iter()
        .chain(&capture.event_pages)
        .chain(&capture.event_recheck)
        .map(|page| &page["data"]["rateLimit"])
        .collect();
    let costs: Option<Vec<u64>> = limits.iter().map(|limit| limit["cost"].as_u64()).collect();
    json!({
        "graphql_cost": costs.filter(|costs| !costs.is_empty()).map(|costs| costs.iter().sum::<u64>()),
        "graphql_remaining": limits.last().and_then(|limit| limit["remaining"].as_u64()),
        "rest_reads": capture.run_pages.len() + capture.jobs.len(),
    })
}

/// Render the JSON report. A null section prints `not established`, and the
/// reasons follow the table.
pub(super) fn render_markdown(report: &Value) -> String {
    let show = |pointer: &str| match report.pointer(pointer) {
        None | Some(Value::Null) => "not established".to_string(),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Object(map)) if map.is_empty() => "none".to_string(),
        Some(Value::Object(map)) => map
            .iter()
            .map(|(key, value)| format!("{} {value}", cell(key)))
            .collect::<Vec<_>>()
            .join(", "),
        Some(value) => value.to_string(),
    };
    let mut out = format!(
        "# Merge queue health\n\n{} from {} to {} ({} h). Advisory only.\n\n| Measure | Value |\n| --- | --- |\n",
        show("/repo"),
        show("/window/start"),
        show("/window/end"),
        show("/window/hours"),
    );
    for (label, pointer) in [
        ("Queue length now", "/queue/length"),
        ("Queue entries by state", "/queue/by_state"),
        ("Merges", "/merges/count"),
        ("Merges per hour", "/merges/per_hour"),
        ("Additions", "/additions/events"),
        ("Pull requests added", "/additions/distinct_prs"),
        ("Removals without a merge", "/ejections/count"),
        ("Removals by reason", "/ejections/by_reason"),
        (
            "Manual removals by the queue bot",
            "/ejections/manual_by_queue_bot",
        ),
        ("Manual removals by a person", "/ejections/manual_by_person"),
        ("Net change per hour", "/net_flow_per_hour"),
        ("Group runs", "/groups/runs"),
        ("Passed", "/groups/success"),
        ("Failed", "/groups/failure"),
        ("Failed, then cancelled", "/groups/failed_then_cancelled"),
        ("Superseded", "/groups/superseded"),
        ("Cancelled, cause unknown", "/groups/cancelled_unknown"),
        ("In progress", "/groups/in_progress"),
        (
            "Failed or cancelled runs not inspected",
            "/groups/not_inspected",
        ),
        ("Rebuilt groups", "/restarts/count"),
        (
            "Pull requests with a rebuilt group",
            "/restarts/prs_affected",
        ),
        ("Passing run seconds", "/run_time_seconds/success"),
        ("Failing run seconds", "/run_time_seconds/failed"),
    ] {
        out.push_str(&format!("| {label} | {} |\n", show(pointer)));
    }
    if let Some(reasons) = report["completeness"]["reasons"].as_array()
        && !reasons.is_empty()
    {
        out.push_str("\n## Not established\n\n");
        for reason in reasons.iter().filter_map(Value::as_str) {
            out.push_str(&format!("- {}\n", cell(reason)));
        }
    }
    if let Some(hours) = report["hourly"].as_array() {
        out.push_str(
            "\n## By hour\n\n| Hour from | Merges | Additions | Removals without a merge |\n| --- | --- | --- | --- |\n",
        );
        for hour in hours {
            out.push_str(&format!(
                "| {} | {} | {} | {} |\n",
                hour["start"].as_str().unwrap_or_default(),
                hour["merges"],
                hour["additions"],
                hour["ejections"]
            ));
        }
    }
    out
}

fn cell(text: &str) -> String {
    text.replace(['\r', '\n'], " ").replace('|', "\\|")
}
