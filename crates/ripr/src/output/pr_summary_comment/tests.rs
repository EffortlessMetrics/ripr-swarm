#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;

fn row(file: &str, line: u64) -> Value {
    json!({
        "seam": { "file": file, "line": line },
        "placement": {"path":file, "line":line, "mode":"exact_seam_line"},
        "owner": "src/lib.rs::discount",
        "kind": "predicate_boundary",
        "missing_discriminator": "5 (equality boundary)",
        "llm_guidance": { "repair_command": "ripr agent repair --root . --seam-id abc --phase before" },
    })
}

fn guidance(rows: Vec<Value>) -> Value {
    json!({ "comments": rows, "summary": { "summary_only": 0 }, "analysis_outcome": { "analysis_complete": true } })
}

const RUN: &str = "https://github.com/o/r/actions/runs/1";
const RECORDED_HEAD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const OTHER_HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

#[test]
fn guidance_head_identity_is_compared_only_when_both_sides_are_comparable() {
    let guidance = json!({
        "head": "HEAD",
        "run_receipt": { "head_sha": RECORDED_HEAD },
    });
    assert_eq!(head_identity_mismatch(&guidance, RECORDED_HEAD), None);
    assert_eq!(head_identity_mismatch(&guidance, "aaaaaaaa"), None);
    assert_eq!(head_identity_mismatch(&guidance, "AAAAAAAA"), None);
    let mismatch = head_identity_mismatch(&guidance, OTHER_HEAD);
    assert!(
        mismatch.as_deref().is_some_and(|err| {
            err.contains("pr identity mismatch")
                && err.contains(OTHER_HEAD)
                && err.contains(RECORDED_HEAD)
        }),
        "mismatch was not named: {mismatch:?}"
    );

    let fallback = json!({ "head": RECORDED_HEAD });
    assert!(head_identity_mismatch(&fallback, OTHER_HEAD).is_some());
    for recorded in ["HEAD", "main", "aaaaaaaa"] {
        let symbolic = json!({ "run_receipt": { "head_sha": recorded } });
        assert_eq!(
            head_identity_mismatch(&symbolic, OTHER_HEAD),
            None,
            "{recorded} is not a resolved full head"
        );
    }
}

#[test]
fn a_clean_pull_request_gets_no_comment() {
    let request = summary_request(
        &guidance(vec![]),
        &json!([]),
        "7",
        "abcdef0123",
        RUN,
        &GateState::default(),
    );
    assert_eq!(request, None);
}

#[test]
fn unlisted_preview_language_files_start_no_comment_but_are_never_called_clean()
-> Result<(), String> {
    // #17884: the review report lists Rust seams only. Changed Python or
    // TypeScript files give this comment no row to show, so they start no
    // comment; an existing comment must not turn into a clean statement.
    let mut preview = guidance(vec![]);
    preview["warnings"] = json!([{
        "kind": "other",
        "message": "preview_language_findings_not_projected: findings for the changed preview-language files (app.py) are not projected",
    }]);
    let fresh = summary_request(&preview, &json!([]), "7", "ab", RUN, &GateState::default());
    assert_eq!(fresh, None);
    let pages = json!([[{
        "id": 41, "body": format!("{SUMMARY_MARKER}\nold"),
        "user": { "login": "github-actions[bot]", "type": "Bot" }
    }]]);
    let update = summary_request(&preview, &pages, "7", "ab", RUN, &GateState::default())
        .ok_or("expected the earlier comment to be updated")?;
    let body = update.payload["body"].as_str().ok_or("body")?;
    assert!(body.contains("not a clean result for them"), "{body}");
    assert!(!body.contains("found no weak-evidence"), "{body}");
    // Discriminating alternate: the same update without the warning is clean.
    let clean = summary_request(
        &guidance(vec![]),
        &pages,
        "7",
        "ab",
        RUN,
        &GateState::default(),
    )
    .ok_or("expected the earlier comment to be updated")?;
    let body = clean.payload["body"].as_str().ok_or("body")?;
    assert!(body.contains("found no weak-evidence"), "{body}");
    Ok(())
}

#[test]
fn an_incomplete_analysis_is_never_reported_as_clean() -> Result<(), String> {
    let incomplete = json!({ "comments": [], "summary": { "summary_only": 0 }, "analysis_outcome": { "analysis_complete": false } });
    let request = summary_request(
        &incomplete,
        &json!([]),
        "7",
        "ab",
        RUN,
        &GateState::default(),
    )
    .ok_or("expected a comment")?;
    let body = request.payload["body"].as_str().ok_or("body")?;
    assert!(body.contains("did not complete"));
    assert!(!body.contains("found no weak-evidence"));
    // An outcome the producer did not state is not a clean result either.
    let missing = json!({ "comments": [], "summary": { "summary_only": 0 } });
    assert!(summary_request(&missing, &json!([]), "7", "ab", RUN, &GateState::default()).is_some());
    Ok(())
}

