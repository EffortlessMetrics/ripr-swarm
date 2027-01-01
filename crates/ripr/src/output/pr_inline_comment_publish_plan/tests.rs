#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use crate::output::test_support::{read_file, repo_root};
use std::path::PathBuf;

/// #14303: a card GitHub could only place on another changed line of the
/// seam's function names the gap's own line and expression right under
/// the heading; an exact placement is unchanged.
#[test]
fn inline_comment_body_names_the_gap_line_when_placed_elsewhere() {
    let card = |mode: &str| {
        serde_json::json!({
            "missing_discriminator": "5_000 (equality boundary)",
            "placement": {"path": "src/pricing.rs", "line": 3, "mode": mode},
            "source_location": {"file": "src/pricing.rs", "line": 5},
            "seam": {"file": "src/pricing.rs", "line": 5, "expression": "total_cents >= 5_000"}
        })
    };
    for mode in ["owner_function_changed_line", "same_file_changed_line"] {
        let body = comment_body(&card(mode));
        assert!(
            body.starts_with(
                "### ripr gap: missing boundary assertion\n\nGap at line 5 of this function: `total_cents >= 5_000`. This comment sits on the nearest changed line.\n\nChanged behavior:"
            ),
            "{mode}: {body}"
        );
    }
    let exact = comment_body(&card("exact_seam_line"));
    assert!(!exact.contains("Gap at line"), "{exact}");
    assert!(exact.starts_with("### ripr gap: missing boundary assertion\n\nChanged behavior:"));
}

#[test]
fn inline_comment_body_prefers_gap_repair_card() {
    let body = comment_body(&serde_json::json!({
        "repair_card": {
            "gap_kind": "MissingBoundaryAssertion",
            "changed_behavior": "amount == threshold",
            "why_this_matters": "Changed behavior `amount == threshold` has a repairable gap.",
            "repair": "assert_eq!(discount(100, 100), 90)",
            "repair_route": {"route_kind": "AddBoundaryAssertion"},
            "verify_command": "cargo xtask fixtures boundary_gap"
        },
        "missing_discriminator": "amount == threshold"
    }));

    assert!(body.contains("### ripr gap: missing boundary assertion"));
    assert!(body.contains("Changed behavior:\n`amount == threshold`"));
    assert!(body.contains("Repair route:\nadd boundary assertion"));
    assert!(body.contains("Repair:\nassert_eq!(discount(100, 100), 90)"));
    assert!(body.contains("Verify:\n`cargo xtask fixtures boundary_gap`"));
    assert!(!body.contains("Confidence"));
    assert!(!body.contains("MissingBoundaryAssertion"));
}

/// A backtick in the changed expression must not close the code span:
/// the posted body keeps `@octocat` and `<img ...>` inside one span, and
/// the plan Markdown (copied into the step summary) reads it back intact.
#[test]
fn inline_comment_body_keeps_backtick_text_inside_one_code_span() {
    let changed = "\"x` @octocat <img src=x onerror=alert(1)> | y\" (equality boundary)";
    let body = comment_body(&serde_json::json!({
        "repair_card": {
            "gap_kind": "MissingBoundaryAssertion",
            "changed_behavior": changed,
            "why_this_matters": "A related test reaches this path.",
            "repair": "Add an exact assertion.",
            "verify_command": "ripr agent verify `x`"
        }
    }));
    assert!(
        body.contains(
            "Changed behavior:\n``\"x` @octocat <img src=x onerror=alert(1)> | y\" (equality boundary)``\n\n"
        ),
        "{body}"
    );
    assert!(
        body.contains("Verify:\n`` ripr agent verify `x` ``"),
        "{body}"
    );
    assert_eq!(
        changed_behavior_from_body(Some(&body)).as_deref(),
        Some(changed)
    );
    assert_eq!(
        verify_from_body(Some(&body)).as_deref(),
        Some("ripr agent verify `x`")
    );

    let fallback = comment_body(&serde_json::json!({
        "missing_discriminator": "input that hits the boundary: a` @octocat\nb",
        "seam": {"expression": "c` @octocat\nd"}
    }));
    assert!(
        fallback.contains("Changed behavior:\n``c` @octocat d``\n\n"),
        "{fallback}"
    );
    assert!(
        fallback.contains("Repair:\nAdd one focused boundary assertion for ``a` @octocat b``."),
        "{fallback}"
    );

    let guidance = serde_json::json!({
        "comments": [{
            "gap_state": "actionable",
            "id": "c",
            "dedupe_key": "ripr:c",
            "placement": {"path": "src/lib.rs", "line": 1, "side": "RIGHT", "mode": "exact_seam_line"},
            "reason": "safe",
            "repair_card": {
                "gap_kind": "MissingBoundaryAssertion",
                "changed_behavior": changed,
                "verify_command": "ripr agent verify `x`"
            }
        }],
        "summary_only": [],
        "suppressed": []
    });
    let report = build_comment_publish_plan_report(CommentPublishPlanInput {
        root: ".".to_string(),
        generated_at: "2026-05-10T12:00:00Z".to_string(),
        mode: CommentMode::Plan,
        max_inline_comments: 3,
        pr_guidance_path: Some("comments.json".to_string()),
        pr_guidance_json: Some(Ok(guidance.to_string())),
        existing_comments_path: None,
        existing_comments_json: None,
        permission: CommentPermissionContext::default(),
    });
    let rendered = render_comment_publish_plan_markdown(&report);
    assert!(
        rendered.contains(
            "  - changed behavior: ``\"x` @octocat <img src=x onerror=alert(1)> | y\" (equality boundary)``\n"
        ),
        "{rendered}"
    );
    assert!(
        rendered.contains("  - verify: `` ripr agent verify `x` ``\n"),
        "{rendered}"
    );
}

/// #4468: prose outside ripr's code spans (Why, Repair, route, gap title
/// and the plan's path) cannot mention a user or render raw HTML, while
/// ripr's own span over the hostile expression stays byte-for-byte.
#[test]
fn inline_comment_prose_neutralises_mentions_and_raw_html() {
    let span = code_span("a` @octocat | <img>");
    let repair = format!("Assert {span} for @octocat <script>alert(1)</script>.");
    let guidance = serde_json::json!({
        "comments": [{
            "gap_state": "actionable",
            "id": "c",
            "dedupe_key": "ripr:c",
            "placement": {"path": "src/`@octocat|<b>.rs", "line": 7, "side": "RIGHT", "mode": "exact_seam_line"},
            "reason": "safe",
            "repair_card": {
                "gap_kind": "Custom@octocat<i>",
                "changed_behavior": "a` @octocat | <img>",
                "why_this_matters": "Ask @octocat\n<img src=x onerror=alert(1)>",
                "repair": repair,
                "repair_route": {"route_kind": "Route@octocat<u>"}
            }
        }],
        "summary_only": [],
        "suppressed": []
    });
    let report = build_comment_publish_plan_report(CommentPublishPlanInput {
        root: ".".to_string(),
        generated_at: "2026-05-10T12:00:00Z".to_string(),
        mode: CommentMode::Plan,
        max_inline_comments: 3,
        pr_guidance_path: Some("comments.json".to_string()),
        pr_guidance_json: Some(Ok(guidance.to_string())),
        existing_comments_path: None,
        existing_comments_json: None,
        permission: CommentPermissionContext::default(),
    });
    let body = report
        .operations
        .first()
        .and_then(|operation| operation.body.clone())
        .unwrap_or_default();
    let joiner = '\u{2060}';
    assert!(
        body.contains(&format!("### ripr gap: custom@{joiner}octocat&lt;i>\n\n")),
        "{body}"
    );
    assert!(
        body.contains(&format!("Changed behavior:\n{span}\n\n")),
        "{body}"
    );
    assert!(
        body.contains(&format!(
            "Why this matters:\nAsk @{joiner}octocat\n&lt;img src=x onerror=alert(1)>\n\n"
        )),
        "{body}"
    );
    assert!(
        body.contains(&format!("Repair route:\nroute@{joiner}octocat&lt;u>\n\n")),
        "{body}"
    );
    assert!(
        body.contains(&format!(
            "Repair:\nAssert {span} for @{joiner}octocat &lt;script>alert(1)&lt;/script>."
        )),
        "{body}"
    );

    let rendered = render_comment_publish_plan_markdown(&report);
    assert!(
        rendered.contains(&format!(
            "- create src/`@{joiner}octocat|&lt;b>.rs:7 `ripr:c`\n"
        )),
        "{rendered}"
    );
    assert!(
        rendered.contains(&format!(
            "  - repair: Assert {span} for @{joiner}octocat &lt;script>alert(1)&lt;/script>.\n"
        )),
        "{rendered}"
    );
    for line in rendered.lines().chain(body.lines()) {
        assert!(!line.contains("@octocat") || line.contains(&span), "{line}");
        assert!(!line.contains("<script>"), "{line}");
    }
}

// RIPR-SPEC-0025: exercise the actual comment-plan producer for both
// repair-card prose fields and the older reason fallback.
fn planned_prose(field: &str, source: &str) -> Result<String, String> {
    let mut item = serde_json::json!({
        "gap_state": "actionable",
        "id": "prose", "dedupe_key": "ripr:prose",
        "placement": {"path": "src/lib.rs", "line": 7,
            "side": "RIGHT", "mode": "exact_seam_line"}
    });
    if field == "reason" {
        item["reason"] = Value::from(source);
    } else {
        item["repair_card"] = serde_json::json!({
            "gap_kind": "MissingBoundaryAssertion", (field): source
        });
    }
    let guidance = serde_json::json!({
        "comments": [item], "summary_only": [], "suppressed": []
    });
    let report = build_comment_publish_plan_report(CommentPublishPlanInput {
        root: ".".to_string(),
        generated_at: "2026-05-10T12:00:00Z".to_string(),
        mode: CommentMode::Plan,
        max_inline_comments: 3,
        pr_guidance_path: Some("comments.json".to_string()),
        pr_guidance_json: Some(Ok(guidance.to_string())),
        existing_comments_path: None,
        existing_comments_json: None,
        permission: CommentPermissionContext::default(),
    });
    assert_eq!(report.operations.len(), 1, "nonempty producer subject");
    report
        .operations
        .first()
        .and_then(|op| op.body.clone())
        .ok_or_else(|| "comment plan needs one rendered body".to_string())
}

