use super::*;
use serde_json::json;

const NOW: &str = "2026-12-26T12:00:00Z";
const BASE_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const BASE_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn check(report: &Value, pointer: &str, want: Value) -> Result<(), String> {
    let got = report.pointer(pointer);
    if got == Some(&want) {
        Ok(())
    } else {
        Err(format!("{pointer}: expected {want}, got {got:?}"))
    }
}

fn expect_gap(health: &summary::Health, pointer: &str, reason: &str) -> Result<(), String> {
    check(&health.json, pointer, Value::Null)?;
    let reasons = health.json["completeness"]["reasons"].to_string();
    if reasons.contains(reason) {
        Ok(())
    } else {
        Err(format!("{pointer} is null for another reason: {reasons}"))
    }
}

fn graphql(connection: &str, body: Value) -> Value {
    json!({"data": {
        "rateLimit": {"cost": 1, "remaining": 4000},
        "repository": {"nameWithOwner": REPO, connection: body},
    }})
}

fn queue_page(total: u64, more: bool, entries: &[(u64, &str)]) -> Value {
    let nodes: Vec<Value> = entries
        .iter()
        .map(|(pr, state)| {
            json!({"position": 1, "state": state, "enqueuedAt": "2026-12-26T09:00:00Z",
                "pullRequest": {"number": pr}})
        })
        .collect();
    graphql(
        "mergeQueue",
        json!({"entries": {"totalCount": total,
            "pageInfo": {"hasNextPage": more, "endCursor": "q"}, "nodes": nodes}}),
    )
}

fn events_page(more: bool, prs: &[Value]) -> Value {
    graphql(
        "pullRequests",
        json!({"pageInfo": {"hasNextPage": more, "endCursor": "e"}, "nodes": prs}),
    )
}

fn pull(number: u64, merged_at: Option<&str>, events: &[Value]) -> Value {
    json!({"number": number, "updatedAt": "2026-12-26T11:30:00Z", "mergedAt": merged_at,
        "timelineItems": {"pageInfo": {"hasPreviousPage": false}, "nodes": events}})
}

fn added(id: &str, at: &str) -> Value {
    json!({"__typename": "AddedToMergeQueueEvent", "id": id, "createdAt": at})
}

fn removed(id: &str, at: &str, reason: Value, actor: Value) -> Value {
    json!({"__typename": "RemovedFromMergeQueueEvent", "id": id, "createdAt": at,
        "reason": reason, "actor": actor})
}

fn person() -> Value {
    json!({"__typename": "User", "login": "someone"})
}

fn queue_bot() -> Value {
    json!({"__typename": "Bot", "login": "github-merge-queue"})
}

fn run_row(id: u64, pr: u64, base: &str, at: &str, conclusion: Option<&str>) -> Value {
    json!({"id": id, "event": "merge_group", "head_branch": format!("gh-readonly-queue/main/pr-{pr}-{base}"),
        "status": if conclusion.is_some() { "completed" } else { "in_progress" },
        "conclusion": conclusion, "created_at": at, "run_started_at": at,
        "updated_at": "2026-12-26T12:00:00Z", "run_attempt": 1})
}

fn job(name: &str, conclusion: &str, steps: &[(&str, &str)]) -> Value {
    let steps: Vec<Value> = steps
        .iter()
        .map(|(name, conclusion)| json!({"name": name, "conclusion": conclusion}))
        .collect();
    json!({"name": name, "status": "completed", "conclusion": conclusion, "steps": steps})
}

/// A complete capture of an empty 24-hour window.
fn capture() -> Capture {
    Capture {
        schema_version: SCHEMA_VERSION.to_string(),
        packet_kind: PAGES_KIND.to_string(),
        repo: REPO.to_string(),
        captured_at: NOW.to_string(),
        hours: 24,
        queue_pages: vec![queue_page(0, false, &[])],
        event_pages: vec![events_page(false, &[])],
        event_recheck: Some(events_page(false, &[])),
        run_pages: vec![json!({"total_count": 0, "workflow_runs": []})],
        ..Capture::default()
    }
}