#[test]
fn a_repair_command_is_shown_whole_or_not_at_all() -> Result<(), String> {
    let mut long = row("a.rs", 1);
    long["llm_guidance"]["repair_command"] = json!(format!("ripr {}", "x".repeat(500)));
    let request = summary_request(
        &guidance(vec![long]),
        &json!([]),
        "7",
        "ab",
        RUN,
        &GateState::default(),
    )
    .ok_or("expected a request")?;
    assert!(
        !request.payload["body"]
            .as_str()
            .ok_or("body")?
            .contains("Start the top repair")
    );
    let mut spoofed = row("a.rs", 1);
    spoofed["llm_guidance"]["repair_command"] = json!("ripr x; rm -rf ~");
    let request = summary_request(
        &guidance(vec![spoofed]),
        &json!([]),
        "7",
        "ab",
        RUN,
        &GateState::default(),
    )
    .ok_or("expected a request")?;
    assert!(
        !request.payload["body"]
            .as_str()
            .ok_or("body")?
            .contains("rm -rf")
    );
    Ok(())
}

#[test]
fn findings_create_one_comment_on_the_pull_request() -> Result<(), String> {
    let request = summary_request(
        &guidance(vec![row("src/lib.rs", 2)]),
        &json!([[]]),
        "7",
        "abcdef0123",
        RUN,
        &GateState::default(),
    )
    .ok_or("expected a request")?;
    assert_eq!(request.method, "POST");
    assert_eq!(request.endpoint, "issues/7/comments");
    let body = request.payload["body"].as_str().ok_or("body")?;
    assert!(body.starts_with(SUMMARY_MARKER));
    assert!(body.contains("| `src/lib.rs:2` |"));
    // #17807: the third cell is prose (what the tests may miss), not code.
    assert!(body.contains("| 5 (equality boundary) |"), "{body}");
    assert!(body.contains("ripr agent repair"));
    assert!(body.contains(&format!("]({RUN})")));
    assert!(body.contains("`abcdef0`"));
    Ok(())
}

#[test]
fn a_rerun_updates_the_bot_comment_even_when_the_findings_are_gone() -> Result<(), String> {
    let pages = json!([[{
        "id": 41, "body": format!("{SUMMARY_MARKER}\nold"),
        "user": { "login": "github-actions[bot]", "type": "Bot" }
    }]]);
    let request = summary_request(
        &guidance(vec![]),
        &pages,
        "7",
        "abcdef0",
        RUN,
        &GateState::default(),
    )
    .ok_or("expected an update")?;
    assert_eq!(request.method, "PATCH");
    assert_eq!(request.endpoint, "issues/comments/41");
    let body = request.payload["body"].as_str().ok_or("body")?;
    assert!(body.contains("found no weak-evidence spots"));
    assert!(body.contains("not a statement that the tests are sufficient"));
    Ok(())
}

#[test]
fn a_forged_marker_from_another_author_is_never_updated() -> Result<(), String> {
    let forged = |login: &str, kind: &str| {
        json!([[{
            "id": 9, "body": format!("{SUMMARY_MARKER}\nhi"),
            "user": { "login": login, "type": kind }
        }]])
    };
    for pages in [
        forged("mallory", "User"),
        forged("github-actions[bot]", "User"),
        forged("other-app[bot]", "Bot"),
    ] {
        let request = summary_request(
            &guidance(vec![row("a.rs", 1)]),
            &pages,
            "7",
            "ab",
            RUN,
            &GateState::default(),
        )
        .ok_or("expected a request")?;
        assert_eq!(request.method, "POST");
    }
    Ok(())
}

#[test]
fn rows_are_capped_and_the_rest_is_counted() -> Result<(), String> {
    let rows = (1..=8).map(|n| row("src/lib.rs", n)).collect();
    let request = summary_request(
        &guidance(rows),
        &json!([]),
        "7",
        "ab",
        RUN,
        &GateState::default(),
    )
    .ok_or("expected a request")?;
    let body = request.payload["body"].as_str().ok_or("body")?;
    assert_eq!(body.matches("| `src/lib.rs:").count(), MAX_ROWS);
    assert!(body.contains("…and 3 more"));
    Ok(())
}

/// #20325: 15 changed boundaries, 10 listed. The comment must not present the
/// 10 it lists as the total.
#[test]
fn findings_past_the_item_limit_are_counted_apart_from_the_listed_ones() -> Result<(), String> {
    let mut capped = guidance((1..=10).map(|n| row("src/lib.rs", n)).collect());
    capped["analysis_scope"] = json!({"cap_omitted_seams": 5,
        "cap_omitted_seams_may_include_changed_lines": true});
    let state = GateState::default();
    let body = body_for(&capped, &state)?;
    assert!(
        body.contains("RIPR reached its item limit: 5 more findings for this change are neither here nor in the full report, so this list may be incomplete."),
        "{body}"
    );
    assert!(
        body.contains("\nAt least 10 changed-behavior spots where"),
        "{body}"
    );
    assert!(body.contains("…and 5 more in the full report."), "{body}");

    // A count that stopped short is a minimum.
    capped["analysis_scope"]["unevaluated_seams"] = json!(3);
    let body = body_for(&capped, &state)?;
    assert!(
        body.contains("limit: at least 5 more findings for"),
        "{body}"
    );

    // Seams never evaluated have no finding count to state.
    capped["analysis_scope"] = json!({"unevaluated_seams": 3});
    let body = body_for(&capped, &state)?;
    assert!(body.contains("\nAt least 10 changed-behavior"), "{body}");
    assert!(!body.contains("reached its item limit"), "{body}");
    assert!(body.contains("may be incomplete"), "{body}");

    // Control: a whole report, and a cap that dropped only unchanged code.
    for scope in [
        json!({"cap_omitted_seams": 0}),
        json!({"cap_omitted_seams": 5, "cap_omitted_seams_may_include_changed_lines": false}),
    ] {
        capped["analysis_scope"] = scope;
        let body = body_for(&capped, &state)?;
        assert!(body.contains("\n10 changed-behavior spots where"), "{body}");
        assert!(!body.contains("item limit"), "{body}");
    }
    Ok(())
}

