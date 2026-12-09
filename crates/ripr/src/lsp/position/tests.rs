#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "lsp"))]
use super::*;

#[test]
fn character_width_utf16_ascii() {
    assert_eq!(character_width("hello", &PositionEncodingKind::UTF16), 5);
}

#[test]
fn character_width_utf16_bmp_counts_one() {
    // CJK characters are in the BMP (1 UTF-16 unit each).
    assert_eq!(character_width("日本語", &PositionEncodingKind::UTF16), 3);
}

#[test]
fn character_width_utf16_astral_plane_counts_two() {
    // Emoji outside the BMP: each is 2 UTF-16 code units.
    assert_eq!(character_width("🎉", &PositionEncodingKind::UTF16), 2);
    assert_eq!(character_width("🎉🎉", &PositionEncodingKind::UTF16), 4);
}

#[test]
fn character_width_utf8_counts_bytes() {
    // "é" is 2 bytes in UTF-8, 1 UTF-16 unit, 1 scalar value.
    assert_eq!(character_width("é", &PositionEncodingKind::UTF8), 2);
    assert_eq!(character_width("é", &PositionEncodingKind::UTF16), 1);
    assert_eq!(character_width("é", &PositionEncodingKind::UTF32), 1);
}

#[test]
fn character_width_astral_plane_per_encoding() {
    // "🎉" is 4 bytes (UTF-8), 2 code units (UTF-16), 1 scalar (UTF-32).
    assert_eq!(character_width("🎉", &PositionEncodingKind::UTF8), 4);
    assert_eq!(character_width("🎉", &PositionEncodingKind::UTF16), 2);
    assert_eq!(character_width("🎉", &PositionEncodingKind::UTF32), 1);
}

#[test]
fn character_width_cjk_and_accented_text() {
    // CJK are BMP scalars: 3 UTF-8 bytes, 1 UTF-16 unit, 1 scalar each.
    assert_eq!(character_width("日本語", &PositionEncodingKind::UTF8), 9);
    assert_eq!(character_width("日本語", &PositionEncodingKind::UTF16), 3);
    assert_eq!(character_width("日本語", &PositionEncodingKind::UTF32), 3);
    // "café": é is 2 UTF-8 bytes, 1 UTF-16 unit, 1 scalar.
    assert_eq!(character_width("café", &PositionEncodingKind::UTF8), 5);
    assert_eq!(character_width("café", &PositionEncodingKind::UTF16), 4);
    assert_eq!(character_width("café", &PositionEncodingKind::UTF32), 4);
}

#[test]
fn character_width_combining_sequence_counts_each_scalar() {
    // "e" + U+0301 (combining acute): two scalars. U+0301 is 2 UTF-8 bytes.
    let combining = "e\u{0301}";
    assert_eq!(character_width(combining, &PositionEncodingKind::UTF8), 3);
    assert_eq!(character_width(combining, &PositionEncodingKind::UTF16), 2);
    assert_eq!(character_width(combining, &PositionEncodingKind::UTF32), 2);
}

#[test]
fn character_width_tab_is_one_unit_in_every_encoding() {
    for encoding in [
        PositionEncodingKind::UTF8,
        PositionEncodingKind::UTF16,
        PositionEncodingKind::UTF32,
    ] {
        assert_eq!(character_width("\t", &encoding), 1);
    }
}

#[test]
fn origin_max_span_matches_position_cap() {
    assert_eq!(
        crate::analysis::diagnostic_origin::ORIGIN_MAX_SPAN_WIDTH,
        MAX_LINE_SPAN_WIDTH
    );
}

#[test]
fn character_width_empty_returns_one_in_every_encoding() {
    for encoding in [
        PositionEncodingKind::UTF8,
        PositionEncodingKind::UTF16,
        PositionEncodingKind::UTF32,
    ] {
        assert_eq!(character_width("", &encoding), 1);
    }
}

#[test]
fn expression_span_range_basic() {
    let range = expression_span_range(5, 10, "foo", &PositionEncodingKind::UTF16);
    assert_eq!(range.start.line, 5);
    assert_eq!(range.start.character, 9); // column 10 → 0-based 9
    assert_eq!(range.end.line, 5);
    assert_eq!(range.end.character, 12); // 9 + 3
}