fn with_pulls(prs: &[Value]) -> Capture {
    Capture {
        event_pages: vec![events_page(false, prs)],
        ..capture()
    }
}

fn with_runs(mut capture: Capture, runs: &[Value], jobs: &[(u64, Vec<Value>)]) -> Capture {
    capture.run_pages = vec![json!({"total_count": runs.len(), "workflow_runs": runs})];
    capture.jobs = jobs
        .iter()
        .map(|(id, jobs)| {
            (
                id.to_string(),
                json!({"total_count": jobs.len(), "jobs": jobs}),
            )
        })
        .collect();
    capture
}

#[test]
fn an_empty_complete_window_is_zero() -> Result<(), String> {
    let health = summary::summarize(&capture())?;
    for pointer in [
        "/queue/length",
        "/merges/count",
        "/additions/events",
        "/ejections/count",
        "/groups/runs",
        "/groups/failed_then_cancelled",
        "/restarts/count",
        "/run_time_seconds/success/n",
    ] {
        check(&health.json, pointer, json!(0))?;
    }
    check(&health.json, "/completeness/reasons", json!([]))?;
    check(
        &health.json,
        "/run_time_seconds/success/median",
        Value::Null,
    )
}

#[test]
fn a_merge_is_not_an_ejection_and_removals_split_by_actor() -> Result<(), String> {
    let health = summary::summarize(&with_pulls(&[
        pull(
            1,
            Some("2026-12-26T11:59:59Z"),
            &[
                added("a1", "2026-12-26T10:00:00Z"),
                removed("r1", "2026-12-26T11:59:59Z", json!("merged"), queue_bot()),
            ],
        ),
        pull(
            2,
            None,
            &[
                removed("r2", "2026-12-26T10:00:00Z", json!("manual"), queue_bot()),
                removed("r3", "2026-12-26T10:00:00Z", json!("manual"), person()),
                removed("r4", "2026-12-26T10:00:00Z", json!("manual"), Value::Null),
                removed(
                    "r5",
                    "2026-12-26T10:00:00Z",
                    json!("A new reason"),
                    person(),
                ),
                removed("r6", "2026-12-26T10:00:00Z", Value::Null, person()),
            ],
        ),
        pull(3, Some("2026-12-26T11:00:00Z"), &[]),
    ]))?;
    check(&health.json, "/merges/count", json!(2))?;
    check(&health.json, "/merges/merged_removals", json!(1))?;
    check(
        &health.json,
        "/merges/prs_merged_without_removal_event",
        json!([3]),
    )?;
    check(&health.json, "/ejections/count", json!(5))?;
    check(
        &health.json,
        "/ejections/by_reason",
        json!({"manual": 3, "A new reason": 1, "unknown": 1}),
    )?;
    check(&health.json, "/ejections/manual_by_queue_bot", json!(1))?;
    check(&health.json, "/ejections/manual_by_person", json!(1))?;
    check(&health.json, "/ejections/manual_by_unknown", json!(1))?;
    // One addition, two merges and five ejections over 24 hours.
    check(&health.json, "/net_flow_per_hour", json!(-0.25))?;
    check(&health.json, "/hourly/23/merges", json!(2))?;
    check(&health.json, "/hourly/22/ejections", json!(5))
}

#[test]
fn the_window_start_is_included_and_a_repeated_event_counts_once() -> Result<(), String> {
    let row = pull(
        1,
        Some("2026-12-25T11:59:59Z"),
        &[
            added("before", "2026-12-25T11:59:59Z"),
            added("at-start", "2026-12-25T12:00:00Z"),
        ],
    );
    let mut capture = with_pulls(std::slice::from_ref(&row));
    capture.event_recheck = Some(events_page(false, &[row]));
    let health = summary::summarize(&capture)?;
    check(&health.json, "/additions/events", json!(1))?;
    check(&health.json, "/hourly/0/additions", json!(1))?;
    check(&health.json, "/merges/count", json!(0))
}