#[test]
fn text_from_the_analyzed_change_cannot_inject_markup_or_mentions() -> Result<(), String> {
    let mut hostile = row("a|b`.rs", 1);
    hostile["missing_discriminator"] = json!("x`\n@admin <img src=x> | [l](u)");
    let request = summary_request(
        &guidance(vec![hostile]),
        &json!([]),
        "7",
        "ab",
        "https://x.test/a b)",
        &GateState::default(),
    )
    .ok_or("expected a request")?;
    let body = request.payload["body"].as_str().ok_or("body")?;
    assert!(!body.contains("<img"));
    assert!(!body.contains("@admin"));
    assert!(!body.contains("x.test"));
    assert!(body.contains("| `a/b'.rs:1` | `predicate_boundary in src/lib.rs::discount` | x' @\u{200b}admin (img src=x) / \\[l\\](u) |"));
    Ok(())
}

#[test]
fn an_array_only_summary_is_not_reported_as_clean() -> Result<(), String> {
    let g = json!({ "comments": [], "summary": {}, "summary_only": [{"a": 1}, {"a": 2}], "analysis_outcome": { "analysis_complete": true } });
    let request = summary_request(&g, &json!([]), "7", "ab", RUN, &GateState::default())
        .ok_or("expected a comment")?;
    let body = request.payload["body"].as_str().ok_or("body")?;
    assert!(body.contains("2 item(s) lack verified changed-line placement"));
    assert!(!body.contains("more in the full report"));
    assert!(!body.contains("| --- |"));
    assert!(!body.contains("found no weak-evidence"));
    Ok(())
}

#[test]
fn summary_only_items_are_counted_beyond_the_shown_rows() -> Result<(), String> {
    let g = json!({ "comments": [row("a.rs", 1)], "summary": { "summary_only": 3 }, "analysis_outcome": { "analysis_complete": true } });
    let request = summary_request(&g, &json!([]), "7", "ab", RUN, &GateState::default())
        .ok_or("expected a comment")?;
    let body = request.payload["body"].as_str().ok_or("body")?;
    assert!(body.contains("1 changed-behavior spot where"));
    assert!(body.contains("3 item(s) lack verified changed-line placement"));
    assert!(!body.contains("…and"));
    Ok(())
}

fn gate(mode: &str, verdict: Option<GateVerdict>) -> GateState {
    GateState {
        mode: mode.to_string(),
        verdict,
    }
}

fn blocked(place: &str) -> GateVerdict {
    GateVerdict::Blocked {
        mode: "acknowledgeable".to_string(),
        blocking: 2,
        first: Some((
            "weak oracle on changed behavior".to_string(),
            Some(place.to_string()),
        )),
        exception: None,
    }
}

fn body_for(g: &Value, state: &GateState) -> Result<String, String> {
    let request = summary_request(g, &json!([]), "7", "abcdef0123", RUN, state)
        .ok_or("expected a comment")?;
    Ok(request.payload["body"].as_str().ok_or("body")?.to_string())
}

/// #15718: only an advisory job says it does not block merging; every
/// mode the workflow does not mark `continue-on-error` says it can.
#[test]
fn the_footer_says_it_can_block_merging_exactly_when_the_job_can_fail() -> Result<(), String> {
    let findings = guidance(vec![row("src/lib.rs", 2)]);
    for advisory in ["", "visible-only", "VISIBLE-ONLY", "Visible-Only"] {
        // A case variant is refused by the gate, but the workflow's
        // case-insensitive `continue-on-error` test keeps the job advisory.
        let verdict = GateVerdict::from_mode(advisory);
        let body = body_for(&findings, &gate(advisory, verdict))?;
        assert!(
            body.contains("and it does not block merging."),
            "{advisory}: {body}"
        );
        assert!(!body.contains("can block merging"), "{advisory}: {body}");
    }
    for blocking in [
        "acknowledgeable",
        "baseline-check",
        "calibrated-gate",
        "visible_only",
    ] {
        let body = body_for(&findings, &gate(blocking, None))?;
        assert!(
            !body.contains("does not block merging"),
            "{blocking}: {body}"
        );
        assert!(
            body.contains(&format!(
                "`RIPR_GATE_MODE` is set to `{blocking}`, so this check can block merging."
            )),
            "{blocking}: {body}"
        );
    }
    Ok(())
}