#[test]
fn given_block_boundaries_when_comment_prose_is_rendered_then_html_stays_literal()
-> Result<(), String> {
    for field in ["why_this_matters", "repair", "reason"] {
        for (prefix, boundary, escaped_boundary) in [
            ("prefix", "\n\n", "\n\n"),
            ("prefix", "\n \t\n", "\n \t\n"),
            ("prefix", "\r\n\r\n", "\r\n\r\n"),
            ("prefix", "\n# ", "\n# "),
            ("prefix", "\n> ", "\n> "),
            ("prefix", "\n- ", "\n- "),
            ("prefix", "\n---\n", "\n---\n"),
            ("prefix", "\n<div> ", "\n&lt;div> "),
            ("lead\n\nprefix", " | h\n--- | ---\n", " | h\n--- | ---\n"),
        ] {
            let source = format!("{prefix} `left{boundary}@octocat <img src=x>` tail");
            let expected = format!(
                "{prefix} \\`left{escaped_boundary}@\u{2060}octocat &lt;img src=x>\\` tail"
            );
            let body = planned_prose(field, &source)?;
            assert!(body.contains(&expected), "{field} {boundary:?}: {body}");
            assert!(!body.contains("<img src=x>"), "{body}");
            assert!(!body.contains("@octocat"), "{body}");
        }
    }
    Ok(())
}

#[test]
fn given_intentional_markdown_when_comment_prose_is_rendered_then_formatting_is_preserved()
-> Result<(), String> {
    for field in ["why_this_matters", "repair", "reason"] {
        for source in [
            // Without a blank before the table-shaped fragment, the label
            // and fragment share a paragraph containing one code span.
            "prefix `left | h\n--- | ---\n@octocat <img src=x>` tail",
            "**strong** and *emphasis* [link](https://example.test)",
            "prefix `left\n@octocat <img src=x>` tail",
            "prefix ``left` @octocat <img src=x>`` tail",
            "lead\n\n> `left\n> @octocat <img src=x>` tail",
            "lead\n\n```text\n@octocat <img src=x>\n```\n\ntail",
            "lead\n\n    @octocat <img src=x>\n\ntail",
        ] {
            let body = planned_prose(field, source)?;
            assert!(body.contains(source), "{field} {source:?}: {body}");
        }
    }
    Ok(())
}

/// RIPR-SPEC-0025: verify parsed destinations, not just escaped HTML spelling.
#[test]
fn given_link_destinations_when_comment_prose_is_rendered_then_link_values_are_preserved()
-> Result<(), String> {
    use pulldown_cmark::{Event, Options, Parser, Tag};

    for field in ["why_this_matters", "repair", "reason"] {
        for (source, destination, title) in [
            ("[link](<https://example.test>)", "https://example.test", ""),
            (
                "[**link**](<https://example.test/@owner> \"title <x> @owner\")",
                "https://example.test/@owner",
                "title <x> @owner",
            ),
            (
                "[link][ref]\n\n[ref]: <https://example.test/a`b>",
                "https://example.test/a`b",
                "",
            ),
            (
                "[**@octocat** <img src=x>](<https://example.test>)",
                "https://example.test",
                "",
            ),
            (
                "[`@octocat <img src=x>`](<https://example.test>)",
                "https://example.test",
                "",
            ),
            (
                "[`code`]\n\n[`code`]: <https://example.test>",
                "https://example.test",
                "",
            ),
            (
                "[`@octocat`][]\n\n[`@octocat`]: <https://example.test>",
                "https://example.test",
                "",
            ),
            (
                "[**@octocat**][`<img>`]\n\n[`<img>`]: <https://example.test>",
                "https://example.test",
                "",
            ),
        ] {
            let body = planned_prose(field, source)?;
            let mut links = Vec::new();
            for event in Parser::new_ext(&body, Options::ENABLE_TABLES) {
                match event {
                    Event::Start(Tag::Link {
                        dest_url, title, ..
                    }) => {
                        links.push((dest_url.to_string(), title.to_string()));
                    }
                    Event::Html(html) | Event::InlineHtml(html) => {
                        assert!(html.is_empty(), "raw HTML: {body}");
                    }
                    Event::Text(text) => assert!(!text.contains("@octocat"), "{body}"),
                    _ => {}
                }
            }
            assert_eq!(
                links,
                [(destination.to_string(), title.to_string())],
                "{body}"
            );
            assert_eq!(super::super::markdown::prose(&body), body);
            if source.contains("**") {
                assert!(Parser::new(&body).any(|event| matches!(event, Event::Start(Tag::Strong))));
            }
        }
    }
    Ok(())
}

/// #4446: an oversized expression from user source is bounded per field,
/// with an elision marker, cut on a char boundary before the code span.
#[test]
fn inline_comment_body_bounds_an_oversized_expression() {
    let literal = format!("x == \"{}é`\"", "a".repeat(40_000));
    let body = comment_body(&serde_json::json!({
        "repair_card": {
            "gap_kind": "MissingBoundaryAssertion",
            "changed_behavior": literal,
            "why_this_matters": format!("Changed behavior {literal} has a gap."),
            "repair": literal,
            "verify_command": format!("ripr agent verify {literal}")
        }
    }));
    assert!(body.len() < 10_000, "body is {} bytes", body.len());
    assert!(
        projected_published_body_bytes(&body, "ripr:c") < PUBLISHED_BODY_BYTE_CEILING,
        "{}",
        body.len()
    );
    assert!(body.contains("... [ripr elided 39"), "{body}");
    let changed = changed_behavior_from_body(Some(&body)).unwrap_or_default();
    assert_eq!(
        changed,
        format!(
            "x == \"{} ... [ripr elided 39009 chars]",
            "a".repeat(CODE_FIELD_CHAR_BUDGET - 6)
        )
    );

    let fallback = comment_body(&serde_json::json!({
        "missing_discriminator": "x",
        "seam": {"expression": "é".repeat(5_000)}
    }));
    assert!(
        fallback.contains(&format!(
            "Changed behavior:\n`{} ... [ripr elided 4000 chars]`\n\n",
            "é".repeat(CODE_FIELD_CHAR_BUDGET)
        )),
        "{fallback}"
    );
    assert_eq!(bounded_field("short", 10), "short");
    assert_eq!(bounded_field("ééé", 2), "éé ... [ripr elided 1 chars]");
}

/// #4446: a body whose published form would pass the ceiling is kept out
/// of the batched review with a machine-readable skip reason, and the
/// other comments in the plan stay publishable.
#[test]
fn inline_comment_publish_plan_skips_an_over_ceiling_body() {
    let oversized_key = format!("ripr:{}", "k".repeat(70_000));
    let guidance = serde_json::json!({
        "comments": [
            {
                "gap_state": "actionable",
                "id": "big",
                "dedupe_key": oversized_key,
                "placement": {"path": "src/lib.rs", "line": 1, "side": "RIGHT", "mode": "exact_seam_line"},
                "reason": "safe"
            },
            {
                "gap_state": "actionable",
                "id": "small",
                "dedupe_key": "ripr:small",
                "placement": {"path": "src/lib.rs", "line": 2, "side": "RIGHT", "mode": "exact_seam_line"},
                "reason": "safe"
            }
        ],
        "summary_only": [],
        "suppressed": []
    });
    let input = |guidance: &Value| CommentPublishPlanInput {
        root: ".".to_string(),
        generated_at: "2026-05-10T12:00:00Z".to_string(),
        mode: CommentMode::Inline,
        max_inline_comments: 3,
        pr_guidance_path: Some("comments.json".to_string()),
        pr_guidance_json: Some(Ok(guidance.to_string())),
        existing_comments_path: None,
        existing_comments_json: None,
        permission: CommentPermissionContext {
            pull_request: Some(1),
            event_name: Some("pull_request".to_string()),
            head_repo: Some("EffortlessMetrics/ripr".to_string()),
            base_repo: Some("EffortlessMetrics/ripr".to_string()),
            token_available: true,
            write_permission: true,
        },
    };
    let report = build_comment_publish_plan_report(input(&guidance));
    assert!(
        report
            .operations
            .iter()
            .all(|operation| operation.dedupe_key == "ripr:small" && operation.safe_to_publish),
        "{:?}",
        report.operations.len()
    );
    assert_eq!(report.operations.len(), 1);
    assert_eq!(report.summary.publishable, 1);
    assert!(report.summary.safe_to_publish);
    assert_eq!(report.skipped.len(), 1);
    assert_eq!(
        report.skipped[0].skip_reason,
        SKIP_REASON_COMMENT_BODY_TOO_LARGE
    );
    assert_eq!(report.skipped[0].source_id.as_deref(), Some("big"));

    let alone = serde_json::json!({
        "comments": [guidance["comments"][0].clone()],
        "summary_only": [],
        "suppressed": []
    });
    let report = build_comment_publish_plan_report(input(&alone));
    assert!(report.operations.is_empty());
    assert!(!report.summary.safe_to_publish);
    let rendered = render_comment_publish_plan_markdown(&report);
    assert!(rendered.contains("too large to post inline"), "{rendered}");
}

#[test]
fn inline_comment_body_fallback_still_uses_repair_card_shape() {
    let body = comment_body(&serde_json::json!({
        "kind": "predicate_boundary",
        "seam": {"expression": "amount >= threshold"},
        "missing_discriminator": "input that hits the boundary: amount == threshold"
    }));

    assert!(body.contains("### ripr gap: missing boundary assertion"));
    assert!(body.contains("Changed behavior:\n`amount >= threshold`"));
    assert!(body.contains("Repair route:\nadd boundary assertion"));
    assert!(
        body.contains("Repair:\nAdd one focused boundary assertion for `amount == threshold`.")
    );
    assert!(body.contains("Verify:\n`ripr agent verify`"));
    assert!(!body.contains("RIPR advisory: static evidence"));
}