#[test]
fn incomplete_events_are_null_and_not_zero() -> Result<(), String> {
    let mut truncated = pull(7, None, &[added("a", "2026-12-26T10:00:00Z")]);
    truncated["timelineItems"]["pageInfo"]["hasPreviousPage"] = json!(true);
    let health = summary::summarize(&with_pulls(&[truncated.clone()]))?;
    for pointer in [
        "/merges",
        "/additions",
        "/ejections",
        "/hourly",
        "/restarts",
    ] {
        expect_gap(&health, pointer, "pull request 7 has more queue events")?;
    }
    if !health.unreadable.is_empty() {
        return Err("a reached limit was reported as an unreadable answer".to_string());
    }

    // The same truncation is harmless once the read events predate the window.
    truncated["timelineItems"]["nodes"][0]["createdAt"] = json!("2026-12-24T10:00:00Z");
    let health = summary::summarize(&with_pulls(&[truncated]))?;
    check(&health.json, "/additions/events", json!(0))?;

    let mut capped = capture();
    capped.event_pages = vec![events_page(true, &[pull(1, None, &[])])];
    expect_gap(&summary::summarize(&capped)?, "/merges", "page cap")?;

    let mut busy = capture();
    let mut newest = pull(1, None, &[]);
    newest["updatedAt"] = json!("2026-12-26T12:00:05Z");
    busy.event_recheck = Some(events_page(true, &[newest]));
    expect_gap(
        &summary::summarize(&busy)?,
        "/merges",
        "one page can recheck",
    )
}

#[test]
fn an_errors_entry_beside_partial_data_is_unreadable() -> Result<(), String> {
    let mut capture = capture();
    capture.queue_pages[0]["errors"] = json!([{"message": "Something went wrong"}]);
    capture.event_pages[0]["errors"] = json!([{"message": "Something else"}]);
    capture.run_pages = vec![json!({"message": "Not Found"})];
    let health = summary::summarize(&capture)?;
    expect_gap(&health, "/queue", "Something went wrong")?;
    expect_gap(&health, "/merges", "Something else")?;
    expect_gap(&health, "/groups", "Not Found")?;
    expect_gap(&health, "/run_time_seconds", "Not Found")?;
    if health.unreadable.len() != 3 {
        return Err(format!(
            "unexpected unreadable list {:?}",
            health.unreadable
        ));
    }
    let markdown = summary::render_markdown(&health.json);
    if !markdown.contains("| Merges | not established |") || !markdown.contains("Not Found") {
        return Err(format!("the page hides the gap:\n{markdown}"));
    }
    Ok(())
}

#[test]
fn a_queue_that_moved_or_was_cut_short_has_no_length() -> Result<(), String> {
    let mut moved = capture();
    moved.queue_pages = vec![
        queue_page(2, true, &[(1, "QUEUED")]),
        queue_page(3, false, &[(2, "QUEUED")]),
    ];
    expect_gap(&summary::summarize(&moved)?, "/queue", "queue changed")?;
    let mut short = capture();
    short.queue_pages = vec![queue_page(2, true, &[(1, "QUEUED")])];
    expect_gap(&summary::summarize(&short)?, "/queue", "read 1 of 2")?;
    let mut whole = capture();
    whole.queue_pages = vec![
        queue_page(2, true, &[(1, "QUEUED")]),
        queue_page(2, false, &[(2, "AWAITING_CHECKS")]),
    ];
    let health = summary::summarize(&whole)?;
    check(&health.json, "/queue/length", json!(2))?;
    check(
        &health.json,
        "/queue/by_state",
        json!({"QUEUED": 1, "AWAITING_CHECKS": 1}),
    )
}

