#![cfg(not(ripr_lib_test_skip = "analysis::diagnostic_origin"))]
use super::*;
use crate::analysis::rust_index::FileFacts;
use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, ExposureClass, Probe, ProbeFamily, ProbeId,
    RevealEvidence, RiprEvidence, SourceCurrentness, SourceLocation, StageEvidence, StageState,
};
use std::borrow::Cow;
use std::path::PathBuf;

const PREDICATE: &str = "montant_é > discount_threshold";

fn stage() -> StageEvidence {
    StageEvidence::new(StageState::Unknown, Confidence::Unknown, "origin test")
}

fn finding_on(
    id: &str,
    relative: &str,
    line: usize,
    expression: &str,
    currentness: SourceCurrentness,
) -> Finding {
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: id.to_string(),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId(id.to_string()),
            location: SourceLocation::new(PathBuf::from(relative), line, 1),
            owner: None,
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some(expression.to_string()),
            expression: expression.to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        },
        class: ExposureClass::NoStaticPath,
        ripr: RiprEvidence {
            reach: stage(),
            infect: stage(),
            propagate: stage(),
            reveal: RevealEvidence {
                observe: stage(),
                discriminate: stage(),
            },
        },
        confidence: 0.0,
        evidence: Vec::new(),
        missing: Vec::new(),
        flow_sinks: Vec::new(),
        activation: ActivationEvidence::default(),
        stop_reasons: Vec::new(),
        related_tests_matched_total: None,
        related_tests: Vec::new(),
        recommended_next_step: None,
        language: Some(crate::domain::LanguageId::Rust),
        language_status: None,
        owner_kind: None,
        static_limit_kind: None,
        changed_sink: None,
        observed_sink: None,
        oracle_alignment: None,
        alignment_reason: None,
        superseded_alignment_reason: None,
        source_currentness: currentness,
        base_line: None,
        base_file: None,
    }
}

fn facts_for(source: &str) -> FileFacts {
    FileFacts {
        path: PathBuf::from("src/lib.rs"),
        source: source.into(),
        ..FileFacts::default()
    }
}

fn index_with(source: &str) -> RustIndex {
    let mut index = RustIndex::default();
    index.insert_file_only(PathBuf::from("src/lib.rs"), facts_for(source));
    index
}

fn bytes_only(loaded: Vec<(PathBuf, Vec<u8>)>) -> Vec<(PathBuf, OriginSource)> {
    loaded
        .into_iter()
        .map(|(path, bytes)| (path, OriginSource::Bytes(bytes)))
        .collect()
}

#[test]
fn origin_sources_release_only_bytes_the_index_already_holds() -> Result<(), String> {
    let source = "fn a() { true }\n";
    let mut index = index_with(source);
    index.insert_file_only(PathBuf::from("src/stale.rs"), facts_for("fn old() {}\n"));
    let mut bom = b"\xEF\xBB\xBF".to_vec();
    bom.extend_from_slice(source.as_bytes());
    let loaded = origin_sources(
        vec![
            (PathBuf::from("src/lib.rs"), bom),
            (PathBuf::from("src/stale.rs"), b"fn new() {}\n".to_vec()),
            (PathBuf::from("src/unindexed.rs"), b"fn u() {}\n".to_vec()),
        ],
        &index,
    );
    let kinds: Vec<(&str, Option<&[u8]>)> = loaded
        .iter()
        .map(|(path, loaded)| {
            let bytes = match loaded {
                OriginSource::Indexed => None,
                OriginSource::Bytes(bytes) => Some(bytes.as_slice()),
            };
            (path.to_str().unwrap_or_default(), bytes)
        })
        .collect();
    assert_eq!(
        kinds,
        vec![
            ("src/lib.rs", None),
            ("src/stale.rs", Some(&b"fn new() {}\n"[..])),
            ("src/unindexed.rs", Some(&b"fn u() {}\n"[..])),
        ]
    );
    let wanted = BTreeSet::from([
        Path::new("src/lib.rs"),
        Path::new("src/stale.rs"),
        Path::new("src/unindexed.rs"),
    ]);
    let captured = captured_file_index(&loaded, &index, &wanted);
    let indexed = captured
        .get(Path::new("src/lib.rs"))
        .ok_or("indexed file must still be captured")?;
    let held = index
        .files()
        .get(Path::new("src/lib.rs"))
        .ok_or("indexed facts missing")?;
    match &indexed.source {
        Cow::Borrowed(text) => assert!(std::ptr::eq(*text, held.data().source.as_ref())),
        Cow::Owned(_) => return Err("indexed text must be borrowed from the index".into()),
    }
    assert!(indexed.facts_match);
    let stale = captured
        .get(Path::new("src/stale.rs"))
        .ok_or("stale file must be captured from its bytes")?;
    assert_eq!(stale.source.as_ref(), "fn new() {}\n");
    assert!(!stale.facts_match);
    let unindexed = captured
        .get(Path::new("src/unindexed.rs"))
        .ok_or("unindexed file must be captured from its bytes")?;
    assert!(!unindexed.facts_match);
    Ok(())
}

