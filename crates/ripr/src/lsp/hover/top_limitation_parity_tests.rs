#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;
use crate::domain::{ProbeFamily, StaticLimitKind};
use crate::mcp::gaps::{GapItem, test_finding};
use tower_lsp_server::ls_types::{Position, Range};

fn hover_text(finding: &Finding) -> String {
    let diagnostic = Diagnostic {
        range: Range {
            start: Position {
                line: 0,
                character: 0,
            },
            end: Position {
                line: 0,
                character: 1,
            },
        },
        source: Some("ripr".to_string()),
        message: "limited".to_string(),
        ..Diagnostic::default()
    };
    match finding_hover_response(finding, &diagnostic).contents {
        HoverContents::Markup(markup) => markup.value,
        HoverContents::Scalar(_) | HoverContents::Array(_) => String::new(),
    }
}

fn limitation_field(finding: &Finding, field: &str) -> Result<String, String> {
    let item = GapItem::from_finding(finding, Path::new("."))?;
    let document = item.limitation_document("snap");
    document
        .pointer(&format!("/limitation/{field}"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("limitation document has no {field}: {document}"))
}

#[test]
fn one_limitation_reads_the_same_on_mcp_hover_and_cli() -> Result<(), String> {
    // `RustAssertionContextUnresolved` on a match arm is the one kind whose
    // wording depends on the probe family, so it catches a surface that
    // describes the kind without the family.
    for (family, kind) in [
        (
            ProbeFamily::MatchArm,
            StaticLimitKind::RustAssertionContextUnresolved,
        ),
        (
            ProbeFamily::Predicate,
            StaticLimitKind::RustAssertionContextUnresolved,
        ),
        (ProbeFamily::Predicate, StaticLimitKind::UnsupportedSyntax),
        (ProbeFamily::Predicate, StaticLimitKind::GoInterfaceDispatch),
    ] {
        let mut finding = test_finding()?;
        finding.probe.family = family.clone();
        finding.static_limit_kind = Some(kind);

        let mcp_kind = limitation_field(&finding, "kind")?;
        let mcp_reason = limitation_field(&finding, "reason")?;
        let mcp_recovery = limitation_field(&finding, "recovery")?;
        let mcp_stage = limitation_field(&finding, "stage")?;
        assert_eq!(mcp_stage, "producer_static_limit");
        assert_eq!(mcp_kind, kind.as_str());

        let hover = hover_text(&finding);
        let hover_line = format!("Static limit: {mcp_kind} \u{2014} {mcp_reason}");
        assert!(
            hover.contains(&hover_line),
            "hover must carry the MCP kind and reason for {family:?}/{kind:?}\nexpected line: {hover_line}\nhover:\n{hover}"
        );

        let cli = crate::output::human::render_finding(&finding);
        let cli_line = format!("  {mcp_kind} \u{2014} {mcp_reason}\n");
        assert!(
            cli.contains(&cli_line),
            "CLI must carry the MCP kind and reason for {family:?}/{kind:?}\nexpected: {cli_line}\ncli:\n{cli}"
        );
        assert!(
            cli.contains(&format!("  Next: {mcp_recovery}\n")),
            "CLI next step must equal the MCP recovery for {family:?}/{kind:?}\n{cli}"
        );
    }
    Ok(())
}

#[test]
fn python_route_specific_static_limit_matches_on_mcp_and_cli() -> Result<(), String> {
    let mut finding = test_finding()?;
    finding.language = Some(crate::domain::LanguageId::Python);
    finding.static_limit_kind = Some(StaticLimitKind::UnsupportedSyntax);
    finding.missing = vec![format!(
        "{} {}",
        crate::domain::PYTHON_CASE_ID_LIMIT.0,
        crate::domain::PYTHON_CASE_ID_LIMIT.1
    )];
    let mcp_reason = limitation_field(&finding, "reason")?;
    let mcp_recovery = limitation_field(&finding, "recovery")?;
    assert_eq!(mcp_reason, crate::domain::PYTHON_CASE_ID_LIMIT.0);
    assert_eq!(mcp_recovery, crate::domain::PYTHON_CASE_ID_LIMIT.1);
    let cli = crate::output::human::render_finding(&finding);
    assert!(cli.contains(&format!("  Next: {mcp_recovery}\n")), "{cli}");
    Ok(())
}

/// #15335: hover names the old-file line of a finding on removed code,
/// because the diagnostic sits at a current-file position that every
/// line of one removed run shares.
#[test]
fn hover_names_the_old_line_of_a_finding_on_removed_code() -> Result<(), String> {
    let mut finding = test_finding()?;
    finding.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    let without = hover_text(&finding);
    assert!(
        without.contains(
            "**Source:** base_deleted \u{2014} base-side evidence, not a candidate edit target\n"
        ),
        "{without}"
    );
    assert!(!without.contains("old line"), "{without}");

    finding.base_line = Some(15);
    let with = hover_text(&finding);
    assert!(
        with.contains(
            "**Source:** base_deleted \u{2014} base-side evidence, not a candidate edit target (old line 15)\n"
        ),
        "{with}"
    );

    // #18014: a renamed file names the old path with the old line, here and
    // in the list of the other removed code at the position.
    finding.base_file = Some("src/__old__.rs".into());
    let renamed = hover_text(&finding);
    assert!(
        renamed.contains("not a candidate edit target (old line 15 of `src/__old__.rs`)\n"),
        "{renamed}"
    );
    let list = super::other_removed_code_note(&[&finding]).unwrap_or_default();
    assert!(
        list.contains("\n- old line 15 of `src/__old__.rs`: "),
        "{list}"
    );
    Ok(())
}

#[test]
fn a_base_side_finding_is_never_offered_as_a_repair_route_on_any_surface() -> Result<(), String> {
    // #11821: a finding whose source is not a candidate edit target
    // (`base_deleted`) must not become a stronger route on any surface.
    let mut finding = test_finding()?;
    finding.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;

    let item = GapItem::from_finding(&finding, Path::new("."))?;
    let document = item.limitation_document("snap");
    let kind = document
        .pointer("/limitation/kind")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("no limitation kind: {document}"))?;
    assert_eq!(kind, "not_candidate_actionable");
    assert_ne!(
        document
            .pointer("/limitation/stage")
            .and_then(Value::as_str),
        Some("none"),
        "a base-side item must carry a limitation on MCP"
    );

    let cli = crate::output::human::render_finding(&finding);
    assert!(
        cli.contains("base_deleted \u{2014} base-side evidence, not a candidate edit target"),
        "the CLI must say the source is not a candidate edit target:\n{cli}"
    );

    let hover = hover_text(&finding);
    assert!(
        hover.contains("so ripr offers no repair step"),
        "hover must not offer a repair instruction for a base-side item:\n{hover}"
    );
    assert!(
        !hover.contains("ripr repair"),
        "hover must not offer a repair command for a base-side item:\n{hover}"
    );
    Ok(())
}