#[test]
fn a_failed_group_is_told_apart_from_a_superseded_one() -> Result<(), String> {
    let at = "2026-12-26T11:50:00Z";
    let gates = "Ripr Rust Small on GitHub Hosted / Rust gates";
    let stop = "Stop the merge group after a hosted gate failure";
    let guard = "Check native queue group before Clippy";
    let result = "Ripr Rust Small Result";
    let runs = [
        run_row(1, 1, BASE_A, at, Some("cancelled")),
        run_row(2, 2, BASE_A, at, Some("cancelled")),
        run_row(3, 3, BASE_A, at, Some("cancelled")),
        run_row(4, 4, BASE_A, at, Some("failure")),
        run_row(5, 5, BASE_A, at, Some("failure")),
        run_row(6, 6, BASE_A, at, Some("cancelled")),
        run_row(7, 7, BASE_A, at, Some("success")),
        run_row(8, 8, BASE_A, at, None),
    ];
    let jobs = [
        // A gate failed and the stop job cancelled the rest.
        (
            1,
            vec![
                job(gates, "failure", &[("Run gates", "failure")]),
                job(stop, "success", &[]),
            ],
        ),
        // The guard failed the gate job, which fires the same stop job.
        (
            2,
            vec![
                job(gates, "failure", &[(guard, "failure")]),
                job(stop, "success", &[]),
                job(result, "failure", &[("Result", "failure")]),
            ],
        ),
        // Only the Result job failed, as it does for every cancelled group.
        (
            3,
            vec![
                job(gates, "cancelled", &[]),
                job(result, "failure", &[("Result", "failure")]),
            ],
        ),
        (4, vec![job(gates, "failure", &[("Run gates", "failure")])]),
        (5, vec![job(gates, "failure", &[(guard, "failure")])]),
        // One lane failed its own step and another met the guard.
        (
            6,
            vec![
                job(gates, "failure", &[("Run gates", "failure")]),
                job(
                    "tests / Rust tests shard 1 of 2",
                    "failure",
                    &[(guard, "failure")],
                ),
            ],
        ),
    ];
    let health = summary::summarize(&with_runs(capture(), &runs, &jobs))?;
    check(&health.json, "/groups/failed_then_cancelled", json!(2))?;
    check(&health.json, "/groups/superseded", json!(2))?;
    check(&health.json, "/groups/cancelled_unknown", json!(1))?;
    check(&health.json, "/groups/failure", json!(1))?;
    check(&health.json, "/groups/success", json!(1))?;
    check(&health.json, "/groups/in_progress", json!(1))?;
    // The running group and the cancelled groups stay out of the passing times.
    check(
        &health.json,
        "/run_time_seconds/success",
        json!({"n": 1, "min": 600, "median": 600, "max": 600}),
    )?;
    check(&health.json, "/run_time_seconds/failed/n", json!(3))
}

#[test]
fn uninspected_cancelled_runs_leave_the_split_null() -> Result<(), String> {
    let runs = [
        run_row(1, 1, BASE_A, "2026-12-26T11:00:00Z", Some("cancelled")),
        run_row(2, 2, BASE_A, "2026-12-26T11:00:00Z", Some("success")),
    ];
    let health = summary::summarize(&with_runs(capture(), &runs, &[]))?;
    for class in [
        "failure",
        "failed_then_cancelled",
        "superseded",
        "cancelled_unknown",
    ] {
        expect_gap(
            &health,
            &format!("/groups/{class}"),
            "1 failed or cancelled runs",
        )?;
    }
    check(&health.json, "/groups/not_inspected", json!(1))?;
    check(&health.json, "/groups/success", json!(1))?;
    check(&health.json, "/run_time_seconds/failed", Value::Null)?;

    let mut short = with_runs(capture(), &runs, &[]);
    short.run_pages[0]["total_count"] = json!(1_200);
    expect_gap(&summary::summarize(&short)?, "/groups", "read 2 of 1200")
}

#[test]
fn a_rebuild_is_a_new_base_within_one_stay() -> Result<(), String> {
    let first = run_row(1, 9, BASE_A, "2026-12-26T09:00:00Z", Some("cancelled"));
    let second = run_row(2, 9, BASE_B, "2026-12-26T10:00:00Z", Some("success"));
    let jobs = [(1, vec![job("Rust gates", "cancelled", &[])])];
    let one_stay = [added("a", "2026-12-26T08:59:00Z")];
    let two_stays = [
        added("a", "2026-12-26T08:59:00Z"),
        removed("r", "2026-12-26T09:30:00Z", json!("manual"), person()),
        added("b", "2026-12-26T09:59:00Z"),
    ];
    for (events, restarts, superseded) in [(&one_stay[..], 1, 1), (&two_stays[..], 0, 0)] {
        let health = summary::summarize(&with_runs(
            with_pulls(&[pull(9, None, events)]),
            &[first.clone(), second.clone()],
            &jobs,
        ))?;
        check(&health.json, "/restarts/count", json!(restarts))?;
        check(&health.json, "/restarts/prs_affected", json!(restarts))?;
        check(&health.json, "/groups/superseded", json!(superseded))?;
        check(
            &health.json,
            "/groups/cancelled_unknown",
            json!(1 - superseded),
        )?;
    }
    Ok(())
}