fn origins_for(
    finding: &Finding,
    source: &str,
    span: Option<ParserByteSpan>,
    facts_source: Option<&str>,
) -> RustDiagnosticOrigins {
    let mut index = RustIndex::default();
    if let Some(facts_source) = facts_source {
        index.insert_file_only(PathBuf::from("src/lib.rs"), facts_for(facts_source));
    } else {
        index = index_with(source);
    }
    let mut spans = BTreeMap::new();
    if let Some(span) = span {
        spans.insert(finding.id.clone(), span);
    }
    let loaded = origin_sources(
        vec![(PathBuf::from("src/lib.rs"), source.as_bytes().to_vec())],
        &index,
    );
    origins_for_rust_findings(
        std::slice::from_ref(finding),
        &OriginBuildContext {
            root: Path::new("/workspace"),
            loaded_files: &loaded,
            index: &index,
            parser_spans: &spans,
        },
    )
}

fn require_find(source: &str, needle: &str, label: &str) -> Result<usize, String> {
    source
        .find(needle)
        .ok_or_else(|| format!("{label} {needle:?} missing from {source:?}"))
}

fn require_second(source: &str, needle: &str) -> Result<(usize, usize), String> {
    let first = require_find(source, needle, "first")?;
    let rest = source
        .get(first.saturating_add(1)..)
        .ok_or_else(|| format!("slice after first {needle:?} is not a scalar boundary"))?;
    let second = rest
        .find(needle)
        .map(|offset| first.saturating_add(1).saturating_add(offset))
        .ok_or_else(|| format!("second {needle:?} missing from {source:?}"))?;
    Ok((first, second))
}

fn require_origin<'a>(
    origins: &'a RustDiagnosticOrigins,
    id: &str,
) -> Result<&'a EncodedOrigin, String> {
    origins
        .get(id)
        .ok_or_else(|| format!("missing origin {id}"))
}

fn covered<'a>(source: &'a str, origin: &EncodedOrigin) -> Result<&'a str, String> {
    let line = lsp_lines(source)
        .into_iter()
        .nth(origin.line as usize)
        .ok_or_else(|| format!("missing line {}", origin.line))?;
    let line_text = source
        .get(line.start..line.end)
        .ok_or_else(|| "line bytes are not a scalar slice".to_string())?;
    let start = origin.utf8.start as usize;
    let end = origin.utf8.end as usize;
    line_text
        .get(start..end)
        .ok_or_else(|| format!("covered {start}..{end} splits a scalar"))
}

fn current_finding(id: &str, line: usize, expression: &str) -> Finding {
    finding_on(
        id,
        "src/lib.rs",
        line,
        expression,
        SourceCurrentness::CandidateCurrent,
    )
}

#[test]
fn exact_origin_skips_indent_and_if_keyword() -> Result<(), String> {
    let source = "fn price() {\n    if montant_é > discount_threshold {\n        true\n    }\n}\n";
    let start = require_find(source, PREDICATE, "predicate")?;
    let finding = current_finding("probe:first", 2, PREDICATE);
    let origins = origins_for(
        &finding,
        source,
        Some(ParserByteSpan { start_byte: start }),
        None,
    );
    let origin = require_origin(&origins, "probe:first")?;
    assert_eq!(origin.kind, OriginKind::Exact);
    assert_eq!(origin.line, 1);
    assert_eq!(covered(source, origin)?, PREDICATE);
    assert_eq!(origin.utf16.start, 7);
    assert_eq!(
        origin.utf16.end,
        origin.utf16.start + encoding_width(PREDICATE, Encoding::Utf16)
    );
    assert_eq!(origin.utf32.start, 7);
    assert_eq!(origin.utf8.start, "    if ".len() as u32);
    Ok(())
}

#[test]
fn first_substring_on_the_line_is_not_the_producer_span() -> Result<(), String> {
    let source = concat!(
        "fn price() {\n",
        "    let _ = \"montant_é > discount_threshold\"; if montant_é > discount_threshold {\n",
        "        true\n",
        "    }\n",
        "}\n"
    );
    let (decoy, producer) = require_second(source, PREDICATE)?;
    if decoy >= producer {
        return Err(format!("decoy {decoy} is not before producer {producer}"));
    }
    let finding = current_finding("probe:second", 2, PREDICATE);
    let origins = origins_for(
        &finding,
        source,
        Some(ParserByteSpan {
            start_byte: producer,
        }),
        None,
    );
    let origin = require_origin(&origins, "probe:second")?;
    assert_eq!(origin.kind, OriginKind::Exact);
    assert_eq!(covered(source, origin)?, PREDICATE);
    let line = source
        .lines()
        .nth(1)
        .ok_or_else(|| "missing predicate line".to_string())?;
    let first_match = require_find(line, PREDICATE, "first match")?;
    assert_ne!(origin.utf8.start as usize, first_match);
    let newline = require_find(source, "\n", "newline")?;
    assert_eq!(origin.utf8.start as usize, producer - (newline + 1));
    Ok(())
}