/// #18042: the changed behavior is the seam's expression, never the
/// discriminator the tests lack; with no expression the section is left
/// out, and only a boundary seam is described as a missing boundary.
#[test]
fn inline_comment_fallback_names_the_changed_code_and_the_seam_kind() {
    let card = |kind: Option<&str>, expression: Option<&str>| {
        let mut item = serde_json::json!({
            "missing_discriminator": "10 (equality boundary)",
            "placement": {"path": "src/lib.rs", "line": 2}
        });
        if let Some(kind) = kind {
            item["kind"] = serde_json::json!(kind);
        }
        if let Some(expression) = expression {
            item["seam"] = serde_json::json!({"line": 2, "expression": expression});
        }
        comment_body(&item)
    };

    let boundary = card(Some("predicate_boundary"), Some("weight >= 10"));
    assert!(
        boundary.contains("Changed behavior:\n`weight >= 10`\n\n"),
        "{boundary}"
    );
    assert!(!boundary.contains("Changed behavior:\n`10"), "{boundary}");
    assert!(
        boundary
            .contains("Repair:\nAdd one focused boundary assertion for `10 (equality boundary)`."),
        "{boundary}"
    );
    assert_eq!(
        changed_behavior_from_body(Some(&boundary)).as_deref(),
        Some("weight >= 10")
    );

    let unplaced = card(Some("predicate_boundary"), None);
    assert!(!unplaced.contains("Changed behavior"), "{unplaced}");
    assert!(unplaced.contains("`10 (equality boundary)`"), "{unplaced}");
    let blank = card(Some("predicate_boundary"), Some("  "));
    assert!(!blank.contains("Changed behavior"), "{blank}");

    let other = card(Some("return_value"), Some("total * 2"));
    assert!(
        other.starts_with("### ripr gap: missing discriminator\n\n"),
        "{other}"
    );
    assert!(other.contains("Changed behavior:\n`total * 2`"), "{other}");
    assert!(other.contains("Repair route:\nadd focused test"), "{other}");
    assert!(
        !other.to_lowercase().contains("boundary assertion"),
        "{other}"
    );
    assert!(other.contains("`10 (equality boundary)`"), "{other}");

    // Guidance older than the `kind` field keeps the boundary wording.
    let legacy = card(None, Some("weight >= 10"));
    assert!(
        legacy.starts_with("### ripr gap: missing boundary assertion"),
        "{legacy}"
    );
}

/// #3906: a card that carries the repair start closes with it instead of
/// the bare verify line; the card without it keeps the verify line.
#[test]
fn inline_comment_body_starts_the_repair_when_the_card_carries_it() {
    let command = "ripr agent repair --root . --seam-id 67fc764ba37d77bd --phase before";
    let body = comment_body(&serde_json::json!({
        "missing_discriminator": "input that hits the boundary: amount == threshold",
        "llm_guidance": { "repair_command": command }
    }));

    assert!(body.contains("Repair:\nAdd one focused boundary assertion"));
    assert!(
        body.contains(&format!("Start the repair:\n`{command}`")),
        "{body}"
    );
    assert!(body.contains("It prints the after-phase command"), "{body}");
    assert!(!body.contains("--phase after"), "{body}");
    assert!(!body.contains("Verify:"), "{body}");

    let blank = comment_body(&serde_json::json!({
        "missing_discriminator": "input that hits the boundary: amount == threshold",
        "llm_guidance": { "repair_command": "  " }
    }));
    assert!(blank.contains("Verify:\n`ripr agent verify`"), "{blank}");
    assert!(!blank.contains("Start the repair"), "{blank}");
}

/// #20561: a card read against its diff closes with its own check, because
/// `ripr agent verify` reads the head source alone.
#[test]
fn inline_comment_body_verifies_a_diff_read_card_with_its_own_check() {
    let recheck = "ripr check --root . --base origin/main";
    let mut card = serde_json::json!({
        "missing_discriminator": "100 (equality boundary)",
        "boundary_read_from": "diff",
        "llm_guidance": { "verify_command": recheck }
    });
    let body = comment_body(&card);
    assert!(body.contains(&format!("Verify:\n`{recheck}`")), "{body}");
    assert!(!body.contains("ripr agent"), "{body}");

    // Without the marker the verify command belongs to the repair workflow
    // and the comment names it as before.
    card["boundary_read_from"] = Value::Null;
    let body = comment_body(&card);
    assert!(body.contains("Verify:\n`ripr agent verify`"), "{body}");
}

#[test]
fn inline_comment_publish_plan_matches_fixture_corpus() -> Result<(), String> {
    for case in fixture_cases()? {
        let report = build_comment_publish_plan_report(input_for_case(&case)?);
        let rendered_json = render_comment_publish_plan_json(&report)?;
        let rendered_value: Value = serde_json::from_str(&rendered_json)
            .map_err(|err| format!("parse rendered JSON for {}: {err}", case.id))?;
        let expected_json = read_file(&repo_root()?.join(&case.expected_report))?;
        let expected_value: Value = serde_json::from_str(&expected_json)
            .map_err(|err| format!("parse expected JSON for {}: {err}", case.id))?;
        assert_eq!(rendered_value, expected_value, "case {}", case.id);

        let rendered_md = render_comment_publish_plan_markdown(&report);
        let expected_md = read_file(&repo_root()?.join(&case.expected_markdown))?;
        assert_eq!(rendered_md, expected_md, "case {}", case.id);
    }
    Ok(())
}

#[test]
fn inline_comment_publish_plan_uses_spec0068_inline_cap_token() -> Result<(), String> {
    let report = build_comment_publish_plan_report(CommentPublishPlanInput {
        root: ".".to_string(),
        generated_at: "2026-05-10T12:00:00Z".to_string(),
        mode: CommentMode::Plan,
        max_inline_comments: 1,
        pr_guidance_path: Some("comments.json".to_string()),
        pr_guidance_json: Some(Ok(
            r#"{"comments":[{"gap_state":"actionable","id":"one","dedupe_key":"ripr:one","placement":{"path":"src/lib.rs","line":1}},{"gap_state":"actionable","id":"two","dedupe_key":"ripr:two","placement":{"path":"src/lib.rs","line":2}}],"summary_only":[],"suppressed":[]}"#
                .to_string(),
        )),
        existing_comments_path: None,
        existing_comments_json: None,
        permission: CommentPermissionContext::default(),
    });

    assert_eq!(report.summary.publishable, 1);
    assert_eq!(report.summary.skipped, 1);
    assert_eq!(
        report.skipped[0].skip_reason,
        SUMMARY_REASON_INLINE_CAP_REACHED
    );
    assert!(
        report
            .skipped
            .iter()
            .all(|skipped| skipped.skip_reason != "cap_reached"),
        "SPEC-0068 collapses the historical publish-plan cap_reached token"
    );
    Ok(())
}

/// #20325: the plan carries how many findings the report itself left out, so
/// the review text can state them; a complete report adds no field.
#[test]
fn the_plan_counts_findings_the_review_report_left_out() -> Result<(), String> {
    let summary = |scope: Value| -> Result<Value, String> {
        let guidance = serde_json::json!({
            "analysis_scope": scope, "comments": [], "summary_only": [], "suppressed": []
        });
        let report = plan_for_guidance(&guidance.to_string(), None);
        let rendered = render_comment_publish_plan_json(&report)?;
        let plan: Value = serde_json::from_str(&rendered).map_err(|err| err.to_string())?;
        Ok(plan["summary"].clone())
    };
    let capped = summary(serde_json::json!({
        "cap_omitted_seams": 5, "unevaluated_seams": 2, "budget_stopped_seams": 3
    }))?;
    assert_eq!(capped["cap_omitted_seams"], 5);
    assert_eq!(capped["unevaluated_seams"], 5);
    let whole = summary(serde_json::json!({"cap_omitted_seams": 0}))?;
    assert!(whole.get("cap_omitted_seams").is_none(), "{whole}");
    assert!(whole.get("unevaluated_seams").is_none(), "{whole}");
    // A cap that dropped only unchanged code is not this pull request's news.
    let unchanged = summary(serde_json::json!({
        "cap_omitted_seams": 5, "cap_omitted_seams_may_include_changed_lines": false
    }))?;
    assert!(unchanged.get("cap_omitted_seams").is_none(), "{unchanged}");
    Ok(())
}

#[test]
fn a_static_limitation_is_never_planned_as_an_inline_comment() -> Result<(), String> {
    // Two limitation cards share a line and sit ahead of a real gap, as
    // they did on a three-file pull request. Only the gap is published,
    // and the limitations do not use up the cap.
    let guidance = r#"{"comments":[
            {"id":"a","gap_state":"static_limitation","dedupe_key":"ripr:a","reason":"RIPR has no test to suggest here.","placement":{"path":"src/parse.rs","line":2}},
            {"id":"b","gap_state":"static_limitation","dedupe_key":"ripr:b","reason":"RIPR has no test to suggest here.","placement":{"path":"src/parse.rs","line":2}},
            {"id":"c","gap_state":"actionable","dedupe_key":"ripr:c","missing_discriminator":"20 (equality boundary)","placement":{"path":"src/pricing.rs","line":2}}
        ],"summary_only":[],"suppressed":[]}"#;
    let report = build_comment_publish_plan_report(CommentPublishPlanInput {
        root: ".".to_string(),
        generated_at: "2026-05-10T12:00:00Z".to_string(),
        mode: CommentMode::Inline,
        max_inline_comments: 1,
        pr_guidance_path: Some("comments.json".to_string()),
        pr_guidance_json: Some(Ok(guidance.to_string())),
        existing_comments_path: None,
        existing_comments_json: None,
        permission: CommentPermissionContext {
            pull_request: Some(7),
            event_name: Some("pull_request".to_string()),
            head_repo: Some("o/r".to_string()),
            base_repo: Some("o/r".to_string()),
            token_available: true,
            write_permission: true,
        },
    });

    assert_eq!(report.summary.publishable, 1);
    assert_eq!(report.operations.len(), 1);
    assert_eq!(report.operations[0].source_id, "c");
    let body = report.operations[0].body.as_deref().ok_or("missing body")?;
    assert!(body.contains("20 (equality boundary)"), "{body}");
    let skipped: Vec<(&str, &str)> = report
        .skipped
        .iter()
        .map(|item| {
            (
                item.source_id.as_deref().unwrap_or(""),
                item.skip_reason.as_str(),
            )
        })
        .collect();
    assert_eq!(
        skipped,
        [("a", "not_publishable"), ("b", "not_publishable")]
    );
    // The internal fallback body never reaches a pull request.
    assert!(
        !render_comment_publish_plan_json(&report)?.contains("repair route missing"),
        "a limitation must not fall through to the placeholder repair body"
    );
    let markdown = render_comment_publish_plan_markdown(&report);
    assert!(
        markdown.contains("2 recommendations have no test to suggest and stay in `comments.md`"),
        "{markdown}"
    );
    Ok(())
}

