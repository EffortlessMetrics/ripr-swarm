//! The hover response bound (GAP-4): hover evidence is not part of the
//! diagnostic budget, so an oversized repair card or diagnostic payload must
//! be truncated with a visible disclosure rather than sent unbounded.

use super::{
    HOVER_TRUNCATION_DISCLOSURE, MAX_HOVER_SERIALIZED_BYTES, bound_hover_response,
    serialized_hover_bytes,
};
use tower_lsp_server::ls_types::{
    Hover, HoverContents, MarkupContent, MarkupKind, Position, Range,
};

fn markup_hover(value: String) -> Hover {
    Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value,
        }),
        range: Some(Range {
            start: Position {
                line: 1,
                character: 0,
            },
            end: Position {
                line: 1,
                character: 1,
            },
        }),
    }
}

#[test]
fn small_hover_is_returned_byte_identical() -> Result<(), String> {
    let hover = markup_hover("**ripr** weakly_exposed\n\nAdd the missing assertion.".to_string());
    let before = serialized_hover_bytes(&hover);
    let bounded = bound_hover_response(hover.clone(), MAX_HOVER_SERIALIZED_BYTES);
    assert_eq!(serialized_hover_bytes(&bounded), before);
    let HoverContents::Markup(markup) = &bounded.contents else {
        return Err("expected markup".to_string());
    };
    assert!(!markup.value.contains("truncated"));
    Ok(())
}

#[test]
fn oversized_hover_is_truncated_with_disclosure_and_fits_the_bound() -> Result<(), String> {
    // A pathological repair card: 200 KiB of markdown, including multi-byte
    // characters so truncation must respect UTF-8 boundaries.
    let mut value = String::new();
    while value.len() < 200 * 1024 {
        value.push_str("é evidence line — `src/lib.rs:12`\n");
    }
    let hover = markup_hover(value);
    assert!(serialized_hover_bytes(&hover) > MAX_HOVER_SERIALIZED_BYTES);
    let bounded = bound_hover_response(hover, MAX_HOVER_SERIALIZED_BYTES);
    let bytes = serialized_hover_bytes(&bounded);
    assert!(
        bytes <= MAX_HOVER_SERIALIZED_BYTES,
        "hover must fit the bound, got {bytes}"
    );
    let HoverContents::Markup(markup) = &bounded.contents else {
        return Err("expected markup".to_string());
    };
    assert!(
        markup.value.ends_with(HOVER_TRUNCATION_DISCLOSURE),
        "truncation must be disclosed: {:?}",
        &markup.value[markup.value.len().saturating_sub(120)..]
    );
    // The kept evidence is a genuine prefix of the original, not a reflow.
    assert!(markup.value.contains("evidence line"));
    Ok(())
}

#[test]
fn a_budget_too_small_for_any_detail_serves_the_minimal_marker() -> Result<(), String> {
    let hover = markup_hover("x".repeat(4096));
    let bounded = bound_hover_response(hover, 512);
    let bytes = serialized_hover_bytes(&bounded);
    assert!(
        bytes <= 512,
        "minimal marker must fit a small bound, got {bytes}"
    );
    let HoverContents::Markup(markup) = &bounded.contents else {
        return Err("expected markup".to_string());
    };
    assert!(markup.value.contains("truncated"));
    Ok(())
}

#[test]
fn an_impossibly_tiny_budget_serves_the_smallest_representable_hover() -> Result<(), String> {
    let hover = markup_hover("x".repeat(4096));
    let bounded = bound_hover_response(hover, 64);
    let bytes = serialized_hover_bytes(&bounded);
    assert!(bytes <= 64, "hover must fit the tiny bound, got {bytes}");
    Ok(())
}

#[test]
fn quoted_content_cannot_escape_the_bound_through_serialization_escaping() -> Result<(), String> {
    // Quotes and backslashes escape to two bytes each in JSON; the bound is on
    // serialized bytes, so the raw-text shortening must account for it.
    let hover = markup_hover("\"\\".repeat(20 * 1024));
    let bounded = bound_hover_response(hover, 4096);
    let bytes = serialized_hover_bytes(&bounded);
    assert!(bytes <= 4096, "escaped hover escaped the bound: {bytes}");
    Ok(())
}