#[test]
fn cached_facts_from_another_source_cannot_authorize_captured_input() -> Result<(), String> {
    let captured = "fn a() {\n    if montant_é > discount_threshold { true }\n}\n";
    let cached = "fn b() {\n    if montant_é > discount_threshold { true }\n}\n";
    if captured.len() != cached.len() {
        return Err("fixture lengths must match so the parser offset is valid in both".to_string());
    }
    let start = require_find(captured, PREDICATE, "captured predicate")?;
    let cached_start = require_find(cached, PREDICATE, "cached predicate")?;
    if start != cached_start {
        return Err(format!(
            "predicate offsets must coincide: captured {start} vs cached {cached_start}"
        ));
    }
    if captured == cached {
        return Err("fixtures must differ as whole files".to_string());
    }
    let finding = current_finding("probe:a", 2, PREDICATE);
    let origins = origins_for(
        &finding,
        captured,
        Some(ParserByteSpan { start_byte: start }),
        Some(cached),
    );
    let origin = require_origin(&origins, "probe:a")?;
    assert_eq!(origin.kind, OriginKind::CoarseZeroWidth);
    assert_eq!(origin.utf8.start, 0);
    assert_eq!(origin.utf8.end, 0);
    assert_eq!(origin.utf16.end, 0);
    assert_eq!(origin.utf32.end, 0);
    Ok(())
}

#[test]
fn candidate_current_without_parser_span_stays_coarse() -> Result<(), String> {
    let source = "fn price() {\n    if montant_é > discount_threshold { true }\n}\n";
    let finding = current_finding("probe:line", 2, PREDICATE);
    let origins = origins_for(&finding, source, None, None);
    let origin = require_origin(&origins, "probe:line")?;
    assert_eq!(origin.kind, OriginKind::CoarseZeroWidth);
    assert_eq!(origin.line, 1);
    assert_eq!(origin.utf8.start, 0);
    assert_eq!(origin.utf8.end, 0);
    Ok(())
}

#[test]
fn current_without_span_and_without_loaded_source_records_missing_input() -> Result<(), String> {
    let finding = current_finding("probe:missing", 2, PREDICATE);
    let origins = origins_for_rust_findings(
        std::slice::from_ref(&finding),
        &OriginBuildContext {
            root: Path::new("/workspace"),
            loaded_files: &[],
            index: &RustIndex::default(),
            parser_spans: &BTreeMap::new(),
        },
    );
    let origin = require_origin(&origins, "probe:missing")?;
    assert_eq!(origin, &missing_input_origin());
    Ok(())
}

#[test]
fn lexical_fallback_facts_refuse_precision() -> Result<(), String> {
    for (source, fallback_row) in [
        (
            "fn price() {\n    if montant_é > discount_threshold { true }\n}\n",
            1,
        ),
        (
            "fn price() {\r    let a = 1;\n    let b = 2;\r    if montant_é > discount_threshold { true }\r}\r",
            2,
        ),
    ] {
        let start = require_find(source, PREDICATE, "predicate")?;
        let finding = current_finding("probe:lex", 2, PREDICATE);
        let mut index = index_with(source);
        if let Some(facts) = index.file_data_mut(&PathBuf::from("src/lib.rs")) {
            facts.used_lexical_fallback = true;
        } else {
            return Err("facts missing".to_string());
        }
        let mut spans = BTreeMap::new();
        spans.insert(finding.id.clone(), ParserByteSpan { start_byte: start });
        let loaded = origin_sources(
            vec![(PathBuf::from("src/lib.rs"), source.as_bytes().to_vec())],
            &index,
        );
        let origins = origins_for_rust_findings(
            std::slice::from_ref(&finding),
            &OriginBuildContext {
                root: Path::new("/workspace"),
                loaded_files: &loaded,
                index: &index,
                parser_spans: &spans,
            },
        );
        let origin = require_origin(&origins, "probe:lex")?;
        assert_eq!(origin.kind, OriginKind::CoarseZeroWidth);
        assert_eq!(origin.line, fallback_row);
        assert_eq!(origin.utf8.end, origin.utf8.start);
        assert_eq!(origin.utf16.end, origin.utf16.start);
        assert_eq!(origin.utf32.end, origin.utf32.start);
    }
    Ok(())
}

