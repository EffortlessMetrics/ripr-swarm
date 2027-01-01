//! Producer-owned numeric diagnostic origins for current Rust findings (#4464).
//!
//! Parser byte intervals travel with the seeded probe through final-ID
//! assignment. Exact geometry is admitted only when the captured analysis
//! bytes, cached file facts, candidate-current disposition, and the parser
//! span all agree. Projection later selects these numbers; it does not search
//! source text or reread the filesystem.
//!
//! Every current Rust finding in this map receives a record. Missing parser
//! span, mismatched facts, lexical fallback, and other refusals stay coarse
//! zero-width. Absent or default-empty maps, and other languages, keep the
//! saved-line heuristic. Non-current records stay bounded so a deleted
//! expression cannot paint a current line.
//!
//! Captured files keep the decoder `Cow`: valid UTF-8, including a supported
//! leading BOM strip, is borrowed from the loaded buffer; only a required
//! lossy decode owns. Only files some finding points at are captured, and
//! UTF-8/16/32 endpoints are counted over an admitted span's own line.

use super::facts::rust_source_text;
use super::rust_index::RustIndex;
use crate::domain::Finding;
use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Matches the LSP adapter's `MAX_LINE_SPAN_WIDTH`. This module cannot
/// import that adapter; position tests pin the two constants together.
pub(crate) const ORIGIN_MAX_SPAN_WIDTH: u32 = 120;

/// Parser-owned start inside the captured source. End is derived from the
/// finding expression only when that expression is a contiguous slice at this
/// offset (after the same leading trim the probe producer already applied).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ParserByteSpan {
    pub start_byte: usize,
}