/// #15718: a blocked gate leads the comment, before the finding table,
/// and is posted even when no finding row would be.
#[test]
fn a_blocked_gate_is_stated_first_and_always_posted() -> Result<(), String> {
    let state = gate("acknowledgeable", Some(blocked("src/lib.rs:2")));
    let body = body_for(&guidance(vec![row("src/lib.rs", 2)]), &state)?;
    let verdict = "**The RIPR gate blocked this pull request** under `acknowledgeable` mode: 2 blocking gaps. First: `weak oracle on changed behavior` at `src/lib.rs:2`.";
    let at = body.find(verdict).ok_or(body.clone())?;
    let table = body.find("| Where |").ok_or(body.clone())?;
    assert!(at < table, "{body}");
    assert!(body.starts_with(&format!(
        "{SUMMARY_MARKER}\n### RIPR test-evidence review\n\n{verdict}"
    )));

    // No rows and a complete analysis: still a comment, because of the gate.
    assert_eq!(
        summary_request(
            &guidance(vec![]),
            &json!([]),
            "7",
            "ab",
            RUN,
            &gate("acknowledgeable", None)
        ),
        None
    );
    let body = body_for(&guidance(vec![]), &state)?;
    assert!(body.contains(verdict), "{body}");
    Ok(())
}

#[test]
fn a_config_error_and_an_unknown_mode_are_named_as_setup_problems() -> Result<(), String> {
    let config = GateVerdict::ConfigError {
        mode: "baseline-check".to_string(),
        errors: vec!["RIPR_GATE_BASELINE is not set".to_string()],
    };
    let body = body_for(&guidance(vec![]), &gate("baseline-check", Some(config)))?;
    assert!(body.contains("**The RIPR gate could not evaluate this pull request** under `baseline-check` mode. This is a setup problem, not a finding about the code. First error: `RIPR_GATE_BASELINE is not set`."), "{body}");

    let unknown = GateVerdict::from_mode("visible_only").ok_or("refused mode")?;
    let body = body_for(&guidance(vec![]), &gate("visible_only", Some(unknown)))?;
    assert!(
        body.contains(
            "**The RIPR gate did not run**, because `RIPR_GATE_MODE` is not a gate mode: `"
        ),
        "{body}"
    );
    assert!(body.contains("unset it to stay advisory"), "{body}");
    assert!(
        body.contains("is set to `visible_only`, so this check can block merging."),
        "{body}"
    );
    Ok(())
}

#[test]
fn gate_text_from_the_analyzed_change_cannot_inject_markup_or_mentions() -> Result<(), String> {
    let state = gate("acknowledgeable", Some(blocked("a`b|@admin <img>.rs:1")));
    let body = body_for(&guidance(vec![]), &state)?;
    assert!(!body.contains("<img"), "{body}");
    assert!(!body.contains("@admin"), "{body}");
    assert!(
        body.contains("at `a'b/@\u{200b}admin (img).rs:1`."),
        "{body}"
    );
    let hostile_mode = gate("x`\n@team", None);
    let body = body_for(&guidance(vec![row("a.rs", 1)]), &hostile_mode)?;
    assert!(
        body.contains("is set to `x' @\u{200b}team`, so this check"),
        "{body}"
    );
    Ok(())
}

#[test]
fn changed_line_limitation_survives_off_line_context_and_a_bounded_report() -> Result<(), String> {
    let mut g = guidance(vec![]);
    g["summary_only"] = json!([{"summary_reason":"no_safe_changed_line_placement"}]);
    g["suppressed"] = json!([
        {"reason":"static_limitation","file":"src/a.rs","line":7,"on_changed_line":true,"message":"no_static_path in is_stable"},
        {"reason":"suppressed_by_policy","file":"src/a.rs","line":9,"on_changed_line":true,"message":"hidden by policy"}
    ]);
    let body = body_for(&g, &GateState::default())?;
    assert!(body.contains("Changed-line findings requiring manual review: 1"));
    assert!(body.contains("no_static_path in is_stable"));
    assert!(body.contains("RIPR also noted 1 spot in unchanged code near this change"));
    assert!(!body.contains("hidden by policy") && !body.contains("…and"));
    let mut capped = guidance(vec![]);
    capped["analysis_scope"] = json!({"cap_omitted_seams":2});
    let body = body_for(&capped, &GateState::default())?;
    assert!(body.contains("may be incomplete") && !body.contains("found no weak-evidence"));
    Ok(())
}