#[test]
fn expression_not_at_parser_start_stays_coarse() -> Result<(), String> {
    let source = "fn price() {\n    if montant_é > discount_threshold { true }\n}\n";
    let start = require_find(source, "if ", "if keyword")?;
    let finding = current_finding("probe:mismatch", 2, PREDICATE);
    let origins = origins_for(
        &finding,
        source,
        Some(ParserByteSpan { start_byte: start }),
        None,
    );
    let origin = require_origin(&origins, "probe:mismatch")?;
    assert_eq!(origin.kind, OriginKind::CoarseZeroWidth);
    Ok(())
}

#[test]
fn empty_expression_stays_coarse() -> Result<(), String> {
    let source = "fn price() {\n    if montant_é > discount_threshold { true }\n}\n";
    let start = require_find(source, PREDICATE, "predicate")?;
    let finding = current_finding("probe:empty", 2, "");
    let origins = origins_for(
        &finding,
        source,
        Some(ParserByteSpan { start_byte: start }),
        None,
    );
    let origin = require_origin(&origins, "probe:empty")?;
    assert_eq!(origin.kind, OriginKind::CoarseZeroWidth);
    Ok(())
}

#[test]
fn location_line_mismatch_stays_coarse() -> Result<(), String> {
    let source = "fn price() {\n    if montant_é > discount_threshold { true }\n}\n";
    let start = require_find(source, PREDICATE, "predicate")?;
    let finding = current_finding("probe:line", 1, PREDICATE);
    let origins = origins_for(
        &finding,
        source,
        Some(ParserByteSpan { start_byte: start }),
        None,
    );
    let origin = require_origin(&origins, "probe:line")?;
    assert_eq!(origin.kind, OriginKind::CoarseZeroWidth);
    Ok(())
}

#[test]
fn same_line_span_refuses_a_newline() {
    assert_eq!(ParserByteSpan::same_line("a\nb", 0), None);
    assert_eq!(
        ParserByteSpan::same_line(PREDICATE, 4),
        Some(ParserByteSpan { start_byte: 4 })
    );
}

#[test]
fn base_deleted_is_zero_width_on_the_current_line() -> Result<(), String> {
    let source = "fn price() {\n    true\n}\n";
    let finding = finding_on(
        "probe:deleted",
        "src/lib.rs",
        2,
        "very_long_call(montant_é, discount_threshold, other_argument)",
        SourceCurrentness::BaseDeleted,
    );
    let origins = origins_for(&finding, source, None, None);
    let origin = require_origin(&origins, "probe:deleted")?;
    assert_eq!(origin.kind, OriginKind::CoarseZeroWidth);
    assert_eq!(origin.line, 1);
    assert_eq!(origin.utf8.end, origin.utf8.start);
    assert_eq!(origin.utf16.end, 0);
    assert_eq!(origin.utf32.end, 0);
    Ok(())
}

#[test]
fn standalone_cr_refuses_precision() -> Result<(), String> {
    let source = "fn price() {\r    if montant_é > discount_threshold { true }\r}\r";
    let start = require_find(source, PREDICATE, "predicate")?;
    let finding = current_finding("probe:cr", 1, PREDICATE);
    let origins = origins_for(
        &finding,
        source,
        Some(ParserByteSpan { start_byte: start }),
        None,
    );
    let origin = require_origin(&origins, "probe:cr")?;
    assert_eq!(origin.kind, OriginKind::CoarseZeroWidth);
    assert_eq!(origin.line, 1);
    Ok(())
}

#[test]
fn standalone_cr_bounds_untrusted_or_missing_anchors() -> Result<(), String> {
    let source = "fn price() {\r    let a = 1;\n    let b = 2;\r    if montant_é > discount_threshold { true }\r}\r";
    let start = require_find(source, PREDICATE, "predicate")?;
    let mut finding = current_finding("probe:cr-refusal", 2, PREDICATE);
    let valid = Some(ParserByteSpan { start_byte: start });
    let origins = origins_for(&finding, source, valid, None);
    assert_eq!(require_origin(&origins, &finding.id)?.line, 3);
    for span in [
        None,
        Some(ParserByteSpan { start_byte: 0 }),
        Some(ParserByteSpan {
            start_byte: usize::MAX,
        }),
    ] {
        let origins = origins_for(&finding, source, span, None);
        let origin = require_origin(&origins, &finding.id)?;
        assert_eq!(origin.kind, OriginKind::CoarseZeroWidth);
        assert_eq!(origin.line, 2);
    }
    let origins = origins_for(&finding, source, valid, Some("different facts"));
    assert_eq!(require_origin(&origins, &finding.id)?.line, 2);
    // Matching expression bytes on another analyzer row cannot select
    // their editor row, even when the parser anchor is otherwise valid.
    finding.probe.location.line = 1;
    let origins = origins_for(&finding, source, valid, None);
    assert_eq!(require_origin(&origins, &finding.id)?.line, 0);
    finding.probe.location.line = 2;
    finding.source_currentness = SourceCurrentness::BaseDeleted;
    let origins = origins_for(&finding, source, valid, None);
    assert_eq!(require_origin(&origins, &finding.id)?.line, 2);
    finding.probe.location.line = 99;
    let origins = origins_for(&finding, source, valid, None);
    assert_eq!(
        require_origin(&origins, &finding.id)?,
        &missing_input_origin()
    );
    Ok(())
}