impl ParserByteSpan {
    /// Same-line parser geometry only. A newline means the producer owns a
    /// changed full line, not an exact expression slice.
    pub(crate) fn same_line(text: &str, start_byte: usize) -> Option<Self> {
        if text.contains('\n') {
            None
        } else {
            Some(Self { start_byte })
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum OriginKind {
    Exact,
    CoarseZeroWidth,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct EncodedSpan {
    pub start: u32,
    pub end: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct EncodedOrigin {
    /// 0-based LSP line.
    pub line: u32,
    pub utf8: EncodedSpan,
    pub utf16: EncodedSpan,
    pub utf32: EncodedSpan,
    pub kind: OriginKind,
}

impl EncodedOrigin {
    pub(crate) fn for_utf8(&self) -> EncodedSpan {
        self.utf8
    }

    pub(crate) fn for_utf16(&self) -> EncodedSpan {
        self.utf16
    }

    pub(crate) fn for_utf32(&self) -> EncodedSpan {
        self.utf32
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct RustDiagnosticOrigins {
    records: BTreeMap<String, EncodedOrigin>,
}

impl RustDiagnosticOrigins {
    pub(crate) fn get(&self, probe_id: &str) -> Option<&EncodedOrigin> {
        self.records.get(probe_id)
    }

    pub(crate) fn for_finding(&self, finding: &Finding) -> Option<&EncodedOrigin> {
        self.get(&finding.id)
            .or_else(|| self.get(finding.probe.id.0.as_str()))
    }

    pub(crate) fn insert(&mut self, probe_id: String, origin: EncodedOrigin) {
        self.records.insert(probe_id, origin);
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.records.is_empty()
    }
}

/// Inputs already consumed by the Rust adapter for one analysis pass.
pub(crate) struct OriginBuildContext<'a> {
    pub root: &'a Path,
    pub loaded_files: &'a [(PathBuf, OriginSource)],
    pub index: &'a RustIndex,
    pub parser_spans: &'a BTreeMap<String, ParserByteSpan>,
}

/// Text of one loaded file, retained from indexing until origins are built.
pub(crate) enum OriginSource {
    /// The index holds exactly this file's decoded text, so origin capture
    /// borrows it there instead of keeping a second raw copy alive through
    /// classification.
    Indexed,
    /// Raw bytes, kept when the index has no text for the path or its text
    /// differs from what was read.
    Bytes(Vec<u8>),
}

/// Releases each loaded file's raw bytes whose decoded text the index
/// already holds. A repo or diff run loads every workspace Rust file, and
/// those bytes otherwise stay resident for the whole classification pass
/// only so the few files a finding points at can be read back (#13703).
pub(crate) fn origin_sources(
    loaded_files: Vec<(PathBuf, Vec<u8>)>,
    index: &RustIndex,
) -> Vec<(PathBuf, OriginSource)> {
    loaded_files
        .into_iter()
        .map(|(path, bytes)| {
            let indexed = index
                .files()
                .get(&path)
                .is_some_and(|facts| facts.source.as_ref() == rust_source_text(&bytes).text);
            let source = if indexed {
                OriginSource::Indexed
            } else {
                OriginSource::Bytes(bytes)
            };
            (path, source)
        })
        .collect()
}

struct CapturedFile<'a> {
    source: Cow<'a, str>,
    has_standalone_cr: bool,
    lines: Vec<LineSpan>,
    facts_match: bool,
    used_lexical_fallback: bool,
    /// Units counted up to the last admitted span start, so spans visited
    /// in byte order on one line continue the count instead of rescanning
    /// the line prefix.
    cursor: Cell<Option<LineCursor>>,
}

#[derive(Clone, Copy)]
struct LineCursor {
    line_start: usize,
    byte: usize,
    utf16: u32,
    utf32: u32,
}

impl CapturedFile<'_> {
    /// UTF-16 and UTF-32 units from `line_start` to `expr_start`. Coordinates
    /// are counted over the span's own line on demand rather than indexed for
    /// every captured scalar: a per-scalar index cost 16 bytes per source
    /// character, while only admitted exact spans ever read it. `None` when
    /// `expr_start` is not a scalar boundary.
    fn prefix_units(&self, line_start: usize, expr_start: usize) -> Option<(u32, u32)> {
        let (from, mut utf16, mut utf32) = match self.cursor.get() {
            Some(cursor) if cursor.line_start == line_start && cursor.byte <= expr_start => {
                (cursor.byte, cursor.utf16, cursor.utf32)
            }
            _ => (line_start, 0, 0),
        };
        for ch in self.source.get(from..expr_start)?.chars() {
            utf16 = utf16.saturating_add(ch.len_utf16() as u32);
            utf32 = utf32.saturating_add(1);
        }
        self.cursor.set(Some(LineCursor {
            line_start,
            byte: expr_start,
            utf16,
            utf32,
        }));
        Some((utf16, utf32))
    }
}

/// Independent line-relative span oracle for the cursor-based production path.
#[cfg(test)]
fn line_span(
    source: &str,
    line_start: usize,
    expr_start: usize,
    expr_end: usize,
    encoding: Encoding,
) -> Option<EncodedSpan> {
    let start = encoding_width(source.get(line_start..expr_start)?, encoding);
    let end = start.saturating_add(capped_width(source.get(expr_start..expr_end)?, encoding));
    Some(EncodedSpan { start, end })
}

pub(crate) fn origins_for_rust_findings(
    findings: &[Finding],
    context: &OriginBuildContext<'_>,
) -> RustDiagnosticOrigins {
    let relative_paths: Vec<Option<PathBuf>> = findings
        .iter()
        .map(|finding| relative_finding_path(context.root, finding))
        .collect();
    let wanted: BTreeSet<&Path> = relative_paths
        .iter()
        .flatten()
        .map(PathBuf::as_path)
        .collect();
    let captured = captured_file_index(context.loaded_files, context.index, &wanted);
    let spans: Vec<Option<ParserByteSpan>> = findings
        .iter()
        .map(|finding| parser_span_for_finding(finding, context.parser_spans))
        .collect();
    // Visit spans in file and byte order so each line's prefix count
    // continues from the previous span; record in the original order.
    let mut visit: Vec<usize> = (0..findings.len()).collect();
    visit.sort_by_key(|&i| (&relative_paths[i], spans[i].map(|span| span.start_byte)));
    let mut computed = vec![None; findings.len()];
    for i in visit {
        computed[i] = Some(match &relative_paths[i] {
            Some(relative) => origin_for_finding(&findings[i], spans[i], captured.get(relative)),
            None => missing_input_origin(),
        });
    }
    let mut origins = RustDiagnosticOrigins::default();
    for (finding, origin) in findings.iter().zip(computed) {
        origins.insert(
            finding.id.clone(),
            origin.unwrap_or_else(missing_input_origin),
        );
    }
    origins
}

/// Captures only the loaded files some finding points at. A repo or diff run
/// loads every workspace Rust file, and no other file is ever looked up.
fn captured_file_index<'a>(
    loaded_files: &'a [(PathBuf, OriginSource)],
    index: &'a RustIndex,
    wanted: &BTreeSet<&Path>,
) -> BTreeMap<PathBuf, CapturedFile<'a>> {
    let mut captured = BTreeMap::new();
    for (path, loaded) in loaded_files {
        if !wanted.contains(path.as_path()) {
            continue;
        }
        let facts = index.files().get(path);
        let source = match loaded {
            OriginSource::Bytes(bytes) => rust_source_text(bytes).text,
            OriginSource::Indexed => match facts {
                Some(facts) => Cow::Borrowed(facts.data().source.as_ref()),
                // Unreached in production: the index is not mutated between
                // `origin_sources` and here. If it were, the file reads as
                // uncaptured and falls back to a coarse origin.
                None => continue,
            },
        };
        let text = source.as_ref();
        captured.insert(
            path.clone(),
            CapturedFile {
                has_standalone_cr: has_standalone_cr(text),
                lines: lsp_lines(text),
                facts_match: facts.is_some_and(|facts| facts.source.as_ref() == text),
                used_lexical_fallback: facts.is_some_and(|facts| facts.used_lexical_fallback),
                cursor: Cell::new(None),
                source,
            },
        );
    }
    captured
}

fn parser_span_for_finding(
    finding: &Finding,
    parser_spans: &BTreeMap<String, ParserByteSpan>,
) -> Option<ParserByteSpan> {
    parser_spans
        .get(finding.id.as_str())
        .copied()
        .or_else(|| parser_spans.get(finding.probe.id.0.as_str()).copied())
}

fn relative_finding_path(root: &Path, finding: &Finding) -> Option<PathBuf> {
    let file = &finding.probe.location.file;
    if let Ok(relative) = file.strip_prefix(root) {
        return Some(relative.to_path_buf());
    }
    if file.is_relative() {
        return Some(file.clone());
    }
    None
}

fn origin_for_finding(
    finding: &Finding,
    span: Option<ParserByteSpan>,
    captured: Option<&CapturedFile<'_>>,
) -> EncodedOrigin {
    let Some(captured) = captured else {
        return missing_input_origin();
    };
    if captured.has_standalone_cr {
        return coarse_cr_origin(captured, finding, span);
    }
    if !finding.source_currentness.permits_candidate_action() {
        return coarse_on_line(&captured.lines, finding.probe.location.line);
    }
    let Some(span) = span else {
        return coarse_on_line(&captured.lines, finding.probe.location.line);
    };
    if captured.used_lexical_fallback || !captured.facts_match {
        return coarse_on_line(&captured.lines, finding.probe.location.line);
    }
    exact_origin(captured, span, finding)
        .unwrap_or_else(|| coarse_on_line(&captured.lines, finding.probe.location.line))
}

/// Analyzer rows end at LF; editor rows also end at a bare CR. A current,
/// matching parser anchor can select the editor row, but never admits exact
/// columns in a standalone-CR file. Without that anchor, retain only the
/// first editor row of the recorded analyzer row.
fn coarse_cr_origin(
    captured: &CapturedFile<'_>,
    finding: &Finding,
    span: Option<ParserByteSpan>,
) -> EncodedOrigin {
    let source = captured.source.as_ref();
    let mut analyzer_lines = source
        .split_inclusive('\n')
        .chain(source.ends_with('\n').then_some(""));
    let analyzer_start: usize = analyzer_lines
        .by_ref()
        .take(finding.probe.location.line.saturating_sub(1))
        .map(str::len)
        .sum();
    let Some(raw) = analyzer_lines.next() else {
        return missing_input_origin();
    };
    let expression = finding.probe.expression.as_str();
    let offset = span
        .filter(|_| {
            finding.source_currentness.permits_candidate_action()
                && captured.facts_match
                && !captured.used_lexical_fallback
                && !expression.is_empty()
        })
        .and_then(|span| trimmed_expression_start(source, span.start_byte, expression))
        .filter(|&start| {
            let Some(end) = start.checked_add(expression.len()) else {
                return false;
            };
            start >= analyzer_start
                && end <= analyzer_start + raw.len()
                && source.get(start..end) == Some(expression)
        })
        .unwrap_or(analyzer_start);
    line_containing(offset, &captured.lines)
        .map(|(line, _)| coarse_on_line(&captured.lines, line + 1))
        .unwrap_or_else(missing_input_origin)
}

fn missing_input_origin() -> EncodedOrigin {
    EncodedOrigin {
        line: 0,
        utf8: EncodedSpan { start: 0, end: 0 },
        utf16: EncodedSpan { start: 0, end: 0 },
        utf32: EncodedSpan { start: 0, end: 0 },
        kind: OriginKind::CoarseZeroWidth,
    }
}

fn coarse_on_line(lines: &[LineSpan], one_based_line: usize) -> EncodedOrigin {
    let line = one_based_line.saturating_sub(1);
    if line < lines.len() {
        EncodedOrigin {
            line: line as u32,
            utf8: EncodedSpan { start: 0, end: 0 },
            utf16: EncodedSpan { start: 0, end: 0 },
            utf32: EncodedSpan { start: 0, end: 0 },
            kind: OriginKind::CoarseZeroWidth,
        }
    } else {
        missing_input_origin()
    }
}

fn exact_origin(
    captured: &CapturedFile<'_>,
    span: ParserByteSpan,
    finding: &Finding,
) -> Option<EncodedOrigin> {
    if finding.probe.expression.is_empty() {
        return None;
    }
    let source = captured.source.as_ref();
    let start = trimmed_expression_start(source, span.start_byte, &finding.probe.expression)?;
    let end = start.checked_add(finding.probe.expression.len())?;
    if end > source.len() || !source.is_char_boundary(start) || !source.is_char_boundary(end) {
        return None;
    }
    if source.get(start..end) != Some(finding.probe.expression.as_str()) {
        return None;
    }
    let (line_index, line_span) = line_containing(start, &captured.lines)?;
    if end > line_span.end {
        return None;
    }
    if finding.probe.location.line.saturating_sub(1) != line_index {
        return None;
    }
    let expression = source.get(start..end)?;
    let (utf16_start, utf32_start) = captured.prefix_units(line_span.start, start)?;
    let utf8_start = u32::try_from(start - line_span.start).ok()?;
    let span = |start: u32, encoding| EncodedSpan {
        start,
        end: start.saturating_add(capped_width(expression, encoding)),
    };
    Some(EncodedOrigin {
        line: line_index as u32,
        utf8: span(utf8_start, Encoding::Utf8),
        utf16: span(utf16_start, Encoding::Utf16),
        utf32: span(utf32_start, Encoding::Utf32),
        kind: OriginKind::Exact,
    })
}

fn trimmed_expression_start(source: &str, start_byte: usize, expression: &str) -> Option<usize> {
    let rest = source.get(start_byte..)?;
    let skipped = rest.len() - rest.trim_start().len();
    let exact_start = start_byte.checked_add(skipped)?;
    source.get(exact_start..exact_start.checked_add(expression.len())?)?;
    Some(exact_start)
}

#[derive(Clone, Copy, Debug)]
enum Encoding {
    Utf8,
    Utf16,
    Utf32,
}

#[cfg(test)]
fn encoding_width(text: &str, encoding: Encoding) -> u32 {
    match encoding {
        Encoding::Utf8 => text.len() as u32,
        Encoding::Utf32 => text.chars().count() as u32,
        Encoding::Utf16 => text.chars().map(|ch| ch.len_utf16() as u32).sum(),
    }
}

fn capped_width(expression: &str, encoding: Encoding) -> u32 {
    let mut width = 0u32;
    for ch in expression.chars() {
        let extra = match encoding {
            Encoding::Utf8 => ch.len_utf8() as u32,
            Encoding::Utf16 => ch.len_utf16() as u32,
            Encoding::Utf32 => 1,
        };
        if width.saturating_add(extra) > ORIGIN_MAX_SPAN_WIDTH {
            break;
        }
        width = width.saturating_add(extra);
    }
    width
}

#[derive(Clone, Copy)]
struct LineSpan {
    start: usize,
    end: usize,
}

fn has_standalone_cr(source: &str) -> bool {
    let bytes = source.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\r' {
            if bytes.get(index + 1) == Some(&b'\n') {
                index += 2;
            } else {
                return true;
            }
        } else {
            index += 1;
        }
    }
    false
}

fn lsp_lines(source: &str) -> Vec<LineSpan> {
    let bytes = source.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        let terminator_len = match bytes[index] {
            b'\n' => 1,
            b'\r' if bytes.get(index + 1) == Some(&b'\n') => 2,
            b'\r' => 1,
            _ => 0,
        };
        if terminator_len == 0 {
            index += 1;
            continue;
        }
        lines.push(LineSpan { start, end: index });
        index += terminator_len;
        start = index;
    }
    lines.push(LineSpan {
        start,
        end: bytes.len(),
    });
    lines
}

fn line_containing(offset: usize, lines: &[LineSpan]) -> Option<(usize, LineSpan)> {
    lines
        .iter()
        .enumerate()
        .find(|(_, line)| offset >= line.start && offset <= line.end)
        .map(|(index, line)| (index, *line))
}

#[cfg(test)]
mod tests;