/// #17806: context rows (unchanged code near the change) and a cap that
/// those rows filled do not make a comment appear; a cap that may have
/// dropped a changed-line seam, or a document that does not say, still
/// discloses an incomplete list.
#[test]
fn context_and_a_context_filled_cap_post_no_comment() -> Result<(), String> {
    let context_row = json!({"summary_reason": "no_safe_changed_line_placement"});
    let mut context_only = guidance(vec![]);
    context_only["summary_only"] = json!([context_row.clone(), context_row.clone()]);
    context_only["summary"] = json!({"summary_only": 2});
    context_only["analysis_scope"] = json!({"cap_omitted_seams": 8,
        "cap_omitted_seams_may_include_changed_lines": false});
    let state = GateState::default();
    assert_eq!(
        summary_request(&context_only, &json!([]), "7", "abcdef0123", RUN, &state),
        None
    );

    // An earlier comment is corrected to the clean text, context last.
    let earlier = json!([[{"id": 5, "user": {"login": "github-actions[bot]", "type": "Bot"},
        "body": "<!-- ripr:summary -->\nold"}]]);
    let request = summary_request(&context_only, &earlier, "7", "abcdef0123", RUN, &state)
        .ok_or("expected an update")?;
    let body = request.payload["body"].as_str().ok_or("body")?;
    assert!(
        body.contains("found no weak-evidence spots on the changed lines"),
        "{body}"
    );
    assert!(
        body.contains("RIPR also noted 2 spots in unchanged code near this change; they are in the full report."),
        "{body}"
    );
    assert!(!body.contains("may be incomplete"), "{body}");

    // A cap that may have dropped a changed-line seam, or a producer that
    // does not say, keeps the incomplete-list disclosure.
    for scope in [
        json!({"cap_omitted_seams": 8, "cap_omitted_seams_may_include_changed_lines": true}),
        json!({"cap_omitted_seams": 8}),
    ] {
        let mut capped = context_only.clone();
        capped["analysis_scope"] = scope.clone();
        let body = body_for(&capped, &state)?;
        assert!(body.contains("may be incomplete"), "{scope}: {body}");
        assert!(!body.contains("found no weak-evidence"), "{scope}: {body}");
    }
    Ok(())
}

/// #17806 with #17884: context rows do not hide changed preview-language
/// files. Together they still start no comment, and an earlier comment is
/// corrected to the not-clean preview note with the context line last.
#[test]
fn context_with_unlisted_preview_files_is_never_called_clean() -> Result<(), String> {
    let mut g = guidance(vec![]);
    g["summary_only"] = json!([{"summary_reason": "no_safe_changed_line_placement"}]);
    g["summary"] = json!({"summary_only": 1});
    g["warnings"] = json!([{
        "kind": "other",
        "message": "preview_language_findings_not_projected: findings for the changed preview-language files (app.py) are not projected",
    }]);
    let state = GateState::default();
    assert_eq!(
        summary_request(&g, &json!([]), "7", "ab", RUN, &state),
        None
    );
    let earlier = json!([[{"id": 5, "user": {"login": "github-actions[bot]", "type": "Bot"},
        "body": "<!-- ripr:summary -->\nold"}]]);
    let request =
        summary_request(&g, &earlier, "7", "ab", RUN, &state).ok_or("expected an update")?;
    let body = request.payload["body"].as_str().ok_or("body")?;
    assert!(!body.contains("found no weak-evidence"), "{body}");
    let preview = body.find("not a clean result for them").ok_or(body)?;
    let context = body
        .find("RIPR also noted 1 spot in unchanged code")
        .ok_or("context")?;
    assert!(preview < context, "{body}");
    Ok(())
}

#[test]
fn context_follows_the_changed_line_table() -> Result<(), String> {
    let mut g = guidance(vec![row("src/lib.rs", 2)]);
    g["summary_only"] = json!([{"summary_reason": "no_safe_changed_line_placement"}]);
    let body = body_for(&g, &GateState::default())?;
    let table = body.find("| Where |").ok_or("table")?;
    let context = body
        .find("RIPR also noted 1 spot in unchanged code")
        .ok_or("context")?;
    assert!(table < context, "{body}");
    Ok(())
}

fn body_of(rows: Vec<Value>) -> Result<String, String> {
    let request = summary_request(
        &guidance(rows),
        &json!([]),
        "7",
        "ab",
        RUN,
        &GateState::default(),
    )
    .ok_or("expected a request")?;
    Ok(request.payload["body"].as_str().ok_or("body")?.to_string())
}

fn limitation_row() -> Value {
    json!({
        "seam": {
            "file": "src/parse.rs",
            "line": 12,
            "expression": "Err(format!(\"input is longer than 64 bytes: {}\", value.len()))",
        },
        "placement": {"path": "src/parse.rs", "line": 12, "mode": "exact_seam_line"},
        "owner": "src/parse.rs::impl str::FromStr for ByteSize::from_str",
        "kind": "error_variant",
        "reason": "RIPR has no test to suggest here: it could not follow this change through to a test assertion.",
        "missing_discriminator": null,
    })
}

#[test]
fn a_row_shows_the_changed_code_and_what_the_tests_may_miss() -> Result<(), String> {
    let mut with_check = row("src/lib.rs", 3);
    with_check["seam"]["expression"] = json!("amount >= discount_threshold");
    let body = body_of(vec![limitation_row(), with_check])?;
    assert!(body.contains("| Where | Changed code | What the tests may miss |"));
    assert!(!body.contains("Missing check"));
    // No missing discriminator: the row's own reason, as plain text.
    assert!(body.contains(
        "| `src/parse.rs:12` | `Err(format!(\"input is longer than 64 bytes: {}\", value.len()))` in `from_str` | RIPR has no test to suggest here: it could not follow this change through to a test assertion. |"
    ));
    // A missing discriminator wins over the reason.
    assert!(body.contains(
        "| `src/lib.rs:3` | `amount >= discount_threshold` in `discount` | 5 (equality boundary) |"
    ));
    assert!(!body.contains("see the full report"));
    Ok(())
}