#[test]
fn a_limited_finding_never_reads_as_repair_ready_on_any_surface() -> Result<(), String> {
    let mut finding = test_finding()?;
    finding.static_limit_kind = Some(StaticLimitKind::UnsupportedSyntax);
    let item = GapItem::from_finding(&finding, Path::new("."))?;
    assert_ne!(
        item.limitation_document("snap")
            .pointer("/limitation/kind")
            .and_then(Value::as_str),
        Some("no_limitation_established"),
        "a producer static limit must outrank the absence of a limitation"
    );
    let hover = hover_text(&finding);
    assert!(
        hover.contains("Static limit: unsupported_syntax"),
        "hover must disclose the same limit the MCP result names:\n{hover}"
    );
    Ok(())
}

/// A ledger-derived limitation item (no repair route, analyzer limitation)
/// reaches the editor through two stored-field readers: hover and the
/// code-action note. They must name the same kind and detail, and neither
/// may turn the limitation into a repair offer.
#[test]
fn a_ledger_limitation_reads_the_same_in_hover_and_the_code_action_note() {
    let data = serde_json::json!({
        "source": "gap_decision_ledger",
        "gap_state": "static_limitation",
        "repairability": "analyzer_limitation",
        "static_limit_kind": "rust_assertion_context_unresolved",
        "static_limit_detail": "The assertion macro could not be read.",
        "repair_route": Value::Null,
    });
    let diagnostic = Diagnostic {
        source: Some("ripr".to_string()),
        message: "limited".to_string(),
        data: Some(data.clone()),
        ..Diagnostic::default()
    };
    let hover = gap_diagnostic_hover_markdown(&diagnostic, &data);
    let note = crate::lsp::actions::static_limit_note(&data).unwrap_or_default();
    for surface in [&hover, &note] {
        assert!(
            surface.contains("Static limit: rust_assertion_context_unresolved"),
            "kind missing:\n{surface}"
        );
        assert!(
            surface.contains("The assertion macro could not be read."),
            "stored detail missing:\n{surface}"
        );
        assert!(
            !surface.contains("ripr repair"),
            "a limitation must not offer a repair command:\n{surface}"
        );
    }
    assert!(
        note.contains("Boundary: static evidence only; advisory action."),
        "the code-action note keeps its advisory boundary:\n{note}"
    );
}

/// #18014: removed code in the hover list renders through the shared
/// `output::markdown::code_span` owner, so a span is delimited by a backtick
/// run longer than any run in the text, padded when the text starts or ends
/// with a backtick; text without backticks keeps the single-backtick span.
#[test]
fn removed_code_span_cannot_be_ended_early_by_inner_backticks() {
    assert_eq!(code_span("log.push(total);"), "`log.push(total);`");
    assert_eq!(
        code_span("log.push(`total ${x}`);"),
        "``log.push(`total ${x}`);``"
    );
    assert_eq!(code_span("`a`"), "`` `a` ``");
    assert_eq!(code_span("a``b`c"), "```a``b`c```");
    assert_eq!(code_span("a\nb"), "`a b`");
    assert_eq!(code_span(" a "), "`  a  `");
    assert_eq!(code_span(""), "` `");
    assert_eq!(code_span("   "), "`   `");
}