fn plan_for_guidance(guidance: &str, existing: Option<&str>) -> CommentPublishPlanReport {
    build_comment_publish_plan_report(CommentPublishPlanInput {
        root: ".".to_string(),
        generated_at: "2026-05-10T12:00:00Z".to_string(),
        mode: CommentMode::Inline,
        max_inline_comments: 3,
        pr_guidance_path: Some("comments.json".to_string()),
        pr_guidance_json: Some(Ok(guidance.to_string())),
        existing_comments_path: existing.map(|_| "existing.json".to_string()),
        existing_comments_json: existing.map(|text| Ok(text.to_string())),
        permission: CommentPermissionContext {
            pull_request: Some(7),
            event_name: Some("pull_request".to_string()),
            head_repo: Some("o/r".to_string()),
            base_repo: Some("o/r".to_string()),
            token_available: true,
            write_permission: true,
        },
    })
}

#[test]
fn only_an_actionable_gap_state_is_planned_inline() {
    // Fail closed: every state but `actionable`, and a card that names no
    // state at all, is kept out of inline comments. Only the actionable
    // card is published.
    let guidance = r#"{"comments":[
            {"id":"unknown","gap_state":"unknown","dedupe_key":"ripr:unknown","placement":{"path":"src/a.rs","line":1}},
            {"id":"observed","gap_state":"already_observed","dedupe_key":"ripr:observed","placement":{"path":"src/a.rs","line":2}},
            {"id":"internal","gap_state":"internal_only","dedupe_key":"ripr:internal","placement":{"path":"src/a.rs","line":3}},
            {"id":"none","dedupe_key":"ripr:none","placement":{"path":"src/a.rs","line":4}},
            {"id":"ok","gap_state":"actionable","dedupe_key":"ripr:ok","missing_discriminator":"20","placement":{"path":"src/a.rs","line":5}}
        ],"summary_only":[],"suppressed":[]}"#;
    let report = plan_for_guidance(guidance, None);
    let published: Vec<&str> = report
        .operations
        .iter()
        .map(|operation| operation.source_id.as_str())
        .collect();
    assert_eq!(published, ["ok"]);
    let skipped: Vec<(&str, &str)> = report
        .skipped
        .iter()
        .map(|item| {
            (
                item.source_id.as_deref().unwrap_or(""),
                item.skip_reason.as_str(),
            )
        })
        .collect();
    assert_eq!(
        skipped,
        [
            ("unknown", "not_publishable"),
            ("observed", "not_publishable"),
            ("internal", "not_publishable"),
            ("none", "not_publishable"),
        ]
    );
}

#[test]
fn a_placeholder_comment_from_an_older_run_is_planned_as_stale_delete() {
    // An earlier run posted the placeholder body for a card that is now a
    // static limitation. The card is skipped, so nothing matches the
    // existing comment and it is planned for deletion.
    let guidance = r#"{"comments":[
            {"id":"a","gap_state":"static_limitation","dedupe_key":"ripr:a","placement":{"path":"src/a.rs","line":1}}
        ],"summary_only":[],"suppressed":[]}"#;
    let existing = r#"{"comments":[{"comment_id":42,"dedupe_key":"ripr:a"}]}"#;
    let report = plan_for_guidance(guidance, Some(existing));
    assert_eq!(report.operations.len(), 1);
    let operation = &report.operations[0];
    assert_eq!(operation.operation, "delete");
    assert_eq!(operation.existing_comment_id, Some(42));
    assert_eq!(operation.placement.mode, "stale_existing");
    assert_eq!(report.skipped[0].skip_reason, "not_publishable");
}

fn planned(report: &CommentPublishPlanReport) -> Vec<(&str, &str, Option<u64>)> {
    report
        .operations
        .iter()
        .map(|operation| {
            (
                operation.operation.as_str(),
                operation.dedupe_key.as_str(),
                operation.existing_comment_id,
            )
        })
        .collect()
}

#[test]
fn a_comment_github_moved_with_the_code_is_updated_not_duplicated() {
    // A line inserted above the seam changes its key (the key carries the
    // line), while GitHub moves the posted comment to the seam's new line.
    // Found on a live PR (#2379): the plan created a second, identical
    // comment on line 5 and listed the moved one as stale.
    let guidance = r#"{"comments":[
            {"id":"new","gap_state":"actionable","dedupe_key":"ripr:new:src/a.rs:5","missing_discriminator":"90","placement":{"path":"src/a.rs","line":5}}
        ],"summary_only":[],"suppressed":[]}"#;
    let existing = r#"{"comments":[{"comment_id":42,"dedupe_key":"ripr:old:src/a.rs:3","path":"src/a.rs","line":5,"side":"RIGHT","outdated":false}]}"#;
    let report = plan_for_guidance(guidance, Some(existing));
    assert_eq!(
        planned(&report),
        [("update", "ripr:new:src/a.rs:5", Some(42))]
    );
    assert!(
        report
            .warnings
            .iter()
            .all(|warning| warning.kind != "stale_existing_comment"),
        "{:?}",
        report.warnings
    );
}

#[test]
fn an_outdated_or_differently_placed_comment_is_not_taken_over() {
    // GitHub could not follow comment 42's line (outdated), and comment 43
    // sits on another line, so neither is the same comment moved: the
    // recommendation is created and all three stay stale. This guidance
    // discloses no analysis scope, so none is called no longer reported.
    let guidance = r#"{"comments":[
            {"id":"new","gap_state":"actionable","dedupe_key":"ripr:new:src/a.rs:5","missing_discriminator":"90","placement":{"path":"src/a.rs","line":5}}
        ],"summary_only":[],"suppressed":[]}"#;
    let existing = r#"{"comments":[
            {"comment_id":42,"dedupe_key":"ripr:old:src/a.rs:3","path":"src/a.rs","line":5,"side":"RIGHT","outdated":true},
            {"comment_id":43,"dedupe_key":"ripr:other:src/a.rs:9","path":"src/a.rs","line":9,"side":"RIGHT","outdated":false},
            {"comment_id":44,"dedupe_key":"ripr:moved:src/b.rs:5","path":"src/b.rs","line":5,"side":"RIGHT","outdated":false}
        ]}"#;
    let report = plan_for_guidance(guidance, Some(existing));
    assert_eq!(
        planned(&report),
        [
            ("create", "ripr:new:src/a.rs:5", None),
            ("delete", "ripr:moved:src/b.rs:5", Some(44)),
            ("delete", "ripr:old:src/a.rs:3", Some(42)),
            ("delete", "ripr:other:src/a.rs:9", Some(43)),
        ]
    );
}

const FIXED_GAP_CARD: &str = "### ripr gap: missing boundary assertion\n\nChanged behavior:\n`200`\n\nWhy this matters:\nw\n\nRepair:\nr\n\nVerify:\n`ripr agent verify`";

/// `guidance` with the scope disclosure a complete diff-scoped
/// `review-comments` run writes for a change to `src/lib.rs`.
fn scoped(guidance: &str) -> String {
    scoped_with(guidance, |_| {})
}

fn scoped_with(guidance: &str, edit: impl FnOnce(&mut Value)) -> String {
    let mut value: Value = serde_json::from_str(guidance).unwrap_or(Value::Null);
    value["analysis_scope"] = serde_json::json!({
        "scope": "diff_scoped_changed_files",
        "cap_omitted_seams": 0,
        "omitted_by_policy": 0,
        "changed_files": ["src/lib.rs"],
        "changed_production_files": ["src/lib.rs"]
    });
    edit(&mut value["analysis_scope"]);
    value.to_string()
}

const NOTHING_REPORTED: &str = r#"{"comments":[],"summary_only":[],"suppressed":[]}"#;

fn existing_fixed_gap(resolved: bool) -> String {
    let mut comment = serde_json::json!({
        "comment_id": 42, "dedupe_key": "ripr:gone:src/lib.rs:16", "path": "src/lib.rs",
        "line": 16, "side": "RIGHT", "body": FIXED_GAP_CARD, "outdated": false
    });
    if resolved {
        comment["resolved"] = serde_json::json!(true);
    }
    serde_json::json!({ "comments": [comment] }).to_string()
}

#[test]
fn a_comment_whose_gap_was_fixed_is_rewritten_in_place_not_left_standing() {
    // #17596, seen on scratch PR #17581: push 2 added the test the comment
    // asked for, the guidance no longer lists the gap, and the comment stayed
    // on the PR unchanged because stale cleanup was a review-only delete.
    let report = plan_for_guidance(&scoped(NOTHING_REPORTED), Some(&existing_fixed_gap(false)));
    assert_eq!(
        planned(&report),
        [("resolve", "ripr:gone:src/lib.rs:16", Some(42))]
    );
    let operation = &report.operations[0];
    assert_eq!(
        operation.body.as_deref(),
        Some("~~**ripr: missing boundary assertion**~~ No longer reported.")
    );
    assert_eq!(operation.placement.mode, "resolved_existing");
    assert_eq!(operation.source_collection, "existing_comments");
    assert!(operation.safe_to_publish);
    assert_eq!(report.summary.planned_resolve, 1);
    assert_eq!(report.summary.planned_delete, 0);
    assert_eq!(report.summary.publishable, 0);
    // Nothing to create, yet the plan must reach the publish step.
    assert!(report.summary.safe_to_publish);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let markdown = render_comment_publish_plan_markdown(&report);
    assert!(
        markdown.contains(
            "- mark as no longer reported: existing RIPR comment `ripr:gone:src/lib.rs:16`\n"
        ),
        "{markdown}"
    );
}

#[test]
fn the_fixed_seam_counted_as_a_policy_omission_does_not_hold_its_comment() {
    // What a real run writes once the test is added: the seam on the changed
    // line is judged, found not actionable, and counted in
    // `omitted_by_policy`. That count is the fixed gap, not a missing one.
    let guidance = scoped_with(NOTHING_REPORTED, |scope| {
        scope["omitted_by_policy"] = serde_json::json!(1);
    });
    let report = plan_for_guidance(&guidance, Some(&existing_fixed_gap(false)));
    assert_eq!(
        planned(&report),
        [("resolve", "ripr:gone:src/lib.rs:16", Some(42))]
    );
}