/// #18748: inside the changed-code span a comparison keeps its operators,
/// while a backtick or `|` that would end the span or the cell is still
/// replaced. The prose cell keeps a spaced comparison too (#17926) and still
/// turns an angle bracket before a name into a parenthesis. Other code spans
/// (gate text, paths) keep the stricter mapping, pinned in
/// `gate_text_from_the_analyzed_change_cannot_inject_markup_or_mentions`.
#[test]
fn the_changed_code_cell_keeps_comparison_operators() -> Result<(), String> {
    let mut compare = row("src/lib.rs", 3);
    compare["seam"]["expression"] = json!("a < b && c <= d || e > `f`");
    compare["missing_discriminator"] = json!("a < b");
    let body = body_of(vec![compare.clone()])?;
    assert!(
        body.contains("| `src/lib.rs:3` | `a < b && c <= d // e > 'f'` in `discount` | a < b |"),
        "{body}"
    );
    compare["missing_discriminator"] = json!("a <b");
    let body = body_of(vec![compare])?;
    assert!(
        body.contains("| `src/lib.rs:3` | `a < b && c <= d // e > 'f'` in `discount` | a (b |"),
        "{body}"
    );
    Ok(())
}

#[test]
fn a_row_without_expression_or_reason_keeps_the_old_fallbacks() -> Result<(), String> {
    let mut bare = row("src/lib.rs", 4);
    bare["missing_discriminator"] = Value::Null;
    let body = body_of(vec![bare])?;
    assert!(body.contains(
        "| `src/lib.rs:4` | `predicate_boundary in src/lib.rs::discount` | see the full report |"
    ));
    Ok(())
}

#[test]
fn the_spot_count_agrees_with_its_plural() -> Result<(), String> {
    let one = body_of(vec![limitation_row()])?;
    assert!(
        one.contains("\n1 changed-behavior spot where the tests may not notice a wrong result.")
    );
    let two = body_of(vec![limitation_row(), row("src/lib.rs", 3)])?;
    assert!(
        two.contains("\n2 changed-behavior spots where the tests may not notice a wrong result.")
    );
    assert!(!one.contains("spot(s)") && !two.contains("spot(s)"));
    Ok(())
}

#[test]
fn a_long_changed_expression_is_cut_with_an_ellipsis_and_cleaned() -> Result<(), String> {
    let mut long = limitation_row();
    long["seam"]["expression"] = json!(format!("@admin`|{}", "x".repeat(400)));
    long["owner"] = json!("src/a.rs::f<T>");
    long["reason"] = json!("**bold** [l](https://x.test) <b> #1 & ~s~ _e_ \\");
    let body = body_of(vec![long])?;
    let cell = format!(
        "`@\u{200b}admin'/{}…` in `f(T)`",
        "x".repeat(MAX_CELL_CHARS - 9)
    );
    assert!(body.contains(&cell), "{body}");
    assert!(
        body.contains(
            "| \\*\\*bold\\*\\* \\[l\\](https://x.test) (b) \\#1 &amp; \\~s\\~ \\_e\\_ \\\\ |"
        ),
        "{body}"
    );
    assert!(!body.contains("@admin"));
    Ok(())
}

/// A report from `review-comments --gap-ledger`, as the generated workflow
/// writes for a pull request that changed only Python or TypeScript
/// (#17926): cards carry no seam or owner, and the ledger's outcome.
fn gap_ledger_guidance(comments: Vec<Value>, suppressed: Vec<Value>) -> Value {
    json!({
        "analysis_scope": { "scope": "gap_ledger_artifact" },
        "inputs": { "gap_ledger": "target/ripr/pr/gap-decision-ledger.json" },
        "comments": comments,
        "summary_only": [],
        "suppressed": suppressed,
        "summary": { "comments": 0, "summary_only": 0, "suppressed": 0 },
        "analysis_outcome": { "analysis_complete": true, "outcome": {} },
    })
}

fn gap_card(file: &str, line: u64) -> Value {
    json!({
        "source": "gap_decision_ledger",
        "gap_id": "gap:pr:gap:python:src/calc.py:discount:predicate_boundary",
        "gap_state": "actionable",
        "kind": "MissingBoundaryAssertion",
        "placement": { "path": file, "line": line, "side": "RIGHT", "mode": "gap_record_anchor" },
        "missing_discriminator": "predicate_boundary changed at src/calc.py:2",
    })
}

fn withheld(reason: &str) -> Value {
    json!({
        "gap_id": "gap:pr:gap:typescript:typescript_preview:16eece1a",
        "file": "src/calc.ts",
        "line": 2,
        "reason": reason,
        "message": "not_actionable_gap",
    })
}

fn gap_body(guidance: &Value) -> Option<String> {
    summary_request(guidance, &json!([]), "7", "ab", RUN, &GateState::default())
        .and_then(|request| request.payload["body"].as_str().map(str::to_owned))
}

#[test]
fn a_gap_ledger_card_is_a_changed_behavior_row() -> Result<(), String> {
    let body = gap_body(&gap_ledger_guidance(
        vec![gap_card("src/calc.py", 2)],
        vec![],
    ))
    .ok_or("a Python card must post the summary comment")?;
    assert!(body.contains("1 changed-behavior spot where"), "{body}");
    assert!(
        body.contains("| `src/calc.py:2` | `MissingBoundaryAssertion` | predicate\\_boundary changed at src/calc.py:2 |"),
        "{body}"
    );
    assert!(
        !body.contains("lack verified changed-line placement"),
        "{body}"
    );
    assert!(!body.contains("did not complete"), "{body}");
    Ok(())
}