#[test]
fn standalone_cr_deleted_eof_preserves_the_terminal_editor_row() -> Result<(), String> {
    for source in ["pub fn a() {}\r// note\n", "pub fn a() {}\r// note\r\n"] {
        let finding = finding_on(
            "probe:deleted-eof",
            "src/lib.rs",
            2,
            "pub fn removed() {}",
            SourceCurrentness::BaseDeleted,
        );
        let origins = origins_for(&finding, source, None, None);
        let origin = require_origin(&origins, &finding.id)?;
        assert_eq!(origin.kind, OriginKind::CoarseZeroWidth);
        assert_eq!(origin.line, 2);
        assert_eq!(origin.utf8.start, origin.utf8.end);
        assert_eq!(origin.utf16.start, origin.utf16.end);
        assert_eq!(origin.utf32.start, origin.utf32.end);
    }
    Ok(())
}

#[test]
fn standalone_cr_duplicate_expression_uses_the_parser_anchor() -> Result<(), String> {
    let source = "fn price() {\r    if montant_é > discount_threshold {}\r    if montant_é > discount_threshold {}\r}\r";
    let (_, second) = require_second(source, PREDICATE)?;
    let finding = current_finding("probe:cr-duplicate", 1, PREDICATE);
    let origins = origins_for(
        &finding,
        source,
        Some(ParserByteSpan { start_byte: second }),
        None,
    );
    let origin = require_origin(&origins, &finding.id)?;
    assert_eq!(origin.kind, OriginKind::CoarseZeroWidth);
    assert_eq!(origin.line, 2);
    Ok(())
}

#[test]
fn editor_line_spans_exclude_all_terminators_and_keep_the_final_empty_row() {
    let source = "a\rb\r\nc\nd\r";
    let lines = lsp_lines(source);
    assert_eq!(
        lines
            .iter()
            .map(|line| &source[line.start..line.end])
            .collect::<Vec<_>>(),
        ["a", "b", "c", "d", ""]
    );
    assert_eq!(
        line_containing(source.len(), &lines).map(|(line, _)| line),
        Some(4)
    );
    assert_eq!(lsp_lines("").len(), 1);
}

/// #14230: the index reads a CRLF file as LF, so the parser's start byte is
/// an offset into the LF text. The origin is built on that text, and its line
/// and per-line columns cover the same expression in the CRLF editor buffer,
/// since each dropped `\r` sits at the end of an earlier line.
#[test]
fn crlf_admits_exact_geometry() -> Result<(), String> {
    let crlf = "// coût\r\nfn price() {\r\n    if montant_é > discount_threshold {\r\n        true\r\n    }\r\n}\r\n";
    let lf = crlf.replace("\r\n", "\n");
    let start = require_find(&lf, PREDICATE, "predicate")?;
    let finding = current_finding("probe:crlf", 3, PREDICATE);
    let origins = origins_for(
        &finding,
        crlf,
        Some(ParserByteSpan { start_byte: start }),
        Some(&lf),
    );
    let origin = require_origin(&origins, "probe:crlf")?;
    assert_eq!(origin.kind, OriginKind::Exact);
    assert_eq!(origin.line, 2);
    assert_eq!(covered(crlf, origin)?, PREDICATE);
    assert_eq!(covered(&lf, origin)?, PREDICATE);
    Ok(())
}

/// A start byte counted in the raw CRLF bytes is two bytes past the LF
/// reading here (two earlier `\r`), so it does not land on the expression
/// and the origin stays coarse rather than covering the wrong text.
#[test]
fn raw_crlf_offset_on_the_lf_reading_stays_coarse() -> Result<(), String> {
    let crlf = "// coût\r\nfn price() {\r\n    if montant_é > discount_threshold {\r\n        true\r\n    }\r\n}\r\n";
    let lf = crlf.replace("\r\n", "\n");
    let raw_start = require_find(crlf, PREDICATE, "predicate")?;
    let finding = current_finding("probe:crlf-raw", 3, PREDICATE);
    let origins = origins_for(
        &finding,
        crlf,
        Some(ParserByteSpan {
            start_byte: raw_start,
        }),
        Some(&lf),
    );
    let origin = require_origin(&origins, "probe:crlf-raw")?;
    assert_eq!(origin.kind, OriginKind::CoarseZeroWidth);
    Ok(())
}

