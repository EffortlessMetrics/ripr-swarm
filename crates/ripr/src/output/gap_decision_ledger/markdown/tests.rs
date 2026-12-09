#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::super::{
    GapAnchor, GapDecisionLedgerInput, GapDecisionLedgerSourceKind, GapRecord, GapRepairRoute,
    ProjectionEligibility, build_gap_decision_ledger_report,
};
use super::{render_gap_decision_ledger_markdown, render_record_markdown};
use pulldown_cmark::{Event, Parser};
use std::collections::BTreeMap;

/// Every code span and all plain text of `markdown` as a CommonMark
/// renderer shows them. Raw HTML anywhere is an error.
fn rendered(markdown: &str) -> Result<(Vec<String>, String), String> {
    let mut spans = Vec::new();
    let mut text = String::new();
    for event in Parser::new(markdown) {
        match event {
            Event::Code(code) => spans.push(code.to_string()),
            Event::Text(part) => text.push_str(&part),
            Event::Html(html) | Event::InlineHtml(html) => {
                return Err(format!("raw HTML reached the report: {html}"));
            }
            _ => {}
        }
    }
    Ok((spans, text))
}

#[test]
fn record_markdown_shows_commands_and_anchors_exactly() -> Result<(), String> {
    // A pipe, a backtick and a generic: the shapes the report used to
    // rewrite (`\|`, an apostrophe) so a copied command was not the
    // command in the ledger.
    let verify = "cargo test -p demo -- --exact 'a`b' | tee out.log";
    let inspect = "ripr explain --seam \"Vec<T>|x\"";
    let owner = "Stack<T>::push`1";
    let record = GapRecord {
        gap_id: "gap:`x`|y".to_string(),
        kind: "MissingBoundaryAssertion".to_string(),
        anchor: Some(GapAnchor {
            file: Some("app/@modal/__tests__/page.tsx".to_string()),
            line: Some(7),
            owner: Some(owner.to_string()),
            ..GapAnchor::default()
        }),
        repair_route: Some(GapRepairRoute {
            route_kind: "AddBoundaryAssertion".to_string(),
            inspection_command: Some(inspect.to_string()),
            ..GapRepairRoute::default()
        }),
        verification_commands: vec![verify.to_string()],
        projection_eligibility: BTreeMap::from([(
            "agent`packet".to_string(),
            ProjectionEligibility {
                eligible: true,
                ..ProjectionEligibility::default()
            },
        )]),
        ..GapRecord::default()
    };
    let mut out = String::new();
    render_record_markdown(&record, &mut out);
    let (spans, _) = rendered(&out)?;
    for expected in [
        "agent`packet",
        "gap:`x`|y",
        "app/@modal/__tests__/page.tsx",
        owner,
        inspect,
        verify,
    ] {
        assert!(
            spans.iter().any(|span| span == expected),
            "no code span reads back as {expected:?}: {spans:?}\n{out}"
        );
    }
    Ok(())
}

#[test]
fn ordinary_record_markdown_keeps_its_bytes() {
    let record = GapRecord {
        gap_id: "gap:plain".to_string(),
        kind: "MissingBoundaryAssertion".to_string(),
        scope: "repo_scoped".to_string(),
        anchor: Some(GapAnchor {
            file: Some("src/lib.rs".to_string()),
            line: Some(3),
            owner: Some("demo::run".to_string()),
            ..GapAnchor::default()
        }),
        verification_commands: vec!["cargo test -p demo".to_string()],
        projection_eligibility: ["agent_packet", "pr_comment"]
            .into_iter()
            .map(|name| {
                let eligibility = ProjectionEligibility {
                    eligible: true,
                    ..ProjectionEligibility::default()
                };
                (name.to_string(), eligibility)
            })
            .collect(),
        ..GapRecord::default()
    };
    let mut out = String::new();
    render_record_markdown(&record, &mut out);
    assert!(out.starts_with("### `gap:plain`\n\n"), "{out}");
    assert!(
        out.contains("- Anchor: `src/lib.rs`:3 owner `demo::run`\n"),
        "{out}"
    );
    assert!(
        out.contains("- Verify:\n  - `cargo test -p demo`\n"),
        "{out}"
    );
    assert!(
        out.contains("- Eligible projections: `agent_packet`, `pr_comment`\n"),
        "{out}"
    );
}

#[test]
fn ledger_warnings_cannot_open_html_or_notify() -> Result<(), String> {
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::Records,
        records_path: "records.json".to_string(),
        records_json: Err("could not read <b>records</b> for @reviewer".to_string()),
    });
    let markdown = render_gap_decision_ledger_markdown(&report);
    let (_, text) = rendered(&markdown)?;
    assert!(
        text.contains("could not read <b>records</b> for @\u{2060}reviewer"),
        "warning text is not shown literally:\n{markdown}"
    );
    assert!(!markdown.contains("@reviewer"), "live mention:\n{markdown}");
    Ok(())
}

#[test]
fn warning_with_backtick_in_link_destination_opens_no_html() -> Result<(), String> {
    // The parser reads `[x](a`b)` as a link, so its backtick is not part of
    // a code span and `<b>` must be escaped rather than left raw.
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: ".".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::Records,
        records_path: "records.json".to_string(),
        records_json: Err("gap [x](a`b) <b>bold</b> then `end` is invalid".to_string()),
    });
    let markdown = render_gap_decision_ledger_markdown(&report);
    let (spans, text) = rendered(&markdown)?;
    assert!(
        text.contains("<b>bold</b>"),
        "the tag is not shown literally: {text:?}\n{markdown}"
    );
    assert!(spans.iter().any(|span| span == "end"), "{spans:?}");
    Ok(())
}

#[test]
fn warning_with_backtick_in_link_destination_notifies_nobody() -> Result<(), String> {
    let warning = |message: &str| {
        let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
            root: ".".to_string(),
            generated_at: "test".to_string(),
            source_kind: GapDecisionLedgerSourceKind::Records,
            records_path: "records.json".to_string(),
            records_json: Err(message.to_string()),
        });
        rendered(&render_gap_decision_ledger_markdown(&report))
    };
    // No `<` here: the link alone used to take the first backtick and
    // leave the mention as live text.
    let (_, text) = warning("gap [x](a`b) @reviewer then `end` is invalid")?;
    assert!(!text.contains("@reviewer"), "live mention: {text:?}");
    assert!(text.contains("@\u{2060}reviewer"), "{text:?}");
    // Control: a real code span next to a link-free mention is untouched.
    let (spans, text) = warning("gap `id` is invalid for @reviewer")?;
    assert!(spans.iter().any(|span| span == "id"), "{spans:?}");
    assert!(!text.contains("@reviewer"), "live mention: {text:?}");
    Ok(())
}