#[test]
fn expression_span_range_uses_negotiated_encoding_width() {
    // A 2-byte UTF-8 character spans 2 in UTF-8 but 1 in UTF-16.
    let utf8 = expression_span_range(0, 1, "é", &PositionEncodingKind::UTF8);
    assert_eq!(utf8.end.character - utf8.start.character, 2);
    let utf16 = expression_span_range(0, 1, "é", &PositionEncodingKind::UTF16);
    assert_eq!(utf16.end.character - utf16.start.character, 1);
}

#[test]
fn expression_span_range_caps_at_max_width() {
    let long = "x".repeat(200);
    let range = expression_span_range(0, 1, &long, &PositionEncodingKind::UTF16);
    assert_eq!(
        range.end.character - range.start.character,
        MAX_LINE_SPAN_WIDTH
    );
}

#[test]
fn line_span_range_covers_zero_to_max() {
    let range = line_span_range(42);
    assert_eq!(range.start.line, 42);
    assert_eq!(range.start.character, 0);
    assert_eq!(range.end.line, 42);
    assert_eq!(range.end.character, MAX_LINE_SPAN_WIDTH);
}

#[test]
fn coarse_zero_width_origin_projects_its_stored_line_span() {
    // #5277: a coarse refusal record carries no expression geometry; the
    // projected range must still be enterable by the hover gate
    // (`start <= pos < end`), so an empty stored span projects the
    // stored line's full span instead of `start == end`.
    use crate::analysis::diagnostic_origin::{EncodedOrigin, EncodedSpan, OriginKind};
    let coarse = |line: u32| EncodedOrigin {
        line,
        utf8: EncodedSpan { start: 0, end: 0 },
        utf16: EncodedSpan { start: 0, end: 0 },
        utf32: EncodedSpan { start: 0, end: 0 },
        kind: OriginKind::CoarseZeroWidth,
    };
    for encoding in [
        PositionEncodingKind::UTF8,
        PositionEncodingKind::UTF16,
        PositionEncodingKind::UTF32,
    ] {
        let range = range_from_encoded_origin(&coarse(3), &encoding);
        assert_eq!(range.start.line, 3);
        assert_eq!(range.start.character, 0);
        assert_eq!(range.end.line, 3);
        assert_eq!(range.end.character, MAX_LINE_SPAN_WIDTH);
        assert_ne!(
            range.start, range.end,
            "a coarse finding must not publish an unreachable zero-width range"
        );
    }
    // The missing-input record also carries kind CoarseZeroWidth and an
    // empty span at line 0: the same line-span projection applies (the
    // published line is unchanged; it only gains a visible extent).
    let range = range_from_encoded_origin(&coarse(0), &PositionEncodingKind::UTF16);
    assert_eq!(range.end.character, MAX_LINE_SPAN_WIDTH);
}

#[test]
fn exact_origin_span_projects_verbatim_unchanged() {
    // Regression control for the coarse projection: an exact producer
    // origin keeps its stored endpoints byte-for-byte.
    use crate::analysis::diagnostic_origin::{EncodedOrigin, EncodedSpan, OriginKind};
    let origin = EncodedOrigin {
        line: 7,
        utf8: EncodedSpan { start: 4, end: 10 },
        utf16: EncodedSpan { start: 4, end: 10 },
        utf32: EncodedSpan { start: 4, end: 10 },
        kind: OriginKind::Exact,
    };
    let range = range_from_encoded_origin(&origin, &PositionEncodingKind::UTF16);
    assert_eq!(range.start.line, 7);
    assert_eq!(range.start.character, 4);
    assert_eq!(range.end.line, 7);
    assert_eq!(range.end.character, 10);
}

#[test]
fn encoding_unit_offset_empty_prefix_is_zero() {
    for encoding in [
        PositionEncodingKind::UTF8,
        PositionEncodingKind::UTF16,
        PositionEncodingKind::UTF32,
    ] {
        assert_eq!(encoding_unit_offset("", &encoding), 0);
    }
}