#[test]
fn an_unjudged_seam_outside_the_fixed_function_does_not_hold_its_comment() {
    // #20321: the test was added, and the only seam ripr could not judge is
    // in a function the pull request did not change. The producer lists the
    // changed function (lines 14 to 20) as fully judged.
    let planned_for = |start: u64, end: u64| {
        let guidance = scoped_with(NOTHING_REPORTED, |scope| {
            scope["omitted_by_policy"] = serde_json::json!(2);
            scope["static_limited_omitted_seams"] = serde_json::json!(1);
            scope["fully_judged_changed_functions"] = serde_json::json!([
                {"file": "src/lib.rs", "owner": "f", "start_line": start, "end_line": end}
            ]);
        });
        let report = plan_for_guidance(&guidance, Some(&existing_fixed_gap(false)));
        (
            report.operations[0].operation.clone(),
            report.summary.safe_to_publish,
        )
    };
    assert_eq!(planned_for(14, 20), ("resolve".to_string(), true));
    // Control: the listed function is another one, so the unjudged seam may
    // sit in the comment's own function.
    assert_eq!(planned_for(17, 30), ("delete".to_string(), false));
}

#[test]
fn a_comment_already_marked_as_no_longer_reported_is_kept_not_rewritten_again() {
    let report = plan_for_guidance(&scoped(NOTHING_REPORTED), Some(&existing_fixed_gap(true)));
    assert_eq!(
        planned(&report),
        [("keep", "ripr:gone:src/lib.rs:16", Some(42))]
    );
    assert_eq!(report.operations[0].body, None);
    assert!(!report.operations[0].safe_to_publish);
    assert_eq!(report.summary.planned_resolve, 0);
    assert_eq!(report.summary.planned_keep, 1);
    assert!(!report.summary.safe_to_publish);
    let markdown = render_comment_publish_plan_markdown(&report);
    assert!(
        markdown.contains("- keep (already marked as no longer reported): existing RIPR comment"),
        "{markdown}"
    );
}

#[test]
fn a_gap_that_comes_back_rewrites_the_marked_comment_with_its_card() {
    let guidance = r#"{"comments":[
            {"id":"back","gap_state":"actionable","dedupe_key":"ripr:gone:src/lib.rs:16","missing_discriminator":"200","placement":{"path":"src/lib.rs","line":16}}
        ],"summary_only":[],"suppressed":[]}"#;
    let existing = r#"{"comments":[{"comment_id":42,"dedupe_key":"ripr:gone:src/lib.rs:16","path":"src/lib.rs","line":16,"side":"RIGHT","body":"__ripr_resolved_presentation__","outdated":false,"resolved":true}]}"#;
    let report = plan_for_guidance(&scoped(guidance), Some(existing));
    assert_eq!(
        planned(&report),
        [("update", "ripr:gone:src/lib.rs:16", Some(42))]
    );
    assert!(
        report.operations[0]
            .body
            .as_deref()
            .is_some_and(|body| body.starts_with("### ripr gap: ")),
    );
}

#[test]
fn a_comment_is_not_called_no_longer_reported_while_ripr_still_lists_its_gap() {
    // The rewrite is a statement about what RIPR reports, so each of these
    // keeps today's review-only delete.
    let existing = existing_fixed_gap(false);
    let with_scope = |edit: fn(&mut Value)| scoped_with(NOTHING_REPORTED, edit);
    let cases = [
        (
            "incomplete analysis",
            scoped(r#"{"status":"incomplete","comments":[],"summary_only":[],"suppressed":[]}"#),
        ),
        (
            "listed as summary-only",
            scoped(
                r#"{"comments":[],"summary_only":[{"id":"s","dedupe_key":"ripr:gone:src/lib.rs:16","placement":null}],"suppressed":[]}"#,
            ),
        ),
        (
            "suppressed",
            scoped(
                r#"{"comments":[],"summary_only":[],"suppressed":[{"id":"s","dedupe_key":"ripr:gone:src/lib.rs:16"}]}"#,
            ),
        ),
        (
            "no test to suggest",
            scoped(
                r#"{"comments":[{"id":"a","gap_state":"static_limitation","dedupe_key":"ripr:gone:src/lib.rs:16","placement":{"path":"src/lib.rs","line":16}}],"summary_only":[],"suppressed":[]}"#,
            ),
        ),
        (
            "moved with the code, then not posted",
            scoped(
                r#"{"comments":[{"id":"a","gap_state":"static_limitation","dedupe_key":"ripr:new:src/lib.rs:16","placement":{"path":"src/lib.rs","line":16}}],"summary_only":[],"suppressed":[]}"#,
            ),
        ),
        (
            "listed without a placement under a new seam id on the same line",
            scoped(
                r#"{"comments":[],"summary_only":[{"id":"s","dedupe_key":"ripr:renamed:src/lib.rs:16","placement":null}],"suppressed":[]}"#,
            ),
        ),
        // The gap may be among seams this run left out of the document.
        ("no scope disclosure", NOTHING_REPORTED.to_string()),
        (
            "seams dropped by the cap",
            with_scope(|scope| scope["cap_omitted_seams"] = serde_json::json!(1)),
        ),
        (
            "changed seams ripr could not judge",
            with_scope(|scope| {
                scope["omitted_by_policy"] = serde_json::json!(1);
                scope["static_limited_omitted_seams"] = serde_json::json!(1);
            }),
        ),
        (
            "an undisclosed policy omission count",
            with_scope(|scope| {
                if let Some(scope) = scope.as_object_mut() {
                    scope.remove("omitted_by_policy");
                }
            }),
        ),
        (
            "a producer that predates the omission counts",
            with_scope(|scope| {
                if let Some(scope) = scope.as_object_mut() {
                    scope.remove("cap_omitted_seams");
                }
            }),
        ),
        (
            "seams the staged scope skipped",
            with_scope(|scope| scope["unevaluated_seams"] = serde_json::json!(2)),
        ),
        (
            "seams the review budget stopped",
            with_scope(|scope| scope["budget_stopped_seams"] = serde_json::json!(2)),
        ),
        (
            "the file was not parsed",
            with_scope(|scope| scope["parser_declined_files"] = serde_json::json!(["src/lib.rs"])),
        ),
        (
            "the file is outside the analyzed files",
            with_scope(|scope| {
                scope["changed_production_files"] = serde_json::json!(["src/other.rs"])
            }),
        ),
        (
            "a working-set scope",
            with_scope(|scope| scope["scope"] = serde_json::json!("working_set")),
        ),
    ];
    for (name, guidance) in cases {
        let report = plan_for_guidance(&guidance, Some(&existing));
        let stale: Vec<_> = planned(&report)
            .into_iter()
            .filter(|(_, key, _)| *key == "ripr:gone:src/lib.rs:16")
            .collect();
        assert_eq!(
            stale,
            [("delete", "ripr:gone:src/lib.rs:16", Some(42))],
            "{name}"
        );
        assert_eq!(report.summary.planned_resolve, 0, "{name}");
        assert!(!report.summary.safe_to_publish, "{name}");
    }
}

#[test]
fn over_the_cap_recommendation_keeps_its_comment_out_of_the_no_longer_reported_rewrite() {
    // Four actionable gaps, cap 3: the fourth is still reported but not
    // posted this run, so its earlier comment is not rewritten.
    let item = |n: u32| {
        format!(
            r#"{{"id":"g{n}","gap_state":"actionable","dedupe_key":"ripr:g{n}:src/a.rs:{n}","missing_discriminator":"{n}","placement":{{"path":"src/a.rs","line":{n}}}}}"#
        )
    };
    let guidance = format!(
        r#"{{"comments":[{},{},{},{}],"summary_only":[],"suppressed":[]}}"#,
        item(1),
        item(2),
        item(3),
        item(4)
    );
    let existing = r#"{"comments":[{"comment_id":9,"dedupe_key":"ripr:g4:src/a.rs:4","path":"src/a.rs","line":4,"side":"RIGHT","outdated":false}]}"#;
    let guidance = scoped_with(&guidance, |scope| {
        scope["changed_production_files"] = serde_json::json!(["src/a.rs"]);
    });
    let report = plan_for_guidance(&guidance, Some(existing));
    assert!(
        planned(&report).contains(&("delete", "ripr:g4:src/a.rs:4", Some(9))),
        "{:?}",
        planned(&report)
    );
    assert_eq!(report.summary.planned_resolve, 0);
}

#[test]
fn a_no_longer_reported_rewrite_is_dry_outside_a_safe_inline_context() {
    let guidance = scoped(NOTHING_REPORTED);
    let existing = existing_fixed_gap(false);
    let mut input = CommentPublishPlanInput {
        root: ".".to_string(),
        generated_at: "2026-05-10T12:00:00Z".to_string(),
        mode: CommentMode::Plan,
        max_inline_comments: 3,
        pr_guidance_path: Some("comments.json".to_string()),
        pr_guidance_json: Some(Ok(guidance)),
        existing_comments_path: Some("existing.json".to_string()),
        existing_comments_json: Some(Ok(existing)),
        permission: CommentPermissionContext {
            pull_request: Some(7),
            event_name: Some("pull_request".to_string()),
            head_repo: Some("o/r".to_string()),
            base_repo: Some("o/r".to_string()),
            token_available: true,
            write_permission: true,
        },
    };
    let plan_mode = build_comment_publish_plan_report(input.clone());
    assert_eq!(plan_mode.operations[0].operation, "resolve");
    assert!(!plan_mode.operations[0].safe_to_publish);
    assert!(!plan_mode.summary.safe_to_publish);

    // Inline mode on a fork pull request: planned, never sent.
    input.mode = CommentMode::Inline;
    input.permission.head_repo = Some("fork/r".to_string());
    let fork = build_comment_publish_plan_report(input);
    assert_eq!(fork.operations[0].operation, "resolve");
    assert!(!fork.operations[0].safe_to_publish);
    assert!(!fork.summary.safe_to_publish);
}

#[test]
fn a_marked_comment_whose_gap_is_listed_again_but_not_posted_is_flagged_not_kept() {
    // The comment says "No longer reported"; the summary lists the gap
    // again. It cannot be restored inline this run, so the plan shows it as
    // stale for review instead of keeping it as current.
    let guidance = scoped(
        r#"{"comments":[],"summary_only":[{"id":"s","dedupe_key":"ripr:gone:src/lib.rs:16","placement":null}],"suppressed":[]}"#,
    );
    let report = plan_for_guidance(&guidance, Some(&existing_fixed_gap(true)));
    assert_eq!(
        planned(&report),
        [("delete", "ripr:gone:src/lib.rs:16", Some(42))]
    );
    assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
}

#[test]
fn a_returning_gap_under_a_new_key_on_the_same_line_restores_the_marked_comment() {
    let guidance = scoped(
        r#"{"comments":[
            {"id":"back","gap_state":"actionable","dedupe_key":"ripr:other:src/lib.rs:16","missing_discriminator":"200","placement":{"path":"src/lib.rs","line":16}}
        ],"summary_only":[],"suppressed":[]}"#,
    );
    let report = plan_for_guidance(&guidance, Some(&existing_fixed_gap(true)));
    assert_eq!(
        planned(&report),
        [("update", "ripr:other:src/lib.rs:16", Some(42))]
    );
}