#[test]
fn missing_check_preserves_comparisons_inside_a_script_finding() -> Result<(), String> {
    let mut card = gap_card("src/discount.ts", 2);
    card["gap_id"] = json!("gap:pr:gap:typescript:src/discount.ts:discount:predicate_boundary");
    card["language"] = json!("typescript");
    for comparison in [
        "total > 100",
        "total < 100",
        "total >= 100",
        "total <= 100",
        "total>100",
        "total<100",
        "total>=100",
        "total<=100",
        "total> 100",
        "total< 100",
        "total >-1",
        "total>-1",
        "total<-1",
        "total>.5",
        "total<.5",
        "total<-.5",
        "total> - .5",
        "total<+1",
        "total > limit",
        "total < limit",
        "x >> 2",
        "x >>> 0",
        "x << 2",
        "x >>= 2",
        "(a >> 8) === 1",
        "x => x > 10",
        "x=>x",
    ] {
        let expression = format!("return {comparison} ? 10 : 0;");
        card["missing_discriminator"] = json!(format!(
            "predicate changed at src/discount.ts:2: `{expression}` <img src=x> | @team"
        ));
        let body = gap_body(&gap_ledger_guidance(vec![card.clone()], vec![]))
            .ok_or("missing script finding")?;
        assert!(
            body.contains(&format!(
                "| predicate changed at src/discount.ts:2: '{expression}' (img src=x) / @\u{200b}team |"
            )),
            "{body}"
        );
    }
    card["missing_discriminator"] = json!("<-tag> <.tag> <+tag> <b>text</b> <!-- x");
    let body = gap_body(&gap_ledger_guidance(vec![card], vec![])).ok_or("missing markup row")?;
    assert!(
        body.contains("| (-tag) (.tag) (+tag) (b)text(/b) (\\!-- x |"),
        "{body}"
    );
    for (raw, shown) in [
        ("total >\n limit", "total >  limit"),
        ("total <\tlimit", "total < limit"),
        ("<<b> <<!-- x <<?y <</z>", "((b) ((\\!-- x ((?y ((/z)"),
        ("x <<script>", "x ((script)"),
        ("a <\u{c}b", "a (b"),
        ("a =><b>", "a =)(b)"),
    ] {
        assert_eq!(prose(raw), shown, "{raw:?}");
    }
    assert_eq!(code("total>-1"), "`total)-1`");
    Ok(())
}

#[test]
fn a_gap_record_without_a_card_is_never_reported_as_clean() -> Result<(), String> {
    for reason in [
        "not_pr_comment_eligible",
        "missing_repair_route",
        "summary_cap",
    ] {
        let body = gap_body(&gap_ledger_guidance(vec![], vec![withheld(reason)]))
            .ok_or("a withheld record must post the summary comment")?;
        assert!(
            body.contains("Changed-line findings requiring manual review: 1. First: `src/calc.ts:2` — `No repair card for this finding; see the gap ledger`."),
            "{reason}: {body}"
        );
        assert!(!body.contains("found no weak-evidence"), "{reason}: {body}");
    }
    // A duplicate of a rendered card and a waived record are not open.
    for reason in [
        "duplicate_dedupe_fingerprint",
        "policy_state_not_commentable",
    ] {
        assert_eq!(
            gap_body(&gap_ledger_guidance(vec![], vec![withheld(reason)])),
            None
        );
    }
    // A finished ledger with no record is a clean pull request.
    assert_eq!(gap_body(&gap_ledger_guidance(vec![], vec![])), None);
    Ok(())
}

/// The gap-ledger reading is bound to a gap-ledger report: the same rows in
/// a base/head report keep their unverified placement.
#[test]
fn gap_rows_outside_a_gap_ledger_report_stay_unverified() -> Result<(), String> {
    let mut guidance = gap_ledger_guidance(vec![gap_card("src/calc.py", 2)], vec![]);
    guidance["analysis_scope"]["scope"] = json!("diff_scoped_changed_files");
    let body = gap_body(&guidance).ok_or("expected a comment")?;
    assert!(
        body.contains("1 item(s) lack verified changed-line placement"),
        "{body}"
    );
    assert!(!body.contains("changed-behavior spot"), "{body}");
    Ok(())
}

/// Without the ledger's outcome the report cannot say the analysis finished.
#[test]
fn a_gap_ledger_report_without_an_outcome_is_not_clean() -> Result<(), String> {
    let mut guidance = gap_ledger_guidance(vec![], vec![]);
    guidance
        .as_object_mut()
        .ok_or("object")?
        .remove("analysis_outcome");
    let body = gap_body(&guidance).ok_or("expected a comment")?;
    assert!(
        body.contains("does not record whether the analysis completed"),
        "{body}"
    );
    // The ledger supplies a gap-ledger report's outcome, not `--check-output`.
    assert!(!body.contains("--check-output"), "{body}");
    assert!(!body.contains("found no weak-evidence"), "{body}");
    Ok(())
}