#[test]
fn collecting_pages_reads_only_and_replays_the_same_report() -> Result<(), String> {
    let now = parse_rfc3339_epoch_seconds(NOW)?;
    let mut calls: Vec<Vec<String>> = Vec::new();
    let mut run = run_row(5, 1, BASE_A, "2026-12-26T11:00:00Z", Some("cancelled"));
    run["head_commit"] = json!({"author": {"email": "someone@example.invalid"}});
    let mut old = pull(2, None, &[]);
    old["updatedAt"] = json!("2026-12-20T00:00:00Z");
    let live = collect(now, 24, &mut |args| {
        calls.push(args.to_vec());
        let text = args.join(" ");
        Ok(if text.contains("mergeQueue(branch") {
            queue_page(1, false, &[(1, "QUEUED")])
        } else if text.contains("pullRequests(first") {
            // Another page exists, but this one already reaches past the start.
            events_page(
                true,
                &[
                    pull(1, None, &[added("a", "2026-12-26T10:00:00Z")]),
                    old.clone(),
                ],
            )
        } else if text.contains("/jobs?") {
            json!({"total_count": 0, "jobs": []})
        } else {
            json!({"total_count": 1, "workflow_runs": [run.clone()]})
        })
    });
    if calls.len() != 5 {
        return Err(format!("expected five reads, got {calls:?}"));
    }
    for args in &calls {
        let query = args.iter().any(|arg| arg.starts_with("query=query(")) && args[1] == "graphql";
        let get = args.windows(2).any(|pair| pair == ["--method", "GET"]);
        if query == get || args.join(" ").to_ascii_lowercase().contains("mutation") {
            return Err(format!("not a read-only request: {args:?}"));
        }
    }
    if !calls[3]
        .join(" ")
        .contains("created=%3E%3D2026-12-25T12:00:00Z")
    {
        return Err(format!(
            "the run list does not start at the window: {:?}",
            calls[3]
        ));
    }
    let health = summary::summarize(&live)?;
    check(&health.json, "/completeness/reasons", json!([]))?;
    check(&health.json, "/additions/events", json!(1))?;
    check(&health.json, "/api/graphql_cost", json!(3))?;

    let saved = serde_json::to_string(&live).map_err(|err| err.to_string())?;
    if saved.contains("someone@example.invalid") {
        return Err("saved pages keep commit authors".to_string());
    }
    let replay = summary::summarize(&load_capture(&saved, None)?)?;
    if replay.json != health.json {
        return Err("a replay gives another report".to_string());
    }
    check(
        &summary::summarize(&load_capture(&saved, Some(1))?)?.json,
        "/additions/events",
        json!(0),
    )?;
    if load_capture(&saved, Some(25)).is_ok() || load_capture("{}", None).is_ok() {
        return Err("unusable saved pages were accepted".to_string());
    }
    Ok(())
}