#[test]
fn markup_in_an_earlier_gap_title_stays_literal_in_the_no_longer_reported_line() {
    let existing = serde_json::json!({"comments":[{
        "comment_id": 42, "dedupe_key": "ripr:gone:src/lib.rs:16", "path": "src/lib.rs",
        "line": 16, "side": "RIGHT", "outdated": false,
        "body": "### ripr gap: a ** b [x](https://example.invalid) @team <b>\n\nRepair:\nr"
    }]})
    .to_string();
    let report = plan_for_guidance(&scoped(NOTHING_REPORTED), Some(&existing));
    let body = report.operations[0].body.clone().unwrap_or_default();
    assert!(body.starts_with("~~**ripr: "), "{body}");
    assert!(body.ends_with("**~~ No longer reported."), "{body}");
    let title = &body["~~**ripr: ".len()..body.len() - "**~~ No longer reported.".len()];
    assert!(!title.contains("**"), "{title}");
    assert!(!title.contains("[x](https"), "{title}");
    assert!(!title.contains("<b>"), "{title}");
    assert!(!title.contains(" @team"), "{title}");
}

#[test]
fn a_comment_without_a_readable_card_gets_the_generic_no_longer_reported_line() {
    let existing = r#"{"comments":[{"comment_id":42,"dedupe_key":"ripr:gone:src/lib.rs:16","path":"src/lib.rs","line":16,"side":"RIGHT","body":"__ripr_legacy_presentation__","outdated":false}]}"#;
    let report = plan_for_guidance(&scoped(NOTHING_REPORTED), Some(existing));
    assert_eq!(
        report.operations[0].body.as_deref(),
        Some("~~**ripr gap**~~ No longer reported.")
    );
}

#[test]
fn a_comment_matched_by_key_is_never_taken_over_by_another_on_its_line() {
    // Two recommendations share line 5. The second still has its posted
    // comment (same key); the first is new and must be created rather than
    // take that comment over, even though it is planned first.
    let guidance = r#"{"comments":[
            {"id":"first","gap_state":"actionable","dedupe_key":"ripr:first:src/a.rs:5","missing_discriminator":"90","placement":{"path":"src/a.rs","line":5}},
            {"id":"second","gap_state":"actionable","dedupe_key":"ripr:second:src/a.rs:5","missing_discriminator":"91","placement":{"path":"src/a.rs","line":5}}
        ],"summary_only":[],"suppressed":[]}"#;
    let existing = r#"{"comments":[{"comment_id":42,"dedupe_key":"ripr:second:src/a.rs:5","path":"src/a.rs","line":5,"side":"RIGHT","outdated":false}]}"#;
    let report = plan_for_guidance(guidance, Some(existing));
    let operations = planned(&report);
    assert_eq!(operations[0], ("create", "ripr:first:src/a.rs:5", None));
    assert_eq!(operations[1].1, "ripr:second:src/a.rs:5");
    assert_eq!(operations[1].2, Some(42));
    assert_eq!(operations.len(), 2);
}

#[test]
fn a_fork_plan_says_there_is_nothing_to_configure() {
    // A fork's token cannot write whatever the base repository sets, so the
    // plan must not tell its reader to configure write permissions.
    let guidance = r#"{"comments":[
            {"id":"a","gap_state":"actionable","dedupe_key":"ripr:a:src/a.rs:5","missing_discriminator":"90","placement":{"path":"src/a.rs","line":5}}
        ],"summary_only":[],"suppressed":[]}"#;
    let mut input = CommentPublishPlanInput {
        root: ".".to_string(),
        generated_at: "2026-05-10T12:00:00Z".to_string(),
        mode: CommentMode::Inline,
        max_inline_comments: 3,
        pr_guidance_path: Some("comments.json".to_string()),
        pr_guidance_json: Some(Ok(guidance.to_string())),
        existing_comments_path: None,
        existing_comments_json: None,
        permission: CommentPermissionContext {
            pull_request: Some(7),
            event_name: Some("pull_request".to_string()),
            head_repo: Some("someone/fork".to_string()),
            base_repo: Some("o/r".to_string()),
            token_available: true,
            write_permission: true,
        },
    };
    let markdown =
        render_comment_publish_plan_markdown(&build_comment_publish_plan_report(input.clone()));
    assert!(
        markdown.contains("- nothing to configure: a pull request from a fork"),
        "{markdown}"
    );
    assert!(!markdown.contains("configure safe"), "{markdown}");
    assert!(!markdown.contains("pull-requests: write"), "{markdown}");

    // The same plan without a usable token names the permission instead.
    input.permission.head_repo = Some("o/r".to_string());
    input.permission.write_permission = false;
    let markdown = render_comment_publish_plan_markdown(&build_comment_publish_plan_report(input));
    assert!(markdown.contains("`pull-requests: write`"), "{markdown}");
    assert!(!markdown.contains("nothing to configure"), "{markdown}");
}

#[test]
fn inline_comment_publish_plan_blocks_missing_dedupe_and_placement() -> Result<(), String> {
    let report = build_comment_publish_plan_report(CommentPublishPlanInput {
        root: ".".to_string(),
        generated_at: "2026-05-10T12:00:00Z".to_string(),
        mode: CommentMode::Plan,
        max_inline_comments: 3,
        pr_guidance_path: Some("comments.json".to_string()),
        pr_guidance_json: Some(Ok(
            r#"{"comments":[{"gap_state":"actionable","id":"missing-dedupe","placement":{"path":"src/lib.rs","line":1}},{"gap_state":"actionable","id":"missing-placement","dedupe_key":"ripr:x"}],"summary_only":[],"suppressed":[]}"#
                .to_string(),
        )),
        existing_comments_path: None,
        existing_comments_json: None,
        permission: CommentPermissionContext::default(),
    });

    assert_eq!(report.summary.blocked, 2);
    assert!(
        report
            .blocked
            .iter()
            .any(|item| item.blocked_reason == "missing_dedupe_key")
    );
    assert!(
        report
            .blocked
            .iter()
            .any(|item| item.blocked_reason == "missing_changed_line_placement")
    );
    Ok(())
}

#[test]
fn inline_comment_publish_plan_allows_same_repo_inline_when_context_is_safe() -> Result<(), String>
{
    let report = build_comment_publish_plan_report(CommentPublishPlanInput {
        root: ".".to_string(),
        generated_at: "2026-05-10T12:00:00Z".to_string(),
        mode: CommentMode::Inline,
        max_inline_comments: 3,
        pr_guidance_path: Some("comments.json".to_string()),
        pr_guidance_json: Some(Ok(
            r#"{"comments":[{"gap_state":"actionable","id":"c","dedupe_key":"ripr:c","placement":{"path":"src/lib.rs","line":1,"side":"RIGHT","mode":"exact_seam_line"},"reason":"safe"}],"summary_only":[],"suppressed":[]}"#
                .to_string(),
        )),
        existing_comments_path: None,
        existing_comments_json: None,
        permission: CommentPermissionContext {
            pull_request: Some(1),
            event_name: Some("pull_request".to_string()),
            head_repo: Some("EffortlessMetrics/ripr".to_string()),
            base_repo: Some("EffortlessMetrics/ripr".to_string()),
            token_available: true,
            write_permission: true,
        },
    });

    assert_eq!(report.summary.publishable, 1);
    assert_eq!(report.summary.blocked, 0);
    assert!(report.summary.safe_to_publish);
    assert!(report.operations[0].safe_to_publish);
    Ok(())
}

/// #11146: the empty-string arm names the empty value and the way to
/// publish nothing, apart from the unknown-value arm.
#[test]
fn comment_mode_parse_names_an_empty_value_apart_from_an_unknown_one() {
    let empty = CommentMode::parse("").err().unwrap_or_default();
    assert!(empty.contains("is empty"), "{empty}");
    assert!(empty.contains("pass `off`"), "{empty}");
    assert!(!empty.contains("unknown"), "{empty}");
    let unknown = CommentMode::parse("post").err().unwrap_or_default();
    assert!(
        unknown.contains("unknown pr-comments plan mode"),
        "{unknown}"
    );
    assert!(!unknown.contains("is empty"), "{unknown}");
    assert_eq!(
        CommentMode::parse("inlin").err().unwrap_or_default(),
        "unknown pr-comments plan mode \"inlin\". Did you mean `inline`? Accepted: off, plan, inline."
    );
}

#[test]
fn inline_comment_publish_plan_covers_disabled_mode_and_default_timestamp() -> Result<(), String> {
    assert_eq!(CommentMode::parse("off")?, CommentMode::Off);

    let report = build_comment_publish_plan_report(CommentPublishPlanInput {
        root: ".".to_string(),
        generated_at: "   ".to_string(),
        mode: CommentMode::Off,
        max_inline_comments: 3,
        pr_guidance_path: None,
        pr_guidance_json: None,
        existing_comments_path: None,
        existing_comments_json: None,
        permission: CommentPermissionContext::default(),
    });

    assert_eq!(report.generated_at, DEFAULT_GENERATED_AT);
    assert_eq!(report.summary.skipped, 1);
    assert_eq!(report.skipped[0].skip_reason, "mode_off");
    let rendered = render_comment_publish_plan_markdown(&report);
    assert!(rendered.contains("Mode: off"));
    Ok(())
}