/// A card as `review-comments` writes it for a changed line it has no test
/// to suggest for: a present, non-actionable `gap_state` (#20318).
fn no_suggestion_row(line: u64) -> Value {
    let mut card = limitation_row();
    card["seam"]["line"] = json!(line);
    card["placement"]["line"] = json!(line);
    card["gap_state"] = json!("static_limitation");
    card["missing_discriminator"] = json!("\"ab\" (equality boundary)");
    card
}

#[test]
fn a_card_with_no_test_to_suggest_is_not_counted_as_a_weak_spot() -> Result<(), String> {
    // #20318: one weak spot and one static limitation on the same change.
    let mut weak = row("src/lib.rs", 3);
    weak["gap_state"] = json!("actionable");
    let body = body_of(vec![weak, no_suggestion_row(12), no_suggestion_row(14)])?;
    assert!(
        body.contains("\n1 changed-behavior spot where the tests may not notice a wrong result."),
        "{body}"
    );
    assert!(
        body.contains("\nRIPR has no test to suggest for 2 changed-behavior spots. First: `src/parse.rs:12` — "),
        "{body}"
    );
    // The limitation gets no table row and no missing check.
    assert_eq!(body.matches("| `src/").count(), 1, "{body}");
    assert!(!body.contains("\"ab\""), "{body}");
    Ok(())
}

#[test]
fn only_cards_with_no_test_to_suggest_is_neither_weak_nor_clean() -> Result<(), String> {
    let body = body_of(vec![no_suggestion_row(12)])?;
    assert!(
        body.contains(
            "RIPR has no test to suggest for 1 changed-behavior spot. First: `src/parse.rs:12`"
        ),
        "{body}"
    );
    assert!(!body.contains("may not notice a wrong result"), "{body}");
    assert!(!body.contains("| Where |"), "{body}");
    assert!(!body.contains("found no weak-evidence"), "{body}");
    assert!(!body.contains("Start the top repair"), "{body}");
    Ok(())
}

#[test]
fn a_changed_line_no_test_reaches_asks_for_a_first_test() -> Result<(), String> {
    // #20297: a project without tests was told only to review by hand.
    let mut unreached = no_suggestion_row(12);
    unreached["grip_class"] = json!("ungripped");
    unreached["owner"] = json!("src/parse.rs::Parser::next");
    let body = body_of(vec![unreached.clone()])?;
    assert!(
        body.contains(
            "RIPR found no test that reaches 1 changed-behavior spot. First: `src/parse.rs:12`"
        ),
        "{body}"
    );
    assert!(
        body.contains(". Add a test that runs `next`, or check by hand that one already does.\n"),
        "{body}"
    );
    assert!(!body.contains("no test to suggest"), "{body}");
    assert!(!body.contains("found no weak-evidence"), "{body}");

    // Beside a card with another reason, each group keeps its own step.
    let body = body_of(vec![no_suggestion_row(20), unreached])?;
    assert!(
        body.contains("already does.\n\nRIPR has no test to suggest for 1 changed-behavior spot. First: `src/parse.rs:20`"),
        "{body}"
    );
    Ok(())
}

#[test]
fn a_report_without_an_analysis_outcome_is_not_called_incomplete() -> Result<(), String> {
    // #20520: `review-comments` without `--check-output` records no outcome.
    // That is not an analysis that did not complete, and not an unreadable report.
    let mut unrecorded = guidance(vec![row("src/lib.rs", 3)]);
    unrecorded
        .as_object_mut()
        .ok_or("guidance object")?
        .remove("analysis_outcome");
    let body = summary_request(
        &unrecorded,
        &json!([]),
        "7",
        "ab",
        RUN,
        &GateState::default(),
    )
    .ok_or("expected a request")?
    .payload["body"]
        .as_str()
        .ok_or("body")?
        .to_string();
    assert!(
        body.contains("does not record whether the analysis completed")
            && body.contains("`--check-output`"),
        "{body}"
    );
    assert!(
        !body.contains("did not complete") && !body.contains("unreadable"),
        "{body}"
    );
    assert!(!body.contains("found no weak-evidence"), "{body}");

    let stopped = json!({ "comments": [], "summary": { "summary_only": 0 }, "analysis_outcome": { "analysis_complete": false } });
    let body = summary_request(&stopped, &json!([]), "7", "ab", RUN, &GateState::default())
        .ok_or("expected a request")?
        .payload["body"]
        .as_str()
        .ok_or("body")?
        .to_string();
    assert!(
        body.contains("The analysis did not complete for this revision")
            && !body.contains("unreadable"),
        "{body}"
    );

    let unreadable =
        json!({ "comments": "none", "analysis_outcome": { "analysis_complete": true } });
    let body = summary_request(
        &unreadable,
        &json!([]),
        "7",
        "ab",
        RUN,
        &GateState::default(),
    )
    .ok_or("expected a request")?
    .payload["body"]
        .as_str()
        .ok_or("body")?
        .to_string();
    assert!(
        body.contains("The analysis report is unreadable for this revision"),
        "{body}"
    );
    Ok(())
}

/// #21981: a template literal must not read as a quoted string.
#[test]
fn a_label_keeps_its_backticks_and_pipes() {
    assert_eq!(super::label_code("`b${n}`"), "`` `b${n}` ``");
    assert_eq!(super::label_code("a || b"), "`a || b`");
    assert_eq!(super::label_code("x"), "`x`");
}