#[test]
fn refused_reads_are_recorded_and_end_only_their_section() -> Result<(), String> {
    let now = parse_rfc3339_epoch_seconds(NOW)?;
    let refused = summary::summarize(&collect(now, 24, &mut |args| {
        if args[1] == "graphql" {
            decode_answer(
                "gh api graphql",
                false,
                "",
                "HTTP 403: API rate limit exceeded",
            )
        } else {
            decode_answer("gh api GET runs", true, "<html>", "")
        }
    }))?;
    expect_gap(&refused, "/queue", "rate limit exceeded")?;
    expect_gap(&refused, "/merges", "rate limit exceeded")?;
    expect_gap(&refused, "/groups", "other than JSON")?;
    check(&refused.json, "/api/graphql_cost", Value::Null)?;
    if refused.unreadable.len() != 3 {
        return Err(format!("refusals were lost: {:?}", refused.unreadable));
    }

    // A repeated cursor would otherwise page forever over the same rows.
    let repeated = summary::summarize(&collect(now, 24, &mut |args| {
        Ok(if args.join(" ").contains("mergeQueue(branch") {
            queue_page(200, true, &[(1, "QUEUED")])
        } else if args[1] == "graphql" {
            events_page(false, &[])
        } else {
            json!({"total_count": 0, "workflow_runs": []})
        })
    }))?;
    expect_gap(&repeated, "/queue", "repeated a pagination cursor")?;
    check(&repeated.json, "/merges/count", json!(0))?;

    // Refused job reads hide the split but keep the run counts.
    let no_jobs = summary::summarize(&collect(now, 24, &mut |args| {
        let text = args.join(" ");
        if text.contains("/jobs?") {
            return Err("HTTP 403".to_string());
        }
        Ok(if text.contains("mergeQueue(branch") {
            queue_page(0, false, &[])
        } else if args[1] == "graphql" {
            events_page(false, &[])
        } else {
            json!({"total_count": 1, "workflow_runs":
                [run_row(5, 1, BASE_A, "2026-12-26T11:00:00Z", Some("cancelled"))]})
        })
    }))?;
    expect_gap(&no_jobs, "/groups/superseded", "HTTP 403")?;
    check(&no_jobs.json, "/groups/runs", json!(1))
}

#[test]
fn options_refuse_bad_hours_and_unknown_flags() -> Result<(), String> {
    let parse =
        |args: &[&str]| parse_options(&args.iter().map(ToString::to_string).collect::<Vec<_>>());
    for args in [
        &["--hours", "0"][..],
        &["--hours", "169"],
        &["--hours", "a day"],
        &["--hours"],
        &["--out", " "],
        &["--post"],
    ] {
        if parse(args).is_ok() {
            return Err(format!("{args:?} was accepted"));
        }
    }
    let options = parse(&["--hours", "168", "--input", "pages.json"])?;
    if options.hours != Some(168) || options.input != Some(PathBuf::from("pages.json")) {
        return Err(format!("unexpected options {options:?}"));
    }
    Ok(())
}

#[test]
fn missing_events_leave_only_the_superseded_split_null() -> Result<(), String> {
    let cancelled = run_row(1, 9, BASE_A, "2026-12-26T09:00:00Z", Some("cancelled"));
    let runs = [
        cancelled.clone(),
        run_row(2, 9, BASE_B, "2026-12-26T10:00:00Z", Some("success")),
        run_row(3, 8, BASE_A, "2026-12-26T09:00:00Z", Some("failure")),
        run_row(4, 7, BASE_A, "2026-12-26T09:00:00Z", Some("cancelled")),
    ];
    let guard = [("Check native queue group before Clippy", "failure")];
    let jobs = [
        (1, vec![job("Rust gates", "cancelled", &[])]),
        (
            3,
            vec![job("Rust gates", "failure", &[("Run gates", "failure")])],
        ),
        (4, vec![job("Rust gates", "failure", &guard)]),
    ];
    let mut refused = with_runs(capture(), &runs, &jobs);
    refused
        .failures
        .insert("events".to_string(), "HTTP 502".to_string());
    let mut capped = with_runs(capture(), &runs, &jobs);
    capped.event_pages = vec![events_page(true, &[pull(1, None, &[])])];
    for (capture, unreadable) in [(refused, 1), (capped, 0)] {
        let health = summary::summarize(&capture)?;
        for pointer in ["/groups/superseded", "/groups/cancelled_unknown"] {
            expect_gap(&health, pointer, "1 cancelled runs need the missing queue")?;
        }
        check(&health.json, "/completeness/run_outcomes", json!(false))?;
        // The events do not decide which groups failed.
        check(&health.json, "/groups/failure", json!(1))?;
        check(&health.json, "/groups/failed_then_cancelled", json!(0))?;
        check(&health.json, "/run_time_seconds/failed/n", json!(1))?;
        if health.unreadable.len() != unreadable {
            return Err(format!("unexpected refusals {:?}", health.unreadable));
        }
    }

    // Without a later group on another base there is nothing left to decide.
    let mut alone = with_runs(capture(), &[cancelled], &jobs[..1]);
    alone
        .failures
        .insert("events".to_string(), "HTTP 502".to_string());
    let health = summary::summarize(&alone)?;
    check(&health.json, "/groups/superseded", json!(0))?;
    check(&health.json, "/groups/cancelled_unknown", json!(1))?;
    check(&health.json, "/completeness/run_outcomes", json!(true))
}