#[test]
fn mid_scalar_start_stays_coarse() -> Result<(), String> {
    let source = "fn price() {\n    if montant_é > discount_threshold { true }\n}\n";
    let accent = require_find(source, "é", "accent")?;
    let start = accent.saturating_add(1);
    if source.is_char_boundary(start) {
        return Err(format!("expected mid-scalar offset, got {start}"));
    }
    let finding = current_finding("probe:mid", 2, PREDICATE);
    let origins = origins_for(
        &finding,
        source,
        Some(ParserByteSpan { start_byte: start }),
        None,
    );
    let origin = require_origin(&origins, "probe:mid")?;
    assert_eq!(origin.kind, OriginKind::CoarseZeroWidth);
    Ok(())
}

#[test]
fn tab_cjk_astral_and_combining_prefixes_count_all_encodings() -> Result<(), String> {
    let prefix = "\tlet 日本語🎉e\u{0301} = 1; if ";
    let source = format!("fn price() {{\n{prefix}{PREDICATE} {{\n        true\n    }}\n}}\n");
    let start = require_find(&source, PREDICATE, "predicate")?;
    let finding = current_finding("probe:prefix", 2, PREDICATE);
    let origins = origins_for(
        &finding,
        &source,
        Some(ParserByteSpan { start_byte: start }),
        None,
    );
    let origin = require_origin(&origins, "probe:prefix")?;
    assert_eq!(origin.kind, OriginKind::Exact);
    assert_eq!(covered(&source, origin)?, PREDICATE);
    assert_eq!(origin.utf8.start, encoding_width(prefix, Encoding::Utf8));
    assert_eq!(origin.utf16.start, encoding_width(prefix, Encoding::Utf16));
    assert_eq!(origin.utf32.start, encoding_width(prefix, Encoding::Utf32));
    assert_ne!(origin.utf8.start, origin.utf16.start);
    assert_ne!(origin.utf16.start, origin.utf32.start);
    Ok(())
}

#[test]
fn missing_loaded_source_uses_line_zero() -> Result<(), String> {
    let finding = current_finding("probe:missing", 2, PREDICATE);
    let mut spans = BTreeMap::new();
    spans.insert(finding.id.clone(), ParserByteSpan { start_byte: 4 });
    let index = RustIndex::default();
    let origins = origins_for_rust_findings(
        std::slice::from_ref(&finding),
        &OriginBuildContext {
            root: Path::new("/workspace"),
            loaded_files: &[],
            index: &index,
            parser_spans: &spans,
        },
    );
    let origin = require_origin(&origins, "probe:missing")?;
    assert_eq!(origin, &missing_input_origin());
    Ok(())
}

#[test]
fn scalar_cap_does_not_split_an_astral_character() -> Result<(), String> {
    let expression = format!("{}{}", "a".repeat(119), "🎉");
    let width = capped_width(&expression, Encoding::Utf16);
    assert_eq!(width, 119);
    let utf8 = capped_width(&expression, Encoding::Utf8);
    assert_eq!(utf8, 119);
    let utf16_end = line_span(&expression, 0, 0, expression.len(), Encoding::Utf16)
        .ok_or_else(|| "astral expression leaves UTF-16 scalar boundaries".to_string())?;
    assert_eq!(utf16_end.end, 119);
    let utf8_end = line_span(&expression, 0, 0, expression.len(), Encoding::Utf8)
        .ok_or_else(|| "astral expression leaves UTF-8 scalar boundaries".to_string())?;
    assert_eq!(utf8_end.end, 119);
    Ok(())
}

#[test]
fn captured_index_borrows_ordinary_utf8_including_bom() -> Result<(), String> {
    let ordinary = b"fn a() { true }\n".to_vec();
    let mut bom = b"\xEF\xBB\xBF".to_vec();
    bom.extend_from_slice(&ordinary);
    let loaded = vec![
        (PathBuf::from("src/lib.rs"), ordinary),
        (PathBuf::from("src/bom.rs"), bom),
    ];
    let wanted = BTreeSet::from([Path::new("src/lib.rs"), Path::new("src/bom.rs")]);
    let loaded = bytes_only(loaded);
    let index = RustIndex::default();
    let captured = captured_file_index(&loaded, &index, &wanted);
    let ordinary_file = captured
        .get(Path::new("src/lib.rs"))
        .ok_or_else(|| "ordinary file missing".to_string())?;
    let bom_file = captured
        .get(Path::new("src/bom.rs"))
        .ok_or_else(|| "bom file missing".to_string())?;
    if !matches!(ordinary_file.source, Cow::Borrowed(_)) {
        return Err("ordinary valid UTF-8 must stay borrowed".to_string());
    }
    if !matches!(bom_file.source, Cow::Borrowed(_)) {
        return Err("BOM-stripped valid UTF-8 must stay borrowed".to_string());
    }
    assert_eq!(ordinary_file.source.as_ref(), bom_file.source.as_ref());
    Ok(())
}

