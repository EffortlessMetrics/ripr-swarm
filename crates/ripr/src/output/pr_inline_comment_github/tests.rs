#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{compact_body, dedupe_key, existing_comments, is_code_span, publish_requests};
use serde_json::json;

#[test]
fn dedupe_key_is_the_shortest_key_that_closes_on_its_line() {
    assert_eq!(dedupe_key("x <!-- ripr:dedupe=a:b -->"), Some("a:b"));
    assert_eq!(
        dedupe_key("<!-- ripr:dedupe=a b presentation=compact-v1 -->"),
        Some("a b")
    );
    // The first close wins, as `.*?` does.
    assert_eq!(dedupe_key("<!-- ripr:dedupe=a -->b -->"), Some("a"));
    // An empty presentation tag is part of the key, not a tag.
    assert_eq!(
        dedupe_key("<!-- ripr:dedupe=k presentation= -->"),
        Some("k presentation=")
    );
    // The key cannot cross a line; a later marker can still match.
    assert_eq!(dedupe_key("<!-- ripr:dedupe=a\nb -->"), None);
    assert_eq!(
        dedupe_key("<!-- ripr:dedupe=a\n<!-- ripr:dedupe=b -->"),
        Some("b")
    );
}

#[test]
fn code_span_lines_need_matching_fences_around_content() {
    assert!(is_code_span("`ripr agent verify`"));
    assert!(is_code_span("``a`b``"));
    assert!(is_code_span("`a``b`"));
    assert!(!is_code_span("``"));
    assert!(!is_code_span("``a`"));
    assert!(!is_code_span("`a``"));
    assert!(!is_code_span("plain"));
}

#[test]
fn only_marked_comments_from_the_workflow_bot_are_existing_cards() {
    let bot = json!({"login": "github-actions[bot]", "type": "Bot"});
    let pages = json!([[
        {"id": 1, "user": bot, "path": "a.rs", "line": 3, "position": 1,
         "body": "lead\n\n<details><summary>Full RIPR repair card</summary>\n\ncard\n\n</details>\n\n<!-- ripr:dedupe=k1 presentation=compact-v1 -->"},
        {"id": 2, "user": bot, "path": "b.rs", "original_line": 9,
         "body": "old\n<!-- ripr:dedupe=k2 -->"},
        {"id": 3, "user": {"login": "mallory", "type": "User"},
         "body": "<!-- ripr:dedupe=k3 -->"},
        {"id": 4, "user": bot, "body": "no marker"},
        "not an object"
    ]]);
    let existing = existing_comments(&pages);
    assert_eq!(
        existing["comments"],
        json!([
            {"comment_id": 1, "dedupe_key": "k1", "path": "a.rs", "line": 3,
             "side": "RIGHT", "body": "card", "outdated": false},
            {"comment_id": 2, "dedupe_key": "k2", "path": "b.rs", "line": 9,
             "side": "RIGHT", "body": "__ripr_legacy_presentation__", "outdated": true}
        ])
    );
}

#[test]
fn an_unsafe_plan_publishes_nothing_and_says_why() {
    let plan = json!({
        "summary": {"safe_to_publish": false},
        "blocked": [{"blocked_reason": "no_token", "message": "line\r\nbreak"}]
    });
    let requests = publish_requests(&plan, "7", "abc");
    assert!(requests.requests.is_empty());
    assert_eq!(
        requests.notes,
        vec![
            "RIPR inline comments were not published because the publish plan is not safe."
                .to_string(),
            "- no_token: line  break".to_string(),
        ]
    );
}

#[test]
fn a_blocked_plan_with_nothing_publishable_still_says_not_safe() {
    let plan = json!({
        "summary": {"safe_to_publish": false, "publishable": 0, "skipped": 1, "blocked": 1},
        "skipped": [{"skip_reason": "not_publishable"}],
        "blocked": [{"blocked_reason": "fork_pull_request", "message": "fork"}]
    });
    let requests = publish_requests(&plan, "7", "abc");
    assert!(requests.requests.is_empty());
    assert_eq!(
        requests.notes,
        vec![
            "RIPR inline comments were not published because the publish plan is not safe."
                .to_string(),
            "- fork_pull_request: fork".to_string(),
        ]
    );
}