#[test]
fn job_reads_stop_at_the_limit_and_take_cancelled_runs_first() -> Result<(), String> {
    let now = parse_rfc3339_epoch_seconds(NOW)?;
    // GitHub lists runs newest first, so the cancelled run is on the last page.
    let mut runs: Vec<Value> = (1000..1101)
        .map(|id| run_row(id, id, BASE_A, "2026-12-26T11:00:00Z", Some("failure")))
        .collect();
    runs.push(run_row(
        1,
        1,
        BASE_A,
        "2026-12-26T09:00:00Z",
        Some("cancelled"),
    ));
    let mut inspected = Vec::new();
    let captured = collect(now, 24, &mut |args| {
        let text = args.join(" ");
        Ok(if text.contains("mergeQueue(branch") {
            queue_page(0, false, &[])
        } else if args[1] == "graphql" {
            events_page(false, &[])
        } else if text.contains("/jobs?") {
            inspected.push(text);
            json!({"total_count": 1, "jobs": [job("Rust gates", "cancelled", &[])]})
        } else if text.ends_with("&page=1") {
            json!({"total_count": runs.len(), "workflow_runs": runs[..100]})
        } else {
            json!({"total_count": runs.len(), "workflow_runs": runs[100..]})
        })
    });
    if inspected.len() != 100 || !inspected[0].contains("/runs/1/jobs?") {
        return Err(format!(
            "{} job reads, the first {:?}",
            inspected.len(),
            inspected.first()
        ));
    }
    let health = summary::summarize(&captured)?;
    check(&health.json, "/groups/runs", json!(102))?;
    check(&health.json, "/groups/inspected", json!(100))?;
    check(&health.json, "/groups/not_inspected", json!(2))?;
    expect_gap(&health, "/groups/superseded", "(limit 100)")
}

#[test]
fn the_workflows_still_use_the_names_the_classifier_reads() -> Result<(), String> {
    let routed = include_str!("../../../../../.github/workflows/routed-rust.yml");
    let gates = include_str!("../../../../../.github/workflows/rust-gates.yml");
    let shards = include_str!("../../../../../.github/workflows/rust-test-shards.yml");
    for (file, workflow) in [("routed", routed), ("gates", gates), ("shards", shards)] {
        let mut step = "";
        let mut guards = 0;
        for line in workflow.lines() {
            if let Some(start) = line.strip_prefix("      - ") {
                step = start;
            }
            if line.contains("uses: ") && line.ends_with("/.github/actions/queue-group-current") {
                guards += 1;
                if !step.starts_with(&format!("name: {}", summary::GUARD_STEP)) {
                    return Err(format!("{file}: a queue guard step is `{step}`"));
                }
            }
        }
        if guards == 0 {
            return Err(format!("{file}: no queue guard step was found"));
        }
    }
    let has_job = |workflow: &str, name: &str| {
        workflow
            .lines()
            .any(|line| line == format!("    name: {name}"))
    };
    for (workflow, name) in [
        (routed, summary::SWEEP_JOB.to_string()),
        (routed, format!("{}gate failure", summary::STOP_JOB)),
        (routed, format!("{}test failure", summary::STOP_JOB)),
        (shards, summary::VERIFY_JOB.to_string()),
    ] {
        if !has_job(workflow, &name) {
            return Err(format!("no workflow job is named `{name}`"));
        }
    }
    let result = format!("'{}'", summary::RESULT_JOB);
    if !routed
        .lines()
        .any(|line| line.starts_with("    name: ") && line.contains(&result))
    {
        return Err(format!("no workflow job is named {result}"));
    }
    Ok(())
}