#[test]
fn absolute_finding_path_under_root_selects_its_captured_file() -> Result<(), String> {
    let source = "fn price() {\n    if montant_é > discount_threshold {\n        true\n    }\n}\n";
    let start = require_find(source, PREDICATE, "predicate")?;
    // Production findings carry root-joined paths; the wanted set must
    // come from the same root-relative path the lookup uses.
    let finding = finding_on(
        "probe:abs",
        "/workspace/src/lib.rs",
        2,
        PREDICATE,
        SourceCurrentness::CandidateCurrent,
    );
    let outside = finding_on(
        "probe:outside",
        "/elsewhere/src/lib.rs",
        2,
        PREDICATE,
        SourceCurrentness::CandidateCurrent,
    );
    let mut spans = BTreeMap::new();
    for id in ["probe:abs", "probe:outside"] {
        spans.insert(id.to_string(), ParserByteSpan { start_byte: start });
    }
    let loaded = vec![
        (PathBuf::from("src/other.rs"), b"fn other() {}\n".to_vec()),
        (PathBuf::from("src/lib.rs"), source.as_bytes().to_vec()),
    ];
    let index = index_with(source);
    let loaded = origin_sources(loaded, &index);
    let origins = origins_for_rust_findings(
        &[finding, outside],
        &OriginBuildContext {
            root: Path::new("/workspace"),
            loaded_files: &loaded,
            index: &index,
            parser_spans: &spans,
        },
    );
    assert_eq!(
        require_origin(&origins, "probe:abs")?.kind,
        OriginKind::Exact
    );
    assert_eq!(
        require_origin(&origins, "probe:outside")?,
        &missing_input_origin()
    );
    Ok(())
}

#[test]
fn captured_index_skips_files_no_finding_points_at() -> Result<(), String> {
    let loaded = vec![
        (PathBuf::from("src/lib.rs"), b"fn a() {}\n".to_vec()),
        (PathBuf::from("src/other.rs"), b"fn b() {}\n".to_vec()),
    ];
    let wanted = BTreeSet::from([Path::new("src/lib.rs")]);
    let loaded = bytes_only(loaded);
    let index = RustIndex::default();
    let captured = captured_file_index(&loaded, &index, &wanted);
    if !captured.contains_key(Path::new("src/lib.rs")) {
        return Err("wanted file must be captured".to_string());
    }
    assert_eq!(captured.len(), 1);
    Ok(())
}

#[test]
fn prefix_cursor_matches_a_full_rescan_in_any_visit_order() -> Result<(), String> {
    let source = "fn f() {}\n\t日本🎉e\u{0301} a < b && c > d || 𝔁 == é\n".to_owned();
    let loaded = vec![(PathBuf::from("src/lib.rs"), source.as_bytes().to_vec())];
    let wanted = BTreeSet::from([Path::new("src/lib.rs")]);
    let loaded = bytes_only(loaded);
    let index = RustIndex::default();
    let captured = captured_file_index(&loaded, &index, &wanted);
    let file = captured
        .get(Path::new("src/lib.rs"))
        .ok_or_else(|| "captured file missing".to_string())?;
    let line_start = file.lines.get(1).ok_or("missing second line")?.start;
    let starts: Vec<usize> = ["a <", "c >", "𝔁", "é"]
        .iter()
        .map(|needle| require_find(&source, needle, needle))
        .collect::<Result<_, _>>()?;
    let mut orders = vec![starts.clone()];
    orders.push(starts.iter().rev().copied().collect());
    orders.push(vec![starts[1], starts[0], starts[3], starts[2]]);
    for order in orders {
        for &start in &order {
            let (utf16, utf32) = file
                .prefix_units(line_start, start)
                .ok_or("prefix must count from a scalar boundary")?;
            assert_eq!(
                utf16,
                encoding_width(&source[line_start..start], Encoding::Utf16)
            );
            assert_eq!(
                utf32,
                encoding_width(&source[line_start..start], Encoding::Utf32)
            );
        }
    }
    // A start inside a scalar stays refused after the cursor has advanced.
    let inside = starts[2] + 1;
    assert!(file.prefix_units(line_start, inside).is_none());
    Ok(())
}

#[test]
fn captured_index_owns_lossy_non_utf8() -> Result<(), String> {
    let loaded = vec![(PathBuf::from("src/lib.rs"), vec![0xff, 0xfe, b'x'])];
    let wanted = BTreeSet::from([Path::new("src/lib.rs")]);
    let loaded = bytes_only(loaded);
    let index = RustIndex::default();
    let captured = captured_file_index(&loaded, &index, &wanted);
    let file = captured
        .get(Path::new("src/lib.rs"))
        .ok_or_else(|| "lossy file missing".to_string())?;
    if !matches!(file.source, Cow::Owned(_)) {
        return Err("invalid UTF-8 must own the lossy decode".to_string());
    }
    Ok(())
}