#[test]
fn an_all_skipped_plan_says_there_is_nothing_to_post() {
    // #17809: nothing blocked and nothing publishable is not a safety
    // problem; the note counts the skips by reason instead.
    let skip = |reason: &str| json!({"skip_reason": reason});
    let plan = json!({
        "summary": {"safe_to_publish": false, "publishable": 0, "skipped": 4, "blocked": 0},
        "skipped": [skip("not_publishable"), skip("summary_only"),
                    skip("not_publishable"), skip("not_publishable")],
        "blocked": []
    });
    let requests = publish_requests(&plan, "7", "abc");
    assert!(requests.requests.is_empty());
    assert_eq!(
        requests.notes,
        vec![
            "No RIPR inline comments to post: 4 recommendations were skipped \
             (3 not_publishable, 1 summary_only); see comment-publish-plan.md."
                .to_string()
        ]
    );

    let one = json!({
        "summary": {"safe_to_publish": false, "publishable": 0},
        "skipped": [{"skip_reason": "line\nbreak"}]
    });
    assert_eq!(
        publish_requests(&one, "7", "abc").notes,
        vec![
            "No RIPR inline comments to post: 1 recommendation was skipped \
             (1 line break); see comment-publish-plan.md."
                .to_string()
        ]
    );

    let empty = json!({"summary": {"safe_to_publish": false, "publishable": 0}});
    assert_eq!(
        publish_requests(&empty, "7", "abc").notes,
        vec![
            "No RIPR inline comments to post: the publish plan has no recommendations; \
             see comment-publish-plan.md."
                .to_string()
        ]
    );

    // Publishable cards held back outside inline mode are still "not safe".
    let held = json!({"summary": {"safe_to_publish": false, "publishable": 2}});
    assert_eq!(
        publish_requests(&held, "7", "abc").notes,
        vec![
            "RIPR inline comments were not published because the publish plan is not safe."
                .to_string()
        ]
    );
}