#[test]
fn inline_comment_publish_plan_reports_missing_and_malformed_inputs() -> Result<(), String> {
    let missing_loaded_guidance = build_comment_publish_plan_report(CommentPublishPlanInput {
        root: ".".to_string(),
        generated_at: "2026-05-10T12:00:00Z".to_string(),
        mode: CommentMode::Plan,
        max_inline_comments: 3,
        pr_guidance_path: Some("comments.json".to_string()),
        pr_guidance_json: None,
        existing_comments_path: None,
        existing_comments_json: None,
        permission: CommentPermissionContext::default(),
    });
    assert_eq!(
        missing_loaded_guidance.blocked[0].blocked_reason,
        "missing_pr_guidance"
    );

    let unreadable_guidance = build_comment_publish_plan_report(CommentPublishPlanInput {
        root: ".".to_string(),
        generated_at: "2026-05-10T12:00:00Z".to_string(),
        mode: CommentMode::Plan,
        max_inline_comments: 3,
        pr_guidance_path: Some("comments.json".to_string()),
        pr_guidance_json: Some(Err("permission denied".to_string())),
        existing_comments_path: None,
        existing_comments_json: None,
        permission: CommentPermissionContext::default(),
    });
    assert_eq!(
        unreadable_guidance.blocked[0].blocked_reason,
        "missing_pr_guidance"
    );

    let malformed_guidance = build_comment_publish_plan_report(CommentPublishPlanInput {
        root: ".".to_string(),
        generated_at: "2026-05-10T12:00:00Z".to_string(),
        mode: CommentMode::Plan,
        max_inline_comments: 3,
        pr_guidance_path: Some("comments.json".to_string()),
        pr_guidance_json: Some(Ok("{".to_string())),
        existing_comments_path: None,
        existing_comments_json: None,
        permission: CommentPermissionContext::default(),
    });
    assert_eq!(
        malformed_guidance.blocked[0].blocked_reason,
        "malformed_pr_guidance"
    );

    let valid_guidance = r#"{"comments":[],"summary_only":[],"suppressed":[]}"#.to_string();
    let existing_unloaded = build_comment_publish_plan_report(CommentPublishPlanInput {
        root: ".".to_string(),
        generated_at: "2026-05-10T12:00:00Z".to_string(),
        mode: CommentMode::Plan,
        max_inline_comments: 3,
        pr_guidance_path: Some("comments.json".to_string()),
        pr_guidance_json: Some(Ok(valid_guidance.clone())),
        existing_comments_path: Some("existing.json".to_string()),
        existing_comments_json: None,
        permission: CommentPermissionContext::default(),
    });
    assert_eq!(
        existing_unloaded.warnings[0].kind,
        "existing_comments_unavailable"
    );

    let existing_unreadable = build_comment_publish_plan_report(CommentPublishPlanInput {
        root: ".".to_string(),
        generated_at: "2026-05-10T12:00:00Z".to_string(),
        mode: CommentMode::Plan,
        max_inline_comments: 3,
        pr_guidance_path: Some("comments.json".to_string()),
        pr_guidance_json: Some(Ok(valid_guidance.clone())),
        existing_comments_path: Some("existing.json".to_string()),
        existing_comments_json: Some(Err("missing".to_string())),
        permission: CommentPermissionContext::default(),
    });
    assert_eq!(
        existing_unreadable.warnings[0].kind,
        "existing_comments_unavailable"
    );

    let existing_malformed = build_comment_publish_plan_report(CommentPublishPlanInput {
        root: ".".to_string(),
        generated_at: "2026-05-10T12:00:00Z".to_string(),
        mode: CommentMode::Plan,
        max_inline_comments: 3,
        pr_guidance_path: Some("comments.json".to_string()),
        pr_guidance_json: Some(Ok(valid_guidance)),
        existing_comments_path: Some("existing.json".to_string()),
        existing_comments_json: Some(Ok("{".to_string())),
        permission: CommentPermissionContext::default(),
    });
    assert_eq!(
        existing_malformed.warnings[0].kind,
        "existing_comments_malformed"
    );
    Ok(())
}

#[test]
fn inline_comment_publish_plan_covers_inline_blockers_and_default_operation_fields()
-> Result<(), String> {
    let unsafe_inline = build_comment_publish_plan_report(CommentPublishPlanInput {
        root: ".".to_string(),
        generated_at: "2026-05-10T12:00:00Z".to_string(),
        mode: CommentMode::Inline,
        max_inline_comments: 3,
        pr_guidance_path: Some("comments.json".to_string()),
        pr_guidance_json: Some(Ok(
            r#"{"comments":[{"gap_state":"actionable","id":"one","dedupe_key":"ripr:one","placement":{"path":"src/lib.rs","line":1}},{"gap_state":"actionable","id":"two","dedupe_key":"ripr:two","placement":{"path":"src/lib.rs","line":2}}],"summary_only":[],"suppressed":[]}"#
                .to_string(),
        )),
        existing_comments_path: None,
        existing_comments_json: None,
        permission: CommentPermissionContext {
            pull_request: Some(7),
            event_name: Some("push".to_string()),
            head_repo: Some("fork/ripr".to_string()),
            base_repo: Some("EffortlessMetrics/ripr".to_string()),
            token_available: true,
            write_permission: false,
        },
    });
    let rendered = render_comment_publish_plan_markdown(&unsafe_inline);
    assert!(rendered.contains("unsafe_event: 2 items blocked"));
    assert!(
        unsafe_inline
            .blocked
            .iter()
            .any(|blocked| blocked.blocked_reason == "missing_write_permission")
    );
    assert!(
        unsafe_inline
            .blocked
            .iter()
            .any(|blocked| blocked.blocked_reason == "fork_untrusted")
    );

    let default_fields = build_comment_publish_plan_report(CommentPublishPlanInput {
        root: ".".to_string(),
        generated_at: "2026-05-10T12:00:00Z".to_string(),
        mode: CommentMode::Plan,
        max_inline_comments: 3,
        pr_guidance_path: Some("comments.json".to_string()),
        pr_guidance_json: Some(Ok(
            r#"{"comments":[{"gap_state":"actionable","dedupe_key":"ripr:default","placement":{"path":"src/lib.rs","line":4}}],"summary_only":[],"suppressed":[]}"#
                .to_string(),
        )),
        existing_comments_path: Some("existing.json".to_string()),
        existing_comments_json: Some(Ok(
            r#"{"comments":[{"dedupe_key":"ignored"},{"comment_id":9},{"comment_id":10,"dedupe_key":"ripr:default"}]}"#
                .to_string(),
        )),
        permission: CommentPermissionContext::default(),
    });
    assert_eq!(default_fields.operations[0].operation, "update");
    assert_eq!(default_fields.operations[0].source_id, "ripr:default");
    assert_eq!(default_fields.operations[0].placement.side, "RIGHT");
    assert_eq!(
        default_fields.operations[0].placement.mode,
        "exact_seam_line"
    );
    assert!(
        default_fields.operations[0]
            .body
            .as_deref()
            .unwrap_or_default()
            .contains("repair route missing")
    );
    assert!(
        default_fields.operations[0]
            .body
            .as_deref()
            .unwrap_or_default()
            .contains("Regenerate PR guidance from a gap ledger")
    );
    Ok(())
}

#[test]
fn inline_comment_publish_plan_helper_edges_remain_explicit() {
    let placement = PlanPlacement {
        path: "src/lib.rs".to_string(),
        line: 1,
        side: "RIGHT".to_string(),
        mode: "exact_seam_line".to_string(),
    };
    let exact = ExistingComment {
        comment_id: 1,
        dedupe_key: "ripr:exact".to_string(),
        placement: placement.clone(),
        body_hash: None,
        body: Some("body".to_string()),
        outdated: false,
        resolved: false,
    };
    assert!(existing_comment_matches_body(&exact, "body"));

    let outdated = ExistingComment {
        comment_id: 2,
        dedupe_key: "ripr:old".to_string(),
        placement: placement.clone(),
        body_hash: Some("sha256:same".to_string()),
        body: None,
        outdated: true,
        resolved: false,
    };
    assert!(!existing_comment_matches_body(&outdated, "body"));

    let missing_hash = ExistingComment {
        comment_id: 3,
        dedupe_key: "ripr:none".to_string(),
        placement,
        body_hash: None,
        body: None,
        outdated: false,
        resolved: false,
    };
    assert!(!existing_comment_matches_body(&missing_hash, "body"));
    assert_eq!(
        skipped_summary("suppressed", 2),
        "2 suppressed recommendations remain visible"
    );
    assert_eq!(
        skipped_summary("mode_off", 1),
        "inline comment planning is disabled"
    );
    assert_eq!(
        skipped_summary("other", 4),
        "4 recommendations were skipped"
    );
    assert_eq!(
        blocked_message_for_markdown("missing", &[]),
        "publishing is not safe"
    );
    let body = repair_card_body(
        "missing boundary assertion",
        Some("amount == threshold"),
        "A related test reaches this path.",
        Some("add boundary assertion"),
        "Add an exact assertion.",
        &[],
        NextStep::Verify("cargo xtask fixtures boundary_gap"),
    );
    assert_eq!(
        gap_title_from_comment_body(&body).as_deref(),
        Some("missing boundary assertion")
    );
    assert_eq!(
        changed_behavior_from_body(Some(&body)).as_deref(),
        Some("amount == threshold")
    );
    assert_eq!(
        repair_route_from_body(Some(&body)).as_deref(),
        Some("add boundary assertion")
    );
    assert_eq!(
        repair_from_body(Some(&body)).as_deref(),
        Some("Add an exact assertion.")
    );
    assert_eq!(
        verify_from_body(Some(&body)).as_deref(),
        Some("cargo xtask fixtures boundary_gap")
    );
    assert_eq!(lower_first(""), "");
}

#[derive(Clone, Debug)]
struct FixtureCase {
    id: String,
    expected_report: PathBuf,
    expected_markdown: PathBuf,
    mode: CommentMode,
    pr_guidance: Option<PathBuf>,
    existing_comments: Option<PathBuf>,
    pull_request: Option<u64>,
    event_name: Option<String>,
    head_repo: Option<String>,
    base_repo: Option<String>,
}