#[test]
fn saved_line_locates_verbatim_expression_after_indent() {
    let line = "    total >= limit";
    let range = expression_span_range_on_saved_line(
        1,
        1,
        "total >= limit",
        &PositionEncodingKind::UTF16,
        Some(line),
    );
    assert_eq!(range.start.character, 4);
    assert_eq!(range.end.character, 18);
}

#[test]
fn saved_line_measures_unicode_prefix_per_encoding() {
    let line = "\tlet s = \"日本語🎉\"; let _ = s; return x >= 5;";
    let utf16 = expression_span_range_on_saved_line(
        0,
        1,
        "x >= 5",
        &PositionEncodingKind::UTF16,
        Some(line),
    );
    assert_eq!((utf16.start.character, utf16.end.character), (36, 42));
    let utf8 = expression_span_range_on_saved_line(
        0,
        1,
        "x >= 5",
        &PositionEncodingKind::UTF8,
        Some(line),
    );
    assert_eq!((utf8.start.character, utf8.end.character), (44, 50));
    let utf32 = expression_span_range_on_saved_line(
        0,
        1,
        "x >= 5",
        &PositionEncodingKind::UTF32,
        Some(line),
    );
    assert_eq!((utf32.start.character, utf32.end.character), (35, 41));
}

#[test]
fn saved_line_falls_back_to_first_non_whitespace_when_expression_absent() {
    let range = expression_span_range_on_saved_line(
        0,
        1,
        "x >= 5",
        &PositionEncodingKind::UTF16,
        Some("\t    return true;"),
    );
    assert_eq!(range.start.character, 5);
    assert_eq!(range.end.character, 11);
}

#[test]
fn saved_line_empty_expression_starts_at_first_non_whitespace() {
    let range =
        expression_span_range_on_saved_line(0, 3, "", &PositionEncodingKind::UTF16, Some("  body"));
    assert_eq!(range.start.character, 2);
    assert_eq!(range.end.character, 3);
}

#[test]
fn missing_saved_line_keeps_analyzer_column() {
    let range =
        expression_span_range_on_saved_line(0, 5, "total", &PositionEncodingKind::UTF16, None);
    assert_eq!(range.start.character, 4);
    assert_eq!(range.end.character, 9);
}

#[test]
fn saved_line_uses_first_verbatim_occurrence() {
    let range = expression_span_range_on_saved_line(
        0,
        1,
        "x >= 5",
        &PositionEncodingKind::UTF16,
        Some("    x >= 5; let _ = x >= 5;"),
    );
    assert_eq!(range.start.character, 4);
    assert_eq!(range.end.character, 10);
}

#[test]
fn saved_line_expression_at_column_zero_stays_at_zero() {
    let range = expression_span_range_on_saved_line(
        0,
        1,
        "x >= 5",
        &PositionEncodingKind::UTF16,
        Some("x >= 5;"),
    );
    assert_eq!(range.start.character, 0);
    assert_eq!(range.end.character, 6);
}

#[test]
fn saved_line_keeps_indent_when_expression_includes_it() {
    let line = "    return remote_total(client, include_tax=True)";
    let range =
        expression_span_range_on_saved_line(0, 1, line, &PositionEncodingKind::UTF16, Some(line));
    assert_eq!(range.start.character, 0);
    assert_eq!(range.end.character, line.len() as u32);
}

#[test]
fn saved_line_combining_prefix_counts_each_scalar() {
    // "e" + combining acute is two UTF-16 units before `x`.
    let line = "  e\u{0301} x";
    let range =
        expression_span_range_on_saved_line(0, 1, "x", &PositionEncodingKind::UTF16, Some(line));
    assert_eq!(range.start.character, 5);
    let utf8 =
        expression_span_range_on_saved_line(0, 1, "x", &PositionEncodingKind::UTF8, Some(line));
    assert_eq!(utf8.start.character, 6);
}

#[test]
fn saved_line_whitespace_only_starts_at_line_end() {
    let range = expression_span_range_on_saved_line(
        0,
        1,
        "x >= 5",
        &PositionEncodingKind::UTF16,
        Some("\t  "),
    );
    assert_eq!(range.start.character, 3);
    assert_eq!(range.end.character, 9);
}