#[test]
fn updates_come_before_one_review_that_creates_the_new_cards() {
    let plan = json!({
        "summary": {"safe_to_publish": true, "publishable": 2, "summary_only": 1},
        "operations": [
            {"operation": "update", "safe_to_publish": true, "existing_comment_id": 41,
             "dedupe_key": "k1", "body": "### ripr gap: G\nRepair:\nR\nVerify:\n`v`"},
            {"operation": "create", "safe_to_publish": true, "dedupe_key": "k2",
             "placement": {"path": "src/a.rs", "line": 5}, "body": "card"},
            {"operation": "create", "safe_to_publish": false, "dedupe_key": "k3", "body": "x"},
            {"operation": "keep", "safe_to_publish": true, "dedupe_key": "k4\nx", "body": "y"}
        ]
    });
    let requests = publish_requests(&plan, "7", "abc");
    let calls: Vec<_> = requests
        .requests
        .iter()
        .map(|request| (request.method, request.endpoint.as_str()))
        .collect();
    assert_eq!(
        calls,
        vec![("PATCH", "pulls/comments/41"), ("POST", "pulls/7/reviews")]
    );
    assert_eq!(
        requests.requests[0].payload["body"],
        "**ripr: G** — R\n\nVerify: `v`\n\n<details><summary>Full RIPR repair card</summary>\n\n### ripr gap: G\nRepair:\nR\nVerify:\n`v`\n\n</details>\n\n<!-- ripr:dedupe=k1 presentation=compact-v1 -->"
    );
    let review = &requests.requests[1].payload;
    assert_eq!(review["commit_id"], "abc");
    assert_eq!(review["event"], "COMMENT");
    assert_eq!(review["comments"][0]["path"], "src/a.rs");
    assert_eq!(review["comments"][0]["side"], "RIGHT");
    assert_eq!(review["comments"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        requests.requests[1].message,
        "Created one RIPR review with 1 inline comment(s)."
    );
    assert_eq!(
        requests.notes,
        vec!["RIPR inline comment already current: k4 x".to_string()]
    );
}

#[test]
fn an_update_only_rerun_sends_only_patches_whatever_is_left_over() {
    // #17654: a count-only review on every push was a new timeline entry and
    // notification; the summary comment already carries the counts.
    let update = json!({"operation": "update", "safe_to_publish": true,
        "existing_comment_id": 9, "dedupe_key": "k", "body": "card"});
    for summary in [
        json!({"safe_to_publish": true, "publishable": 1}),
        json!({"safe_to_publish": true, "publishable": 1, "summary_only": 2}),
        json!({"safe_to_publish": true, "publishable": 1, "suppressed": 1}),
    ] {
        let plan = json!({"summary": summary, "operations": [update]});
        let calls: Vec<_> = publish_requests(&plan, "7", "abc")
            .requests
            .iter()
            .map(|request| (request.method, request.endpoint.clone()))
            .collect();
        assert_eq!(
            calls,
            vec![("PATCH", "pulls/comments/9".to_string())],
            "{summary}"
        );
    }
}

#[test]
fn the_review_body_agrees_with_its_counts_and_names_where_the_rest_is() {
    let body = |summary: serde_json::Value| {
        let plan = json!({"summary": summary, "operations": [
            {"operation": "create", "safe_to_publish": true, "dedupe_key": "k",
             "placement": {"path": "a.rs", "line": 1}, "body": "x"}]});
        publish_requests(&plan, "7", "abc").requests[0].payload["body"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    let artifacts = "`ripr/review/comments.json` and `ripr/review/comments.md` in this run's `ripr-reports` artifact";
    let tail = "\n\nAdvisory static evidence only; gate authority remains separate.";
    assert_eq!(
        body(json!({"safe_to_publish": true, "publishable": 1, "summary_only": 1})),
        format!(
            "RIPR surfaced 1 line-placed recommendation.\n\n1 additional recommendation remains in {artifacts}.{tail}"
        )
    );
    assert_eq!(
        body(json!({"safe_to_publish": true, "publishable": 2, "summary_only": 2})),
        format!(
            "RIPR surfaced 2 line-placed recommendations.\n\n2 additional recommendations remain in {artifacts}.{tail}"
        )
    );
    // No artifacts sentence before it: the suppressed sentence names them.
    assert_eq!(
        body(json!({"safe_to_publish": true, "publishable": 1, "suppressed": 1})),
        format!(
            "RIPR surfaced 1 line-placed recommendation.\n\n1 suppressed recommendation is listed in {artifacts} with reasons.{tail}"
        )
    );
    assert_eq!(
        body(
            json!({"safe_to_publish": true, "publishable": 1, "summary_only": 1, "suppressed": 2})
        ),
        format!(
            "RIPR surfaced 1 line-placed recommendation.\n\n1 additional recommendation remains in {artifacts}.\n\n2 suppressed recommendations are listed there with reasons.{tail}"
        )
    );
}

/// #20325: findings the item limit left out of `comments.json` are counted in
/// their own sentence; a report that left nothing out says nothing.
#[test]
fn the_review_body_counts_findings_no_report_lists() {
    let body = |summary: serde_json::Value| {
        let plan = json!({"summary": summary, "operations": [
            {"operation": "create", "safe_to_publish": true, "dedupe_key": "k",
             "placement": {"path": "a.rs", "line": 1}, "body": "x"}]});
        publish_requests(&plan, "7", "abc").requests[0].payload["body"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    let capped = body(
        json!({"safe_to_publish": true, "publishable": 3, "summary_only": 7,
        "cap_omitted_seams": 5}),
    );
    assert!(
        capped.starts_with("RIPR surfaced 3 line-placed recommendations.\n\n7 additional recommendations remain in `ripr/review/comments.json`"),
        "{capped}"
    );
    assert!(
        capped.contains("\n\nRIPR reached its item limit: 5 more findings are in no report."),
        "{capped}"
    );
    let one = body(json!({"safe_to_publish": true, "publishable": 1, "cap_omitted_seams": 1}));
    assert!(
        one.contains("limit: 1 more finding is in no report."),
        "{one}"
    );
    let minimum = body(json!({"safe_to_publish": true, "publishable": 1,
        "cap_omitted_seams": 1, "unevaluated_seams": 4}));
    assert!(
        minimum.contains("limit: at least 1 more finding is in no report."),
        "{minimum}"
    );
    let stopped = body(json!({"safe_to_publish": true, "publishable": 1, "unevaluated_seams": 4}));
    assert!(
        stopped.contains("\n\nRIPR stopped before checking all the analyzed code"),
        "{stopped}"
    );
    assert!(!stopped.contains("in no report"), "{stopped}");
    let whole = body(json!({"safe_to_publish": true, "publishable": 3, "summary_only": 7}));
    assert!(!whole.contains("item limit"), "{whole}");
    assert!(!whole.contains("target/ripr"), "{whole}");
}

/// #21295: the item-limit sentence matches the summary rule for
/// `cap_omitted_seams_may_include_changed_lines`.
#[test]
fn inline_review_item_limit_sentence_follows_cap_may_include_flag() {
    let body = |summary: serde_json::Value| {
        let plan = json!({"summary": summary, "operations": [
            {"operation": "create", "safe_to_publish": true, "dedupe_key": "k",
             "placement": {"path": "a.rs", "line": 1}, "body": "x"}]});
        publish_requests(&plan, "7", "abc").requests[0].payload["body"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    let base = json!({"safe_to_publish": true, "publishable": 1, "cap_omitted_seams": 4});
    let explicit_false = {
        let mut summary = base.clone();
        if let Some(object) = summary.as_object_mut() {
            object.insert(
                "cap_omitted_seams_may_include_changed_lines".to_string(),
                json!(false),
            );
        }
        body(summary)
    };
    assert!(!explicit_false.contains("item limit"), "{explicit_false}");
    assert!(!explicit_false.contains("in no report"), "{explicit_false}");
    let explicit_true = {
        let mut summary = base.clone();
        if let Some(object) = summary.as_object_mut() {
            object.insert(
                "cap_omitted_seams_may_include_changed_lines".to_string(),
                json!(true),
            );
        }
        body(summary)
    };
    assert!(
        explicit_true
            .contains("\n\nRIPR reached its item limit: 4 more findings are in no report."),
        "{explicit_true}"
    );
    let conservative = body(base);
    assert!(
        conservative.contains("\n\nRIPR reached its item limit: 4 more findings are in no report."),
        "{conservative}"
    );
    let none_omitted = body(json!({
        "safe_to_publish": true,
        "publishable": 1,
        "cap_omitted_seams": 0,
        "cap_omitted_seams_may_include_changed_lines": true
    }));
    assert!(!none_omitted.contains("item limit"), "{none_omitted}");
}

#[test]
fn a_workflow_bot_login_from_a_user_account_is_not_an_existing_card() {
    let pages = json!([[
        {"id": 1, "user": {"login": "github-actions[bot]", "type": "User"},
         "path": "a.rs", "line": 1, "body": "<!-- ripr:dedupe=k1 -->"},
        // A compact marker whose card cannot be read back.
        {"id": 2, "user": {"login": "github-actions[bot]", "type": "Bot"},
         "path": "a.rs", "line": 2, "body": "lead <!-- ripr:dedupe=k2 presentation=compact-v1 -->"}
    ]]);
    let existing = existing_comments(&pages);
    assert_eq!(
        existing["comments"],
        json!([{"comment_id": 2, "dedupe_key": "k2", "path": "a.rs", "line": 2,
                "side": "RIGHT", "body": "__ripr_compact_presentation_unreadable__",
                "outdated": false}])
    );
}

#[test]
fn the_card_runs_to_the_last_details_close_and_mixed_plans_publish_only_safe_creates() {
    // The retired `(?<card>.*)` with flag `m` was greedy: a card that holds
    // its own `</details>` keeps it.
    let bot = json!({"login": "github-actions[bot]", "type": "Bot"});
    let pages = json!([[{"id": 1, "user": bot, "path": "a.rs", "line": 1,
        "body": "lead\n\n<details><summary>Full RIPR repair card</summary>\n\nouter\n\n</details>\n\ninner\n\n</details>\n\n<!-- ripr:dedupe=k presentation=compact-v1 -->"}]]);
    assert_eq!(
        existing_comments(&pages)["comments"][0]["body"],
        "outer\n\n</details>\n\ninner"
    );

    let plan = json!({
        "summary": {"safe_to_publish": true, "publishable": 2},
        "operations": [
            {"operation": "update", "safe_to_publish": true, "dedupe_key": "no-id", "body": "x"},
            {"operation": "create", "safe_to_publish": false, "dedupe_key": "held",
             "placement": {"path": "a.rs", "line": 1}, "body": "x"},
            {"operation": "create", "safe_to_publish": true, "dedupe_key": "sent",
             "placement": {"path": "a.rs", "line": 2}, "body": "x"}
        ]
    });
    let requests = publish_requests(&plan, "7", "abc");
    assert_eq!(requests.requests.len(), 1);
    let comments = &requests.requests[0].payload["comments"];
    assert_eq!(comments.as_array().map(Vec::len), Some(1));
    assert_eq!(comments[0]["line"], 2);
    assert_eq!(
        requests.notes,
        vec![
            "Skipped a RIPR inline comment update without a numeric comment id: no-id".to_string()
        ]
    );
}

#[test]
fn a_skipped_update_does_not_post_a_summary_review() {
    let plan = json!({
        "summary": {"safe_to_publish": true, "publishable": 1, "summary_only": 1},
        "operations": [{"operation": "update", "safe_to_publish": true, "dedupe_key": "no-id", "body": "x"}]
    });
    let requests = publish_requests(&plan, "7", "abc");
    assert!(requests.requests.is_empty());
    assert_eq!(requests.notes.len(), 1);
}

#[test]
fn a_keep_only_or_empty_plan_sends_nothing() {
    let keep_only = json!({
        "summary": {"safe_to_publish": true, "publishable": 1},
        "operations": [
            {"operation": "keep", "safe_to_publish": true, "dedupe_key": "kept", "body": "x"},
            {"operation": "keep", "safe_to_publish": false, "dedupe_key": "held", "body": "x"}
        ]
    });
    let requests = publish_requests(&keep_only, "7", "abc");
    assert!(requests.requests.is_empty());
    assert_eq!(
        requests.notes,
        vec!["RIPR inline comment already current: kept".to_string()]
    );

    for empty in [
        json!({"summary": {"safe_to_publish": true}, "operations": []}),
        json!({"summary": {"safe_to_publish": true}}),
    ] {
        let requests = publish_requests(&empty, "7", "abc");
        assert!(requests.requests.is_empty(), "{empty}");
        assert!(requests.notes.is_empty(), "{empty}");
    }
}

#[test]
fn only_cap_and_size_skips_count_as_additional_recommendations() {
    let plan = json!({
        "summary": {"safe_to_publish": true, "publishable": 1},
        "operations": [{"operation": "create", "safe_to_publish": true, "dedupe_key": "k",
            "placement": {"path": "a.rs", "line": 1}, "body": "x"}],
        "skipped": [
            {"skip_reason": "inline_comment_cap_reached"},
            {"skip_reason": "comment_body_too_large"},
            {"skip_reason": "outside_diff_hunk"},
            {}
        ]
    });
    let requests = publish_requests(&plan, "7", "abc");
    assert_eq!(requests.requests.len(), 1);
    let body = requests.requests[0].payload["body"]
        .as_str()
        .unwrap_or_default();
    assert!(
        body.contains("\n\n2 additional recommendations remain in `ripr/review/comments.json`"),
        "{body}"
    );
}

#[test]
fn update_messages_and_notes_fold_line_breaks_in_the_key() {
    let plan = json!({
        "summary": {"safe_to_publish": true, "publishable": 2},
        "operations": [
            {"operation": "update", "safe_to_publish": true, "existing_comment_id": 9,
             "dedupe_key": "a\r\n::error::x", "body": "card"},
            {"operation": "update", "safe_to_publish": true,
             "dedupe_key": "b\n::warning::y", "body": "card"}
        ]
    });
    let requests = publish_requests(&plan, "7", "abc");
    assert_eq!(requests.requests.len(), 1);
    assert_eq!(
        requests.requests[0].message,
        "Updated RIPR inline comment: a  ::error::x"
    );
    assert_eq!(
        requests.notes,
        vec![
            "Skipped a RIPR inline comment update without a numeric comment id: b ::warning::y"
                .to_string()
        ]
    );
}

/// #14303: the published lead of a card placed on another changed line names
/// the gap's line too, since the full card that carries it is folded away.
#[test]
fn a_displaced_card_names_its_gap_line_in_the_visible_lead() {
    let full = "### ripr gap: missing boundary assertion\n\nGap at line 5 of this function: `total_cents >= 5_000`. This comment sits on the nearest changed line.\n\nChanged behavior:\n`5_000`\n\nRepair:\nAdd one focused boundary assertion.\n\nVerify:\n`ripr agent verify`";
    let body = compact_body(&json!({"body": full, "dedupe_key": "k"}));
    assert!(
        body.starts_with(
            "**ripr: missing boundary assertion** — Add one focused boundary assertion.\n\nGap at line 5 of this function: `total_cents >= 5_000`. This comment sits on the nearest changed line.\n\nVerify: `ripr agent verify`\n\n<details>"
        ),
        "{body}"
    );
    let exact = compact_body(&json!({
        "body": "### ripr gap: G\n\nChanged behavior:\n`x`\n\nRepair:\nR\n\nVerify:\n`v`",
        "dedupe_key": "k"
    }));
    assert!(
        exact.starts_with("**ripr: G** — R\n\nVerify: `v`\n\n<details>"),
        "{exact}"
    );
}

/// #20324: the visible part names the function, test file, related test and
/// assertion shape, between the lead and the command.
#[test]
fn the_visible_lead_carries_the_cards_test_facts() {
    let facts = "- Function: `discount`\n- Test file: `tests/t.rs`";
    let full = |section: &str| {
        format!("### ripr gap: G\n\nChanged behavior:\n`x`\n\nRepair:\nR{section}\n\nVerify:\n`v`")
    };
    let lead = |full: String| {
        compact_body(&json!({"body": full, "dedupe_key": "k"}))
            .split("<details>")
            .next()
            .unwrap_or_default()
            .to_string()
    };
    assert_eq!(
        lead(full(&format!("\n\nTest to add:\n{facts}"))),
        format!("**ripr: G** — R\n\n{facts}\n\nVerify: `v`\n\n")
    );
    // Control: a card without the section, or one whose text only looks like
    // it, adds nothing to the lead.
    let plain = "**ripr: G** — R\n\nVerify: `v`\n\n";
    assert_eq!(lead(full("")), plain);
    assert_eq!(lead(full("\n\nTest to add:\nsome prose")), plain);
}

#[test]
fn compact_review_preserves_the_withheld_verification_fallback() {
    let fallback = crate::output::pr_inline_comment_publish_plan::VERIFY_IN_ARTIFACT;
    let full = format!("### ripr gap: boundary\n\nRepair:\nAdd a check.\n\n{fallback}");
    let body = compact_body(&json!({"body": full, "dedupe_key":"k"}));
    assert_eq!(body.matches(fallback).count(), 2);
    assert!(!body.contains("ripr agent verify"));
}

#[test]
fn a_no_longer_reported_comment_is_patched_to_one_line_and_found_again() {
    // #17596: the plan's `resolve` becomes a PATCH of the same comment. No
    // review is posted, and nothing is deleted.
    let plan = json!({
        "summary": {"safe_to_publish": true, "publishable": 0, "planned_resolve": 1},
        "operations": [{
            "operation": "resolve", "safe_to_publish": true,
            "source_collection": "existing_comments",
            "dedupe_key": "ripr:9c57:src/lib.rs:16", "existing_comment_id": 4847205137u64,
            "placement": {"path": "src/lib.rs", "line": 16, "side": "RIGHT", "mode": "resolved_existing"},
            "body": "~~**ripr: missing boundary assertion**~~ No longer reported."
        }]
    });
    let requests = publish_requests(&plan, "7", "0123456789abcdef");
    assert!(requests.notes.is_empty(), "{:?}", requests.notes);
    assert_eq!(requests.requests.len(), 1);
    let request = &requests.requests[0];
    assert_eq!(request.method, "PATCH");
    assert_eq!(request.endpoint, "pulls/comments/4847205137");
    let body = "~~**ripr: missing boundary assertion**~~ No longer reported. Checked at commit `0123456`.\n\n<!-- ripr:dedupe=ripr:9c57:src/lib.rs:16 presentation=resolved-v1 -->";
    assert_eq!(request.payload, json!({ "body": body }));
    assert_eq!(
        request.message,
        "Marked RIPR inline comment as no longer reported: ripr:9c57:src/lib.rs:16"
    );

    // The next run reads the rewritten comment back with its key and the
    // flag the plan keeps it on.
    let bot = json!({"login": "github-actions[bot]", "type": "Bot"});
    let pages = json!([[{"id": 4847205137u64, "user": bot, "path": "src/lib.rs", "line": 16,
        "position": 3, "body": body}]]);
    assert_eq!(
        existing_comments(&pages)["comments"],
        json!([{"comment_id": 4847205137u64, "dedupe_key": "ripr:9c57:src/lib.rs:16",
            "path": "src/lib.rs", "line": 16, "side": "RIGHT",
            "body": "__ripr_resolved_presentation__", "outdated": false, "resolved": true}])
    );
}

#[test]
fn a_dry_or_unaddressed_no_longer_reported_rewrite_and_a_marked_keep_send_nothing() {
    let plan = json!({
        "summary": {"safe_to_publish": true, "publishable": 1},
        "operations": [
            {"operation": "resolve", "safe_to_publish": false, "dedupe_key": "dry",
             "existing_comment_id": 1, "body": "x"},
            {"operation": "resolve", "safe_to_publish": true, "dedupe_key": "no-id", "body": "x"},
            {"operation": "keep", "safe_to_publish": true, "dedupe_key": "marked",
             "placement": {"mode": "resolved_existing"}},
            {"operation": "delete", "safe_to_publish": true, "dedupe_key": "stale",
             "existing_comment_id": 2}
        ]
    });
    let requests = publish_requests(&plan, "7", "abc");
    assert!(requests.requests.is_empty(), "{:?}", requests.requests);
    assert_eq!(
        requests.notes,
        vec![
            "Skipped a RIPR inline comment update without a numeric comment id: no-id".to_string()
        ]
    );
}

#[test]
fn a_card_that_quotes_the_rewritten_marker_is_still_a_current_card() {
    // Repository text inside a card can spell the marker; only the marker
    // the publisher writes as the last line counts.
    let bot = json!({"login": "github-actions[bot]", "type": "Bot"});
    let body = "lead\n\n<details><summary>Full RIPR repair card</summary>\n\ncard `x presentation=resolved-v1 -->`\n\n</details>\n\n<!-- ripr:dedupe=k1 presentation=compact-v1 -->";
    let pages =
        json!([[{"id": 1, "user": bot, "path": "a.rs", "line": 3, "position": 1, "body": body}]]);
    let existing = existing_comments(&pages);
    assert_eq!(existing["comments"][0].get("resolved"), None, "{existing}");
    assert_eq!(
        existing["comments"][0]["body"],
        "card `x presentation=resolved-v1 -->`"
    );
}

#[test]
fn a_no_longer_reported_rewrite_without_a_plan_body_uses_the_generic_line() {
    let plan = json!({
        "summary": {"safe_to_publish": true, "publishable": 0},
        "operations": [{"operation": "resolve", "safe_to_publish": true,
            "dedupe_key": "k", "existing_comment_id": 5}]
    });
    let requests = publish_requests(&plan, "7", "abcdef0123");
    assert_eq!(
        requests.requests[0].payload["body"],
        "~~**ripr gap**~~ No longer reported. Checked at commit `abcdef0`.\n\n<!-- ripr:dedupe=k presentation=resolved-v1 -->"
    );
}

/// A file name is part of the key. It must not end the marker that carries
/// it, and the comment must still be found under the plan's own key.
#[test]
fn a_file_name_cannot_close_the_dedupe_marker() -> Result<(), String> {
    let bot = json!({"login": "github-actions[bot]", "type": "Bot"});
    for key in [
        "ripr:s:src/a-->b.rs:3",
        "ripr:s:src/<!--a.rs:3",
        "ripr:s:src/a\nb\r.rs:3",
        "ripr:s:src/100%253C.rs:3",
        "ripr:s:src/plain.rs:3",
    ] {
        let operation = json!({"body": "### ripr gap: G\n\nRepair:\nR\n", "dedupe_key": key});
        for body in [
            compact_body(&operation),
            super::resolved_comment_body(&operation, "0123456789"),
        ] {
            let marker = body
                .lines()
                .last()
                .ok_or_else(|| "empty body".to_string())?;
            assert!(marker.starts_with("<!-- ripr:dedupe="), "{body}");
            assert_eq!(body.matches("-->").count(), 1, "{body}");
            let existing =
                existing_comments(&json!([[{"id": 1, "user": bot, "path": "a", "body": body}]]));
            assert_eq!(existing["comments"][0]["dedupe_key"], key);
        }
    }
    let plain = compact_body(&json!({"body": "b", "dedupe_key": "ripr:s:src/a b%25.rs:3"}));
    assert!(plain.contains("<!-- ripr:dedupe=ripr:s:src/a b%25.rs:3 presentation="));
    Ok(())
}

/// Request messages and notes are printed to the job log.
#[test]
fn control_characters_in_a_key_reach_the_log_escaped() {
    let plan = json!({
        "summary": {"safe_to_publish": true, "publishable": 2},
        "operations": [
            {"operation": "update", "safe_to_publish": true, "existing_comment_id": 9,
             "dedupe_key": "a\u{1b}[2K\u{202e}b", "body": "card"},
            {"operation": "update", "safe_to_publish": true,
             "dedupe_key": "c\u{1b}[2K", "body": "card"}
        ]
    });
    let requests = publish_requests(&plan, "7", "abc");
    assert_eq!(
        requests.requests[0].message,
        "Updated RIPR inline comment: a\\u{1b}[2K\\u{202e}b"
    );
    assert_eq!(
        requests.notes,
        vec![
            "Skipped a RIPR inline comment update without a numeric comment id: c\\u{1b}[2K"
                .to_string()
        ]
    );
}