#[test]
fn two_predicates_on_one_unicode_line_share_file_coordinates() -> Result<(), String> {
    const SECOND: &str = "montant_é < other_threshold";
    let prefix_a = "\tlet 日本語🎉e\u{0301} = 1; if ";
    let between = " { true } else if ";
    let source = format!(
        "fn price() {{\n{prefix_a}{PREDICATE}{between}{SECOND} {{\n        true\n    }}\n}}\n"
    );
    let start_a = require_find(&source, PREDICATE, "first predicate")?;
    let start_b = require_find(&source, SECOND, "second predicate")?;
    let finding_a = current_finding("probe:a", 2, PREDICATE);
    let finding_b = current_finding("probe:b", 2, SECOND);
    let mut spans = BTreeMap::new();
    spans.insert(
        finding_a.id.clone(),
        ParserByteSpan {
            start_byte: start_a,
        },
    );
    spans.insert(
        finding_b.id.clone(),
        ParserByteSpan {
            start_byte: start_b,
        },
    );
    let index = index_with(&source);
    let loaded = origin_sources(
        vec![(PathBuf::from("src/lib.rs"), source.as_bytes().to_vec())],
        &index,
    );
    let wanted = BTreeSet::from([Path::new("src/lib.rs")]);
    let captured = captured_file_index(&loaded, &index, &wanted);
    let file = captured
        .get(Path::new("src/lib.rs"))
        .ok_or_else(|| "captured file missing".to_string())?;
    if !matches!(file.source, Cow::Borrowed(_)) {
        return Err("fixture UTF-8 must stay borrowed".to_string());
    }
    let origins = origins_for_rust_findings(
        &[finding_a, finding_b],
        &OriginBuildContext {
            root: Path::new("/workspace"),
            loaded_files: &loaded,
            index: &index,
            parser_spans: &spans,
        },
    );
    let origin_a = require_origin(&origins, "probe:a")?;
    let origin_b = require_origin(&origins, "probe:b")?;
    assert_eq!(origin_a.kind, OriginKind::Exact);
    assert_eq!(origin_b.kind, OriginKind::Exact);
    assert_eq!(origin_a.line, origin_b.line);
    let line_start = file
        .lines
        .get(origin_a.line as usize)
        .ok_or_else(|| "missing predicate line".to_string())?
        .start;
    for encoding in [Encoding::Utf8, Encoding::Utf16, Encoding::Utf32] {
        let start_a_units = line_span(
            &source,
            line_start,
            start_a,
            start_a + PREDICATE.len(),
            encoding,
        )
        .ok_or_else(|| format!("{encoding:?} missing first span"))?;
        let start_b_units = line_span(
            &source,
            line_start,
            start_b,
            start_b + SECOND.len(),
            encoding,
        )
        .ok_or_else(|| format!("{encoding:?} missing second span"))?;
        let origin_span = match encoding {
            Encoding::Utf8 => origin_a.utf8,
            Encoding::Utf16 => origin_a.utf16,
            Encoding::Utf32 => origin_a.utf32,
        };
        assert_eq!(origin_span, start_a_units);
        let origin_b_span = match encoding {
            Encoding::Utf8 => origin_b.utf8,
            Encoding::Utf16 => origin_b.utf16,
            Encoding::Utf32 => origin_b.utf32,
        };
        assert_eq!(origin_b_span, start_b_units);
    }
    let prefix_b = format!("{prefix_a}{PREDICATE}{between}");
    assert_eq!(
        origin_a.utf8.start,
        encoding_width(prefix_a, Encoding::Utf8)
    );
    assert_eq!(
        origin_a.utf16.start,
        encoding_width(prefix_a, Encoding::Utf16)
    );
    assert_eq!(
        origin_a.utf32.start,
        encoding_width(prefix_a, Encoding::Utf32)
    );
    assert_eq!(
        origin_b.utf8.start,
        encoding_width(&prefix_b, Encoding::Utf8)
    );
    assert_eq!(
        origin_b.utf16.start,
        encoding_width(&prefix_b, Encoding::Utf16)
    );
    assert_eq!(
        origin_b.utf32.start,
        encoding_width(&prefix_b, Encoding::Utf32)
    );
    assert_ne!(origin_a.utf8.start, origin_a.utf16.start);
    assert_ne!(origin_a.utf16.start, origin_a.utf32.start);
    assert_ne!(origin_a.utf8.start, origin_b.utf8.start);
    Ok(())
}