fn fixture_cases() -> Result<Vec<FixtureCase>, String> {
    let root = repo_root()?;
    let corpus_path =
        root.join("fixtures/boundary_gap/expected/pr-inline-comment-publisher/corpus.json");
    let corpus: Value = serde_json::from_str(&read_file(&corpus_path)?)
        .map_err(|err| format!("parse {}: {err}", corpus_path.display()))?;
    let cases = corpus["cases"]
        .as_array()
        .ok_or_else(|| "publisher corpus cases should be an array".to_string())?;
    cases
        .iter()
        .map(|case| {
            let id = string_field(case, "id")
                .ok_or_else(|| "publisher corpus case is missing id".to_string())?;
            let inputs = case
                .get("inputs")
                .ok_or_else(|| format!("{id} is missing inputs"))?;
            let mode = CommentMode::parse(
                string_field(inputs, "mode")
                    .ok_or_else(|| format!("{id} is missing mode"))?
                    .as_str(),
            )?;
            Ok(FixtureCase {
                id,
                expected_report: PathBuf::from(
                    string_field(case, "expected_report")
                        .ok_or_else(|| "case missing expected_report".to_string())?,
                ),
                expected_markdown: PathBuf::from(
                    string_field(case, "expected_markdown")
                        .ok_or_else(|| "case missing expected_markdown".to_string())?,
                ),
                mode,
                pr_guidance: string_field(inputs, "pr_guidance").map(PathBuf::from),
                existing_comments: string_field(inputs, "existing_comments").map(PathBuf::from),
                pull_request: inputs.get("pull_request").and_then(Value::as_u64),
                event_name: string_field(inputs, "event_name"),
                head_repo: string_field(inputs, "head_repo"),
                base_repo: string_field(inputs, "base_repo"),
            })
        })
        .collect()
}

fn input_for_case(case: &FixtureCase) -> Result<CommentPublishPlanInput, String> {
    let root = repo_root()?;
    Ok(CommentPublishPlanInput {
        root: ".".to_string(),
        generated_at: "2026-05-10T12:00:00Z".to_string(),
        mode: case.mode,
        max_inline_comments: DEFAULT_MAX_INLINE_COMMENTS,
        pr_guidance_path: case
            .pr_guidance
            .as_ref()
            .map(|path| display_path(path.as_path())),
        pr_guidance_json: case
            .pr_guidance
            .as_ref()
            .map(|path| read_file(&root.join(path))),
        existing_comments_path: case
            .existing_comments
            .as_ref()
            .map(|path| display_path(path.as_path())),
        existing_comments_json: case
            .existing_comments
            .as_ref()
            .map(|path| read_file(&root.join(path))),
        permission: CommentPermissionContext {
            pull_request: case.pull_request,
            event_name: case.event_name.clone(),
            head_repo: case.head_repo.clone(),
            base_repo: case.base_repo.clone(),
            token_available: false,
            write_permission: true,
        },
    })
}

#[test]
fn review_verify_is_atomic_at_the_published_body_budget() -> Result<(), String> {
    let case = fixture_cases()?
        .into_iter()
        .find(|case| case.id == "repair_card_copy")
        .ok_or("missing repair card fixture")?;
    let mut input = input_for_case(&case)?;
    let mut guidance: Value =
        serde_json::from_str(&input.pr_guidance_json.take().ok_or("missing guidance")??)
            .map_err(|err| err.to_string())?;
    let command = format!("(cd -- './{}' && npx vitest run)", "a".repeat(1_050));
    guidance["comments"][0]["repair_card"]["verify_command"] = serde_json::json!(command);
    let full = comment_body(&guidance["comments"][0]);
    let room = PUBLISHED_BODY_BYTE_CEILING - projected_published_body_bytes(&full, "");
    input.permission.token_available = true;
    for mode in [CommentMode::Plan, CommentMode::Inline] {
        input.mode = mode;
        for (key_len, fits) in [(room, true), (room + 1, false)] {
            guidance["comments"][0]["dedupe_key"] = serde_json::json!("k".repeat(key_len));
            input.pr_guidance_json = Some(Ok(guidance.to_string()));
            let report = build_comment_publish_plan_report(input.clone());
            let [operation] = report.operations.as_slice() else {
                return Err("expected one planned operation".into());
            };
            let body = operation.body.as_deref().ok_or("missing body")?;
            let markdown = render_comment_publish_plan_markdown(&report);
            assert_eq!(body.contains(&command), fits);
            assert_eq!(markdown.contains(&command), fits);
            assert_eq!(body.ends_with(VERIFY_IN_ARTIFACT), !fits);
            assert_eq!(markdown.contains(VERIFY_IN_ARTIFACT), !fits);
        }
    }
    Ok(())
}

#[test]
fn the_default_off_line_is_printed_only_outside_inline_mode() {
    // #17809: `Mode: inline` followed by "default: inline comments are
    // off" read as a contradiction on an all-skipped inline plan.
    let guidance = r#"{"comments":[
            {"id":"a","gap_state":"static_limitation","dedupe_key":"ripr:a","reason":"RIPR has no test to suggest here.","placement":{"path":"src/parse.rs","line":2}}
        ],"summary_only":[],"suppressed":[]}"#;
    let inline = plan_for_guidance(guidance, None);
    assert_eq!(inline.summary.publishable, 0);
    assert_eq!(inline.summary.skipped, 1);
    assert_eq!(inline.summary.blocked, 0);
    let markdown = render_comment_publish_plan_markdown(&inline);
    assert!(markdown.contains("Mode: inline\n"), "{markdown}");
    assert!(
        markdown.contains("- blocked: 0\n\nSkipped:\n"),
        "{markdown}"
    );
    assert!(
        !markdown.contains("default: inline comments are off"),
        "{markdown}"
    );

    let plan = CommentPublishPlanReport {
        mode: CommentMode::Plan,
        ..inline
    };
    let markdown = render_comment_publish_plan_markdown(&plan);
    assert!(markdown.contains("Mode: plan\n"), "{markdown}");
    assert!(
        markdown.contains("- blocked: 0\n- default: inline comments are off\n\nSkipped:\n"),
        "{markdown}"
    );
}

fn planned_body(item: Value) -> String {
    let guidance = serde_json::json!({
        "comments": [item], "summary_only": [], "suppressed": []
    });
    plan_for_guidance(&guidance.to_string(), None)
        .operations
        .first()
        .and_then(|operation| operation.body.clone())
        .unwrap_or_default()
}

fn seam_item(suggested_test: Value) -> Value {
    serde_json::json!({
        "id": "a", "gap_state": "actionable", "dedupe_key": "ripr:a:src/lib.rs:2",
        "kind": "predicate_boundary", "owner": "src/lib.rs::Cart::discount",
        "seam": {"file": "src/lib.rs", "line": 2, "expression": "total >= 200"},
        "placement": {"path": "src/lib.rs", "line": 2},
        "missing_discriminator": "200 (equality boundary)",
        "suggested_test": suggested_test,
        "llm_guidance": {"repair_command": "ripr agent repair --root . --seam-id a --phase before"}
    })
}

#[test]
fn a_seam_card_names_the_function_test_file_related_test_and_assertion() {
    // #20324: comments.json carried all four; the comment printed none.
    let body = planned_body(seam_item(serde_json::json!({
        "recommended_file": "tests/t.rs",
        "related_test": {"name": "discount_big", "file": "tests/t.rs", "line": 3},
        "assertion_shape": "assert_eq!(discount(/* total == 200 */), /* expected */)"
    })));
    assert!(
        body.contains(
            "\n\nTest to add:\n- Function: `Cart::discount`\n- Test file: `tests/t.rs`\n- Related test to follow: `discount_big` at `tests/t.rs:3`\n- Assertion shape: `assert_eq!(discount(/* total == 200 */), /* expected */)`\n\nStart the repair:\n"
        ),
        "{body}"
    );
    // The facts do not disturb the sections the plan summary reads back.
    assert_eq!(
        repair_from_body(Some(&body)).as_deref(),
        Some("Add one focused boundary assertion for `200 (equality boundary)`.")
    );
    assert!(start_repair_from_body(Some(&body)).is_some());
}

#[test]
fn a_seam_card_prints_only_the_test_facts_it_has() {
    // Control: a fact comments.json does not state is left out, not guessed.
    let body = planned_body(seam_item(serde_json::json!({
        "recommended_file": "not_applicable", "related_test": null, "assertion_shape": null
    })));
    assert!(
        body.contains("\n\nTest to add:\n- Function: `Cart::discount`\n\n"),
        "{body}"
    );
    let mut bare = seam_item(serde_json::json!({}));
    bare["owner"] = serde_json::json!(" ");
    let body = planned_body(bare);
    assert!(body.starts_with("### ripr gap: "), "{body}");
    assert!(!body.contains("Test to add"), "{body}");
}

#[test]
fn repository_text_in_the_test_facts_stays_one_literal_line_each() {
    let body = planned_body(seam_item(serde_json::json!({
        "recommended_file": "tests/@team`<b>.rs",
        "related_test": {"name": "a\n\n# b @me", "file": null, "line": null},
        "assertion_shape": format!("assert!({})", "x".repeat(5_000))
    })));
    assert!(
        body.contains("\n- Test file: ``tests/@team`<b>.rs``\n- Related test to follow: `a  # b @me`\n- Assertion shape: `assert!(xxx"),
        "{body}"
    );
    assert!(body.contains("[ripr elided "), "{}", body.len());
    assert!(body.len() < 3_000, "{}", body.len());
}

#[test]
fn a_gap_ledger_card_takes_its_test_file_from_the_repair_route() {
    let item = |route: Value| {
        serde_json::json!({
            "id": "g", "gap_state": "actionable", "dedupe_key": "g",
            "placement": {"path": "src/calc.py", "line": 2},
            "suggested_test": {
                "recommended_file": "test_discount",
                "related_test": {"name": "test_discount", "file": null, "line": null},
                "assertion_shape": "assert discount(100) == 90"
            },
            "repair_card": {
                "gap_kind": "MissingBoundaryAssertion",
                "repair": "assert discount(100) == 90",
                "repair_route": route, "verify_command": "pytest"
            }
        })
    };
    let body = planned_body(item(
        serde_json::json!({"target_file": "tests/test_calc.py"}),
    ));
    assert!(
        body.contains(
            "\n\nTest to add:\n- Test file: `tests/test_calc.py`\n- Related test to follow: `test_discount`\n\nVerify:"
        ),
        "{body}"
    );
    // `recommended_file` holds a test's name here, so it is never printed as
    // a file.
    let body = planned_body(item(serde_json::json!({})));
    assert!(!body.contains("Test file"), "{body}");
}
