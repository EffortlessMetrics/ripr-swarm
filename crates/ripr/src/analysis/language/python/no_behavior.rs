use super::PythonOwner;
use super::assertion_selection::{PythonAssertionFocus, select_relevant_assertion};
use super::related_tests::{PythonRelatedCandidate, line_prefix_looks_like_comment_or_string};
use super::source_facts::parse_module_result;
use super::source_utils::{SourceText, line_for_range_end, line_for_range_start};
use super::static_limits::is_simple_python_identifier;
use crate::analysis::diff::ChangedLine;
use crate::domain::{OracleStrength, OwnerKind};
use rustpython_parser::ast::{Arguments, Constant, Expr, Mod, Ranged, Stmt};
use std::path::Path;
/// A changed line that carries no runtime behavior, so there is no behavior delta
/// for a test to discriminate: a blank line, a `#` comment, or a bare
/// string-literal expression statement (a docstring or standalone string). Such a
/// change is a no-op / equivalent mutant — `ripr` must not emit a behavior probe
/// for it, because crediting `exposed` would imply the tests discriminate a
/// behavior change that does not exist (#1279).
///
/// Conservative by construction: only blank/comment lines and lines that are
/// ENTIRELY a single non-f-string literal qualify. f-strings are excluded (a bare
/// f-string statement can evaluate embedded calls), multi-line docstring interiors
/// are handled from AST-backed source context in [`super::classify::classify_change_with_value_origins`],
/// and annotation-only changes are handled by the dedicated
/// `is_annotation_only_*_change` guards in
/// `classify_change_with_old` (def headers via #1294; module-scope bare variables
/// via #1289 — class-body variable annotations remain out of scope because
/// `@dataclass`/Pydantic make them runtime-meaningful).
/// Production callers know the line's position and use
/// [`is_python_no_behavior_line_at`]; this is its statement-position reading.
#[cfg(test)]
pub(super) fn is_python_no_behavior_line(line: &str) -> bool {
    is_python_no_behavior_line_at(line, false)
}

/// Whether a line is a comment, blank, or bare-string no-op, for a line whose
/// position is known. A bare string continuing an expression contributes to
/// its value, including through implicit concatenation (#13875, #13888).
/// Blank and comment lines stay no-ops anywhere.
pub(super) fn is_python_no_behavior_line_at(line: &str, continues_expression: bool) -> bool {
    let trimmed = line.trim();
    trimmed.is_empty()
        || trimmed.starts_with('#')
        || (!continues_expression && is_bare_string_literal_statement(trimmed))
}

/// Continuation evidence for one changed file, from one lex of each
/// side (#13875). A side that does not lex counts every line as inside
/// brackets; with no rebuilt old file there is no old evidence at all, so an
/// old line keeps the docstring reading.
pub(super) struct BracketEvidence {
    new: Option<ContinuationRanges>,
    old: Option<ContinuationRanges>,
    has_old: bool,
}

/// The bracket facts of one changed line, as the classifier reads them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct BracketLine<'a> {
    /// True for an expression continuation or when the new file did not lex.
    pub(super) new_in: bool,
    /// The same for the paired old line, against the rebuilt old source.
    pub(super) old_in: bool,
    /// The one-based `(opening, closing)` lines of the bracketed statement
    /// the new line continues, when the file lexed. A bare string there takes
    /// the statement's probe shape, not a bare string's.
    pub(super) span: Option<(usize, usize)>,
    /// Byte bounds exclude neighboring simple statements on the same line.
    pub(super) explicit_bytes: Option<(usize, usize)>,
    /// Physical lines whose terminal backslash the lexer consumed as a join.
    pub(super) join_lines: &'a [usize],
}

impl BracketEvidence {
    /// The evidence for `path`, from its workspace source and its rebuilt
    /// old source.
    pub(super) fn of(
        workspace: &super::bounded_read::CappedWorkspaceSources,
        path: &Path,
        old_source: &Option<String>,
    ) -> Self {
        Self::read(
            workspace.sources.get(path).map(String::as_str),
            old_source.as_deref(),
        )
    }

    pub(super) fn read(new_source: Option<&str>, old_source: Option<&str>) -> Self {
        Self {
            new: new_source.and_then(continuation_line_ranges),
            old: old_source.and_then(continuation_line_ranges),
            has_old: old_source.is_some(),
        }
    }

    /// The classifier's bracket facts for new-side `line` paired with
    /// old-side `old_line`.
    pub(super) fn line(&self, line: usize, old_line: Option<usize>) -> BracketLine<'_> {
        let ranges = self.new.as_ref();
        let span = ranges.and_then(|ranges| enclosing_statement(&ranges.lines, line));
        let explicit = span.and_then(|_| {
            ranges?
                .explicit_statements
                .iter()
                .find(|statement| statement.open < line && line <= statement.close)
        });
        BracketLine {
            new_in: ranges.is_none() || span.is_some(),
            old_in: old_line.is_some_and(|old| self.old_line_in(old)),
            span: explicit.map(|s| (s.open, s.close)).or(span),
            explicit_bytes: explicit.map(|s| (s.start, s.end)),
            join_lines: self
                .new
                .as_ref()
                .map_or(&[], |ranges| ranges.join_lines.as_slice()),
        }
    }

    /// Whether new-side `text` on `line` is a no-op line (#13875).
    pub(super) fn new_quiet(&self, text: &str, line: usize) -> bool {
        is_python_no_behavior_line_at(text, self.new_line_in(line))
    }

    /// Whether old-side `text` on `line` is a no-op line (#13875).
    pub(super) fn old_quiet(&self, text: &str, line: usize) -> bool {
        is_python_no_behavior_line_at(text, self.old_line_in(line))
    }

    /// Whether new-side `line` continues an expression.
    pub(super) fn new_line_in(&self, line: usize) -> bool {
        match &self.new {
            Some(ranges) => super::line_is_in_ranges(line, &ranges.lines),
            None => true,
        }
    }

    /// Whether old-side `line` continues an expression.
    pub(super) fn old_line_in(&self, line: usize) -> bool {
        if !self.has_old {
            return false;
        }
        match &self.old {
            Some(ranges) => super::line_is_in_ranges(line, &ranges.lines),
            None => true,
        }
    }

    pub(super) fn new_standalone_string(&self, at: usize) -> bool {
        self.new.as_ref().is_some_and(|r| r.standalone_at(at))
    }

    pub(super) fn old_standalone_string(&self, at: usize) -> bool {
        self.old.as_ref().is_some_and(|r| r.standalone_at(at))
    }

    /// Logical, multi-line statements occupying their own physical lines.
    pub(super) fn wrapped_statements(&self) -> &[(usize, usize)] {
        self.new.as_ref().map_or(&[], |ranges| &ranges.wrapped)
    }

    /// The same logical statements in the reconstructed base.
    pub(super) fn old_wrapped_statements(&self) -> &[(usize, usize)] {
        self.old.as_ref().map_or(&[], |ranges| &ranges.wrapped)
    }

    pub(super) fn new_shared_statement(&self, at: usize) -> Option<&std::ops::Range<usize>> {
        self.new.as_ref()?.shared_at(at)
    }

    pub(super) fn old_shared_statement(&self, at: usize) -> Option<&std::ops::Range<usize>> {
        self.old.as_ref()?.shared_at(at)
    }

    /// The old-side ranges for the deleted-line path: none to check when the
    /// old file did not lex, and an empty set when there is no old file.
    pub(super) fn old_ranges_for_deleted(&self) -> Option<&[std::ops::RangeInclusive<usize>]> {
        if self.has_old {
            self.old.as_ref().map(|ranges| ranges.lines.as_slice())
        } else {
            Some(&[])
        }
    }
}

#[derive(Default)]
struct ContinuationRanges {
    wrapped: Vec<(usize, usize)>,
    /// Multiline expressions that share a line with another statement.
    /// Their exact bytes can be compared without joining whole lines.
    shared: Vec<std::ops::Range<usize>>,
    /// Byte spans of plain string statements, excluding other code on
    /// a shared line. Each is a logical statement, so they are disjoint.
    standalone: Vec<std::ops::Range<usize>>,
    /// Physical lines reached through brackets or a lexer-confirmed join.
    lines: Vec<std::ops::RangeInclusive<usize>>,
    /// The corresponding logical statement for a join can also contain a
    /// multiline token. Its interior is not itself an explicit join.
    explicit_statements: Vec<ExplicitStatement>,
    join_lines: Vec<usize>,
}

impl ContinuationRanges {
    fn shared_at(&self, at: usize) -> Option<&std::ops::Range<usize>> {
        // An insertion can be exactly at the end of the last token.
        let index = self.shared.partition_point(|span| span.end < at);
        self.shared.get(index).filter(|span| span.start <= at)
    }

    fn standalone_at(&self, at: usize) -> bool {
        let index = self.standalone.partition_point(|span| span.end <= at);
        self.standalone
            .get(index)
            .is_some_and(|span| span.contains(&at))
    }
}

struct ExplicitStatement {
    open: usize,
    close: usize,
    start: usize,
    end: usize,
}

/// Physical lines that continue an outermost bracket or an explicitly joined
/// expression. A lexer error withholds all evidence for that side.
fn continuation_line_ranges(source: &str) -> Option<ContinuationRanges> {
    use crate::analysis::language::python::rustpython_substrate::{Mode, Tok, lexer::lex};
    let indexed = super::source_utils::SourceText::new(source);
    let mut ranges = ContinuationRanges::default();
    let (mut depth, mut open_line) = (0usize, 0usize);
    let mut statement_start = None;
    let mut has_expression = false;
    let mut only_plain_strings = true;
    let mut saw_literal = false;
    let mut previous_end = 0;
    let mut pending_joins = Vec::<std::ops::Range<usize>>::new();
    let mut header_lambdas = None;
    let mut shared_start = false;
    for result in lex(source, Mode::Module) {
        let (token, range) = result.ok()?;
        // A compound header's colon separates an inline suite just as a
        // semicolon separates simple statements. A colon binding a lambda
        // in the header is still inside the header expression.
        let suite_colon = depth == 0 && matches!(token, Tok::Colon) && header_lambdas == Some(0);
        if matches!(token, Tok::Newline | Tok::Semi) || suite_colon {
            // Let the lexer decide where a plain literal ends, including
            // escaped quotes and implicit concatenation. A bare f-string
            // may still run code. A return includes a non-string token.
            if only_plain_strings
                && saw_literal
                && let Some(start) = statement_start
                && source.get(start..previous_end)?.contains('\n')
            {
                ranges.standalone.push(start..previous_end);
            }
            // The outer brackets need not span the whole statement, e.g.
            // f(…) + g(…). Only a logical boundary can end the finding.
            if has_expression
                && let Some(start) = statement_start
                && source.get(start..previous_end)?.contains('\n')
            {
                let end = if suite_colon {
                    usize::from(range.end())
                } else {
                    previous_end
                };
                let rest = source.get(end..)?.split('\n').next()?.trim_start();
                // Only the whole-line case is eligible for grouping findings.
                // Keep the suite or semicolon neighbor out of the comparison.
                let shared_end =
                    matches!(token, Tok::Semi) || (!rest.is_empty() && !rest.starts_with('#'));
                if shared_start || shared_end {
                    ranges.shared.push(start..end);
                } else {
                    ranges
                        .wrapped
                        .push((indexed.line_for_offset(start), indexed.line_for_offset(end)));
                }
            }
            shared_start = !matches!(token, Tok::Newline);
            if has_expression
                && !pending_joins.is_empty()
                && let Some(start) = statement_start
            {
                for gap in pending_joins.drain(..) {
                    ranges.lines.push(gap.start + 1..=gap.end);
                    ranges.join_lines.extend(gap);
                }
                // One statement can mix brackets and explicit joins.
                ranges.explicit_statements.push(ExplicitStatement {
                    open: indexed.line_for_offset(start),
                    close: indexed.line_for_offset(previous_end),
                    start,
                    end: previous_end,
                });
            }
            pending_joins.clear();
            statement_start = None;
            has_expression = false;
            only_plain_strings = true;
            saw_literal = false;
            header_lambdas = None;
            continue;
        }
        if matches!(token, Tok::Indent | Tok::Dedent) {
            continue;
        }
        let start = usize::from(range.start());
        // Outside brackets a physical break *between code tokens* in the
        // same logical statement must have been joined by a backslash. A
        // newline inside a string token or after a comment is not such a gap.
        if depth == 0
            && statement_start.is_some()
            && source.get(previous_end..start)?.contains('\n')
        {
            let from = indexed.line_for_offset(previous_end);
            let to = indexed.line_for_offset(start);
            pending_joins.push(from..to);
        }
        // Decide at the logical boundary: a string sequence can acquire an
        // operator or method after a join, while plain strings alone stay quiet.
        has_expression |= !matches!(token, Tok::String { .. });
        // Allow parentheses around a constant, never a call on it.
        only_plain_strings = only_plain_strings
            && match token {
                Tok::Lpar => !saw_literal,
                Tok::String {
                    kind, ref value, ..
                } => {
                    saw_literal = true;
                    // The lexer retains doubled braces. Only a remaining
                    // opening brace can start a field that runs an expression.
                    !kind.is_any_fstring() || value.split("{{").all(|part| !part.contains('{'))
                }
                Tok::Rpar => saw_literal,
                _ => false,
            };
        if statement_start.is_none() {
            statement_start = Some(start);
            if matches!(
                token,
                Tok::If
                    | Tok::Elif
                    | Tok::Else
                    | Tok::While
                    | Tok::For
                    | Tok::Try
                    | Tok::Except
                    | Tok::Finally
                    | Tok::With
                    | Tok::Def
                    | Tok::Class
                    | Tok::Async
                    | Tok::Match
                    | Tok::Case
            ) {
                header_lambdas = Some(0usize);
            }
        }
        if depth == 0
            && let Some(count) = &mut header_lambdas
        {
            match token {
                Tok::Lambda => *count += 1,
                Tok::Colon => *count -= 1,
                _ => {}
            }
        }
        previous_end = usize::from(range.end());
        match token {
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => {
                if depth == 0 {
                    open_line = indexed.line_for_offset(start);
                }
                depth += 1;
            }
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    let close = indexed.line_for_offset(start);
                    if open_line < close {
                        ranges.lines.push(open_line + 1..=close);
                    }
                }
            }
            _ => {}
        }
    }
    Some(ranges)
}

/// The one-based `(opening, closing)` lines of the outermost bracketed
/// statement that `line` continues, from [`continuation_line_ranges`].
fn enclosing_statement(
    ranges: &[std::ops::RangeInclusive<usize>],
    line: usize,
) -> Option<(usize, usize)> {
    ranges
        .iter()
        .find(|range| range.contains(&line))
        .map(|range| (range.start().saturating_sub(1), *range.end()))
}

/// The whole statement a bare-string continuation line belongs to, joined
/// onto one line, so its probe shape is the statement's (#13875): a message
/// string inside `raise E(` is an error path, inside `return f(` a returned
/// value. Any line inside a multi-line `raise` resolves too (#15246).
/// `None` when the line is blank, when it is neither a bare string, a
/// literal keyword argument nor inside a `raise`, or when the span or source
/// is unknown.
pub(super) fn bare_string_statement_text(
    line_text: &str,
    continuation: BracketLine<'_>,
    source: Option<&str>,
) -> Option<String> {
    let (open, close) = continuation.span?;
    // A blank line has no shape. A comment line is kept: it reaches here only
    // when the other side had code (a pure comment edit is a no-op upstream),
    // so a raise argument commented out is the raise's error path too.
    if line_text.trim().is_empty() {
        return None;
    }
    let source = source?;
    let (statement, skip) = match continuation.explicit_bytes {
        Some((start, end)) => (source.get(start..end)?, 0),
        None => (source, open.checked_sub(1)?),
    };
    let raw: Vec<&str> = statement
        .lines()
        .skip(skip)
        .take(close.checked_sub(open)? + 1)
        .collect();
    // Any changed line of a multi-line `raise E(` (an f-string, `msg % x`, a
    // name) resolves to the raise (#15246): classified alone it fell to the
    // predicate default and any success test's exact value oracle credited
    // it. The line may not lex on its own, for example `f"msg {x}")` closing
    // the call, so the raise is read before inspecting that line. Other
    // statements keep classifying a non-literal line alone.
    let bracketed_raise =
        continuation.explicit_bytes.is_none() && raw.first()?.trim_start().starts_with("raise ");
    let keyword = if bracketed_raise {
        false
    } else {
        // Inside brackets a trailing comma separates arguments, so `"msg",`
        // is the same bare string argument as `"msg"`; a trailing
        // `# comment` is not part of it either.
        let bare = without_trailing_comment(line_text)?.trim_end();
        let bare = bare.strip_suffix(',').unwrap_or(bare);
        if bare.trim().is_empty() {
            return None;
        }
        let keyword = !is_python_no_behavior_line_at(bare, false);
        if keyword && !is_literal_keyword_argument(bare) {
            return None;
        }
        keyword
    };
    // A keyword line's statement drops each line's own `# comment`, so a
    // comment after the closing `)` does not hide the call.
    let raw = if keyword {
        statement_lines_without_comments(&raw)?
    } else {
        raw
    };
    let lines: Vec<&str> = raw
        .iter()
        .enumerate()
        .map(|(offset, text)| {
            if continuation
                .join_lines
                .binary_search(&(open + offset))
                .is_ok()
            {
                text.strip_suffix('\\').unwrap_or(text).trim()
            } else {
                text.trim()
            }
        })
        .collect();
    let joined = lines.join(" ");
    // A keyword line inside a `def` or `class` header is a parameter default
    // or class keyword, not a call argument: it keeps its own reading, so a
    // different default's imported call does not limit it.
    if keyword
        && ["def ", "async def ", "class "]
            .iter()
            .any(|header| joined.starts_with(header))
    {
        return None;
    }
    (!lines.is_empty()).then_some(joined)
}

/// [`is_literal_keyword_argument`] for a whole physical line, with its
/// trailing comma and `# comment` removed as [`bare_string_statement_text`]
/// removes them.
pub(super) fn is_literal_keyword_argument_line(line_text: &str) -> bool {
    without_trailing_comment(line_text).is_some_and(|code| {
        let code = code.trim_end();
        is_literal_keyword_argument(code.strip_suffix(',').unwrap_or(code))
    })
}

/// `name=literal` alone (#16018): one keyword argument (or parameter default)
/// whose value is a number, string, `True`, `False` or `None`, as a
/// continuation line of a bracketed call spells it (`stacklevel=3`). On its own
/// it is no statement, so it takes the enclosing statement's probe shape, the
/// same shape the call has when written on one line.
fn is_literal_keyword_argument(text: &str) -> bool {
    use crate::analysis::language::python::rustpython_substrate::{Mode, Tok, lexer::lex};
    let Some(tokens) = lex(text.trim(), Mode::Module)
        .map(|result| result.ok().map(|(token, _)| token))
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    let tokens: Vec<_> = tokens
        .into_iter()
        .filter(|token| !matches!(token, Tok::Newline))
        .collect();
    let value = match tokens.as_slice() {
        [Tok::Name { .. }, Tok::Equal, value] => value,
        [Tok::Name { .. }, Tok::Equal, Tok::Minus | Tok::Plus, value]
            if matches!(value, Tok::Int { .. } | Tok::Float { .. }) =>
        {
            value
        }
        _ => return false,
    };
    matches!(
        value,
        Tok::Int { .. } | Tok::Float { .. } | Tok::True | Tok::False | Tok::None
    ) || matches!(value, Tok::String { kind, .. } if !kind.is_any_fstring())
}

/// The physical lines of one bracketed statement, each cut at the end of its
/// last code token, so `# comment`s drop out while a `#` inside a string
/// stays. The statement is lexed whole, because a single line may open a
/// bracket another line closes. `None` when the statement does not lex.
pub(super) fn statement_lines_without_comments<'a>(lines: &[&'a str]) -> Option<Vec<&'a str>> {
    use crate::analysis::language::python::rustpython_substrate::{Mode, Tok, lexer::lex};
    let text = lines.join("\n");
    let mut starts = Vec::with_capacity(lines.len());
    let mut offset = 0;
    for line in lines {
        starts.push(offset);
        offset += line.len() + 1;
    }
    let mut code_ends = vec![0_usize; lines.len()];
    for result in lex(&text, Mode::Module) {
        let (token, range) = result.ok()?;
        if matches!(
            token,
            Tok::Newline | Tok::Indent | Tok::Dedent | Tok::EndOfFile
        ) {
            continue;
        }
        let line_of = |at: usize| starts.partition_point(|start| *start <= at).checked_sub(1);
        let end = usize::from(range.end());
        let (first, last) = (
            line_of(usize::from(range.start()))?,
            line_of(end.checked_sub(1)?)?,
        );
        // A token spanning lines (a triple-quoted string) keeps every line it
        // starts or continues on whole.
        for index in first..last {
            if let (Some(code_end), Some(line)) = (code_ends.get_mut(index), lines.get(index)) {
                *code_end = line.len();
            }
        }
        let line_start = *starts.get(last)?;
        if let Some(code_end) = code_ends.get_mut(last) {
            *code_end = (*code_end).max(end - line_start);
        }
    }
    lines
        .iter()
        .zip(&code_ends)
        .map(|(line, end)| line.get(..*end))
        .collect()
}

/// `line_text` without its trailing `#` comment, cut at the end of the last
/// code token so a `#` inside a string stays. `None` when the line does not
/// lex on its own.
fn without_trailing_comment(line_text: &str) -> Option<&str> {
    use crate::analysis::language::python::rustpython_substrate::{Mode, Tok, lexer::lex};
    let trimmed = line_text.trim();
    let mut code_end = 0;
    for result in lex(trimmed, Mode::Module) {
        let (token, range) = result.ok()?;
        // The lexer drops comments, so the last non-newline token ends the code.
        if !matches!(token, Tok::Newline) {
            code_end = usize::from(range.end());
        }
    }
    trimmed.get(..code_end)
}

/// Whether `new` differs from `old` only in a trailing `#` comment or in
/// whitespace between tokens, so the statement runs identically (#10706).
/// Both lines are lexed and compared token by token with comments and line
/// breaks dropped (the lexer already skips comments) and spelled as written, which keeps a `#` inside a string a real edit. Fails closed
/// on a lex error (a line that is only part of a multi-line construct), on
/// differing indentation (the statement moved under or out of a block), and on
/// textually identical lines.
pub(super) fn is_comment_or_whitespace_only_change(old: &str, new: &str) -> bool {
    use crate::analysis::language::python::rustpython_substrate::{Mode, Tok, lexer::lex};
    let indent = |text: &str| text.len() - text.trim_start().len();
    if old == new || old.get(..indent(old)) != new.get(..indent(new)) {
        return false;
    }
    // Compare each token's source spelling, not its value, so a respelling
    // such as `0x1` -> `1` or a requoted string stays an edit.
    let tokens = |text: &str| -> Option<Vec<String>> {
        let text = text.trim();
        lex(text, Mode::Module)
            .filter(|result| !matches!(result, Ok((Tok::Newline, _))))
            .map(|result| {
                result.ok().and_then(|(_, range)| {
                    text.get(usize::from(range.start())..usize::from(range.end()))
                        .map(str::to_owned)
                })
            })
            .collect()
    };
    match (tokens(old), tokens(new)) {
        (Some(old), Some(new)) => !old.is_empty() && old == new,
        _ => false,
    }
}

#[cfg(test)]
thread_local! {
    /// Whole-file lexes by [`multi_line_string_line_ranges`] on this thread.
    pub(super) static STRING_LINE_SCANS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// One-based line spans of every string literal that crosses a line break
/// (triple-quoted strings, f-strings, a backslash-continued string), taken from
/// a lex of the whole `source`. A line inside one is string content, so a
/// spacing or `#` change on it changes the string's value. `None` when the
/// source does not lex, so the caller can fail closed (#10706).
pub(super) fn multi_line_string_line_ranges(
    source: &str,
) -> Option<Vec<std::ops::RangeInclusive<usize>>> {
    use rustpython_parser::{Mode, Tok, lexer::lex};
    #[cfg(test)]
    STRING_LINE_SCANS.set(STRING_LINE_SCANS.get() + 1);
    // One running count of line breaks, so a file with many strings is read
    // once.
    let (mut line, mut scanned) = (1usize, 0usize);
    crate::analysis::work_counts::record_python_text_read(source.len());
    let mut line_at = |offset: usize| {
        line += source
            .get(scanned..offset)
            .map_or(0, |gap| gap.matches('\n').count());
        scanned = scanned.max(offset);
        line
    };
    let mut spans = Vec::new();
    // The whole file, so the digit budget is asked here (#20754).
    if super::decimal_integer_budget::decimal_integer_budget_reason(source).is_some() {
        return None;
    }
    for result in lex(source, Mode::Module) {
        let (token, range) = result.ok()?;
        if matches!(token, Tok::String { .. }) {
            let start = line_at(usize::from(range.start()));
            let end = line_at(usize::from(range.end()));
            if start < end {
                spans.push(start..=end);
            }
        }
    }
    Some(spans)
}

/// Whether `line` lies strictly between the opening and closing physical
/// lines of a multiline string literal. Delimiter lines that also hold
/// executable code stay false (#22316).
pub(super) fn line_is_strict_multiline_string_interior(source: &str, line: usize) -> Option<bool> {
    let ranges = shared_multi_line_string_line_ranges(source);
    let ranges = ranges.as_ref().as_ref()?;
    Some(ranges.iter().any(|span| {
        let start = *span.start();
        let end = *span.end();
        start < line && line < end
    }))
}

type StringLineRanges = Option<Vec<std::ops::RangeInclusive<usize>>>;

/// The last sources [`shared_multi_line_string_line_ranges`] lexed on this
/// thread, newest first, each with its answer.
struct StringLineRangesMemo {
    source: String,
    ranges: std::rc::Rc<StringLineRanges>,
}

/// One changed line asks about its file's new text and its old text, so two
/// sources are kept.
const STRING_LINE_RANGES_KEPT: usize = 2;

thread_local! {
    static STRING_LINE_RANGES_MEMO: std::cell::RefCell<Vec<StringLineRangesMemo>> =
        const { std::cell::RefCell::new(Vec::new()) };
    #[cfg(test)]
    static STRING_LINE_RANGE_LEXES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many whole-source lexes [`shared_multi_line_string_line_ranges`] has
/// run on this thread.
#[cfg(test)]
pub(super) fn string_line_range_lexes() -> usize {
    STRING_LINE_RANGE_LEXES.with(std::cell::Cell::get)
}

/// [`multi_line_string_line_ranges`] of `source`, lexed once for every line
/// of the same text: the per-line readers below ask about each changed line
/// of a file in turn, and a lex of the whole file per line made the cost the
/// file's length times its changed lines (#20592). The key is the whole
/// source text, so an answer is never given for another text.
fn shared_multi_line_string_line_ranges(source: &str) -> std::rc::Rc<StringLineRanges> {
    STRING_LINE_RANGES_MEMO.with(|memo| {
        let mut memo = memo.borrow_mut();
        if let Some(at) = memo.iter().position(|kept| kept.source == source) {
            let kept = memo.remove(at);
            let ranges = kept.ranges.clone();
            memo.insert(0, kept);
            return ranges;
        }
        #[cfg(test)]
        STRING_LINE_RANGE_LEXES.with(|lexes| lexes.set(lexes.get() + 1));
        let ranges = std::rc::Rc::new(multi_line_string_line_ranges(source));
        memo.truncate(STRING_LINE_RANGES_KEPT - 1);
        memo.insert(
            0,
            StringLineRangesMemo {
                source: source.to_string(),
                ranges: ranges.clone(),
            },
        );
        ranges
    })
}

/// Boundary readers abstain on a diff line only when the new or paired old
/// physical line is strict multiline-string interior content.
pub(super) fn boundary_readers_abstain_multiline_string(
    new_source: &str,
    new_line: usize,
    old_source: Option<&str>,
    old_line: Option<usize>,
) -> bool {
    let new_abstain =
        line_is_strict_multiline_string_interior(new_source, new_line).unwrap_or(false);
    let old_abstain = old_line.zip(old_source).is_some_and(|(line, source)| {
        line_is_strict_multiline_string_interior(source, line).unwrap_or(false)
    });
    new_abstain || old_abstain
}

fn expr_strict_multiline_interior_line(source: &SourceText<'_>, expr: &Expr, line: usize) -> bool {
    let start = line_for_range_start(source, expr.range());
    let end = line_for_range_end(source, expr.range());
    if start >= end || !(start < line && line < end) {
        return false;
    }
    match expr {
        Expr::JoinedStr(_) => true,
        Expr::Constant(constant) => match &constant.value {
            Constant::Str(text) => text.contains('\n'),
            Constant::Bytes(bytes) => bytes.contains(&b'\n'),
            _ => false,
        },
        _ => false,
    }
}

/// Whether a returned expression carries a multiline string whose strict
/// interior includes `line`. Tuple/list/ternary wrappers are followed; call
/// arguments are not (#22316).
fn returned_expr_covers_multiline_string_interior(
    source: &SourceText<'_>,
    expr: &Expr,
    line: usize,
) -> bool {
    match expr {
        Expr::Constant(_) | Expr::JoinedStr(_) => {
            expr_strict_multiline_interior_line(source, expr, line)
        }
        Expr::Tuple(tuple) => tuple
            .elts
            .iter()
            .any(|element| returned_expr_covers_multiline_string_interior(source, element, line)),
        Expr::List(list) => list
            .elts
            .iter()
            .any(|element| returned_expr_covers_multiline_string_interior(source, element, line)),
        Expr::IfExp(expression) => {
            returned_expr_covers_multiline_string_interior(source, &expression.body, line)
                || returned_expr_covers_multiline_string_interior(source, &expression.orelse, line)
        }
        _ => false,
    }
}

fn return_statements_cover_multiline_string_interior(
    source: &SourceText<'_>,
    statements: &[Stmt],
    line: usize,
) -> bool {
    statements.iter().any(|statement| match statement {
        Stmt::Return(returned) => returned.value.as_ref().is_some_and(|value| {
            returned_expr_covers_multiline_string_interior(source, value, line)
        }),
        Stmt::If(guard) => {
            return_statements_cover_multiline_string_interior(source, &guard.body, line)
                || return_statements_cover_multiline_string_interior(source, &guard.orelse, line)
        }
        Stmt::FunctionDef(function) => {
            return_statements_cover_multiline_string_interior(source, &function.body, line)
        }
        Stmt::AsyncFunctionDef(function) => {
            return_statements_cover_multiline_string_interior(source, &function.body, line)
        }
        Stmt::ClassDef(class) => {
            return_statements_cover_multiline_string_interior(source, &class.body, line)
        }
        _ => false,
    })
}

/// True when `line` is strict interior of a multiline literal that is a
/// `return` value (`return`, `if c: return`, parenthesized/ternary wrappers).
/// `yield`, lambdas and assigned literals (`text = '''`; `return text`) are
/// out of contract and stay conservatively unreturned. The statement walk
/// does not enter `try`/`with`/`for`/`while`/`match` bodies; backslash-continued
/// single-quoted strings without an embedded newline stay outside the contract.
pub(super) fn strict_multiline_string_interior_is_returned_literal(
    source: &str,
    line: usize,
) -> Option<bool> {
    if !line_is_strict_multiline_string_interior(source, line)? {
        return Some(false);
    }
    let Ok(Mod::Module(module)) =
        parse_module_result(Path::new("multiline_return_literal.py"), source)
    else {
        return None;
    };
    let indexed = SourceText::new(source);
    Some(return_statements_cover_multiline_string_interior(
        &indexed,
        &module.body,
        line,
    ))
}

/// Returned-literal interior on every strict-interior side that drives boundary
/// abstention (#22316).
pub(super) fn multiline_string_return_literal_interior(
    new_source: &str,
    new_line: usize,
    old_source: Option<&str>,
    old_line: Option<usize>,
) -> Option<bool> {
    let new_interior =
        line_is_strict_multiline_string_interior(new_source, new_line).unwrap_or(false);
    let old_interior = old_line.zip(old_source).is_some_and(|(line, source)| {
        line_is_strict_multiline_string_interior(source, line).unwrap_or(false)
    });
    if !new_interior && !old_interior {
        return Some(false);
    }
    if new_interior && !strict_multiline_string_interior_is_returned_literal(new_source, new_line)?
    {
        return Some(false);
    }
    if old_interior
        && let Some((line, source)) = old_line.zip(old_source)
        && !strict_multiline_string_interior_is_returned_literal(source, line)?
    {
        return Some(false);
    }
    Some(true)
}

/// A line that only opens, continues, or closes a block or bracket and holds
/// no expression of its own: `)`, `):`, `],`, `}`, `else:`, `try:`,
/// `finally:`. Structural is not ignorable: a lone inserted `else:` or `try:`
/// changes behavior. The diff producer skips such a line only when its
/// contiguous added run also holds a behavioral line (Rust #4216 row 5).
pub(super) fn is_python_structural_line(line: &str) -> bool {
    let code = line.split('#').next().unwrap_or_default();
    let rest = code
        .trim_matches(|ch: char| matches!(ch, ')' | ']' | '}' | ',' | ':') || ch.is_whitespace());
    rest.is_empty() || matches!(rest, "else" | "try" | "finally")
}

/// Whether a line begins an `import` / `from ... import` statement.
pub(super) fn is_python_import_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with("import ") || (trimmed.starts_with("from ") && trimmed.contains(" import"))
}

/// Import statement line ranges of the candidate file and of the base file,
/// so a continuation row of a parenthesized import (`    normalize,`) is read
/// as part of its import.
pub(super) struct ImportLines<'a> {
    pub(super) added: &'a [std::ops::RangeInclusive<usize>],
    pub(super) removed: &'a [std::ops::RangeInclusive<usize>],
}

/// Drops from `counterparts` the pairs of an added run that holds no code:
/// every line of the run is comment-only, blank, or part of an `import`
/// statement.
/// Such a run replaced nothing. A removed line the diff pairs with one of
/// its comment or blank lines was deleted, so it keeps its own base-side
/// record instead of lending its probe shape to the comment text; so does a
/// removed line an added `import` stands on, unless it was an import itself
/// (an import that replaces an import re-points a name). A comment or blank
/// added line in a run with code replaced nothing either when every code
/// line of the run has its own counterpart and the removed line was not
/// folded into them (#16011): its pair is dropped too, so the removed line is
/// not hidden behind a line that carries no probe. A line inside a multi-line string is content, not a
/// comment; with no `string_lines` (an unreadable or unlexable file) every
/// pair is kept.
pub(super) fn unpair_runs_without_code(
    changed: &super::ChangedFile,
    string_lines: Option<&[std::ops::RangeInclusive<usize>]>,
    imports: ImportLines<'_>,
    counterparts: &mut std::collections::BTreeMap<usize, &ChangedLine>,
) {
    let Some(string_lines) = string_lines else {
        return;
    };
    if counterparts.is_empty() {
        return;
    }
    let is_comment_or_blank = |text: &str| {
        let trimmed = text.trim();
        trimmed.is_empty() || trimmed.starts_with('#')
    };
    let codeless = changed.added_lines_in_quiet_runs(|added| {
        !super::line_is_in_ranges(added.line, string_lines)
            && (is_comment_or_blank(&added.text)
                || is_python_import_line(&added.text)
                || super::line_is_in_ranges(added.line, imports.added))
    });
    let comment_or_blank: std::collections::BTreeSet<usize> = changed
        .added_lines
        .iter()
        .filter(|added| {
            !super::line_is_in_ranges(added.line, string_lines) && is_comment_or_blank(&added.text)
        })
        .map(|added| added.line)
        .collect();
    // A comment pair in a run with code is dropped only when every code line
    // of the run already has its own counterpart and the removed line was not
    // folded into that code; otherwise the run's code carries the rewrite.
    let quiet = |added: &ChangedLine| {
        comment_or_blank.contains(&added.line)
            || (!super::line_is_in_ranges(added.line, string_lines)
                && is_python_structural_line(&added.text))
            || is_python_import_line(&added.text)
            || super::line_is_in_ranges(added.line, imports.added)
    };
    let added_at: std::collections::BTreeMap<usize, &ChangedLine> = changed
        .added_lines
        .iter()
        .map(|added| (added.line, added))
        .collect();
    // The code lines of the added run around `line`.
    let run_code = |line: usize| -> Vec<&ChangedLine> {
        let mut start = line;
        while start > 0 && added_at.contains_key(&(start - 1)) {
            start -= 1;
        }
        (start..)
            .map_while(|index| added_at.get(&index).copied())
            .filter(|added| !quiet(added))
            .collect()
    };
    let replaced_nothing: std::collections::BTreeSet<usize> = comment_or_blank
        .iter()
        .copied()
        .filter(|line| {
            let Some(removed) = counterparts.get(line) else {
                return false;
            };
            let code = run_code(*line);
            !code.is_empty()
                && code
                    .iter()
                    .all(|added| counterparts.contains_key(&added.line))
                && !folded_into(&removed.text, &code)
        })
        .collect();
    counterparts.retain(|added_line, removed| {
        if replaced_nothing.contains(added_line)
            || (codeless.contains(added_line) && comment_or_blank.contains(added_line))
        {
            return false;
        }
        !codeless.contains(added_line)
            || is_python_import_line(&removed.text)
            || super::line_is_in_ranges(removed.line, imports.removed)
    });
}

/// Whether every name and number of `removed` appears among the code lines
/// of an added run: the removed statement was folded into them
/// (`x = min(x * 2, CAP)` into `return max(min(x * 2, CAP), 0)`), not deleted.
/// Names and numbers are read with the Python lexer, so string and comment
/// text is neither a name nor a cut point. A removed line with no name or
/// number is never read as folded; a line the lexer refuses on its own keeps
/// the pairing.
fn folded_into(removed: &str, code: &[&ChangedLine]) -> bool {
    let Some(removed_words) = names_and_numbers(removed) else {
        return true;
    };
    let mut added_words = std::collections::BTreeSet::new();
    for added in code {
        let Some(words) = names_and_numbers(&added.text) else {
            return true;
        };
        added_words.extend(words);
    }
    !removed_words.is_empty() && removed_words.is_subset(&added_words)
}

/// The name and number tokens of one line, as spelled; None when the trimmed
/// line does not lex on its own.
fn names_and_numbers(line: &str) -> Option<std::collections::BTreeSet<String>> {
    use crate::analysis::language::python::rustpython_substrate::{Mode, Tok, lexer::lex};
    let text = line.trim();
    let mut words = std::collections::BTreeSet::new();
    for result in lex(text, Mode::Module) {
        let (tok, range) = result.ok()?;
        if matches!(
            tok,
            Tok::Name { .. } | Tok::Int { .. } | Tok::Float { .. } | Tok::Complex { .. }
        ) {
            words.insert(
                text.get(range.start().into()..range.end().into())?
                    .to_string(),
            );
        }
    }
    Some(words)
}

/// For each added line, whether it is `quiet` (no behavior, structural, or an
/// import) AND its contiguous added run (consecutive new-side lines) holds at
/// least one line that is not quiet. Such a line never carries a probe: the
/// run's behavioral lines carry the change. A run made only of quiet lines is
/// left to the classifier, so code replaced by a comment or docstring stays
/// analyzed.
pub(super) fn python_quiet_lines_covered_by_run(
    lines: &[ChangedLine],
    quiet: impl Fn(&ChangedLine) -> bool,
) -> Vec<bool> {
    let mut order = (0..lines.len()).collect::<Vec<_>>();
    order.sort_by_key(|&index| lines[index].line);
    let quiet_by_index = lines.iter().map(&quiet).collect::<Vec<_>>();
    let mut covered = vec![false; lines.len()];
    let mut run_start = 0;
    while run_start < order.len() {
        let mut run_end = run_start + 1;
        while run_end < order.len()
            && lines[order[run_end - 1]].line.checked_add(1) == Some(lines[order[run_end]].line)
        {
            run_end += 1;
        }
        let run = &order[run_start..run_end];
        if run.iter().any(|&index| !quiet_by_index[index]) {
            for &index in run {
                covered[index] = quiet_by_index[index];
            }
        }
        run_start = run_end;
    }
    covered
}

/// Whether `trimmed` (already whitespace-trimmed) is exactly one Python string
/// literal with nothing of significance after it — a docstring or standalone
/// string expression statement. An `f`/`F` prefix is rejected because a bare
/// f-string can have side effects through embedded expressions; an identity-bearing
/// prefix is only recognized when it is immediately followed by a quote (an
/// assignment like `result = "x"` has a separating space and is never matched).
fn is_bare_string_literal_statement(trimmed: &str) -> bool {
    let bytes = trimmed.as_bytes();
    let mut idx = 0;
    // Optional string prefix (at most two letters, e.g. `r`, `b`, `rb`, `br`, `u`).
    // `f`/`F` is deliberately absent so formatted strings fall through to `false`.
    while idx < 2
        && idx < bytes.len()
        && matches!(bytes[idx], b'r' | b'R' | b'b' | b'B' | b'u' | b'U')
    {
        idx += 1;
    }
    let rest = &trimmed[idx..];
    let rest_bytes = rest.as_bytes();
    let quote = match rest_bytes.first() {
        Some(&b'"') => b'"',
        Some(&b'\'') => b'\'',
        _ => return false,
    };
    let triple = rest_bytes.len() >= 3 && rest_bytes[1] == quote && rest_bytes[2] == quote;
    if triple {
        let body = &rest[3..];
        let close = [quote as char, quote as char, quote as char]
            .iter()
            .collect::<String>();
        match body.find(&close) {
            Some(pos) => body[pos + 3..].trim().is_empty(),
            None => false,
        }
    } else {
        let mut escaped = false;
        for (offset, ch) in rest.char_indices().skip(1) {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
                continue;
            }
            if ch as u32 == u32::from(quote) {
                return rest[offset + 1..].trim().is_empty();
            }
        }
        false
    }
}

/// The runtime-significant skeleton of a `def` header, used to decide whether a
/// change touches ONLY annotations (#1289). It deliberately EXCLUDES every
/// annotation (parameter and return) and INCLUDES everything that affects runtime
/// dispatch: async-ness, function name, ordered parameter names, default-value
/// source text, the positional-only / keyword-only group sizes, and the
/// `*args`/`**kwargs` names. Two headers with equal skeletons differ only in
/// annotations.
pub(super) type DefSignatureSkeleton = (
    bool,                          // is_async
    String,                        // function name
    usize,                         // positional-only count
    usize,                         // keyword-only count
    Vec<(String, Option<String>)>, // ordered (param name, default-value source)
    Option<String>,                // *args name
    Option<String>,                // **kwargs name
);

/// Whether a one-line `def` / `async def` header names a parameter default.
pub(crate) fn def_line_has_parameter_default(line: &str) -> bool {
    def_signature_skeleton(line).is_some_and(|(_, _, _, _, params, _, _)| {
        params.iter().any(|(_, default)| default.is_some())
    })
}

pub(super) fn def_signature_skeleton(line: &str) -> Option<DefSignatureSkeleton> {
    let trimmed = line.trim_start();
    if !(trimmed.starts_with("def ") || trimmed.starts_with("async def ")) {
        return None;
    }
    // Synthesize a parseable statement: a `def` header alone is not a module.
    let snippet = format!("{trimmed}\n    pass\n");
    let Ok(Mod::Module(module)) =
        parse_module_result(Path::new("annotation_only_probe.py"), &snippet)
    else {
        return None;
    };
    let (is_async, name, args) = module.body.iter().find_map(|stmt| match stmt {
        Stmt::FunctionDef(f) => Some((false, f.name.to_string(), &f.args)),
        Stmt::AsyncFunctionDef(f) => Some((true, f.name.to_string(), &f.args)),
        _ => None,
    })?;
    Some(signature_skeleton(&snippet, is_async, &name, args))
}

/// The skeleton of a parsed header; `source` is the text its nodes point into.
pub(super) fn signature_skeleton(
    source: &str,
    is_async: bool,
    name: &str,
    args: &Arguments,
) -> DefSignatureSkeleton {
    let slice = |expr: &Expr| -> String {
        let range = expr.range();
        source
            .get(usize::from(range.start())..usize::from(range.end()))
            .unwrap_or_default()
            .to_string()
    };
    let mut params: Vec<(String, Option<String>)> = Vec::new();
    for arg in args
        .posonlyargs
        .iter()
        .chain(args.args.iter())
        .chain(args.kwonlyargs.iter())
    {
        let default = arg.default.as_ref().map(|expr| slice(expr));
        params.push((arg.def.arg.to_string(), default));
    }
    (
        is_async,
        name.to_string(),
        args.posonlyargs.len(),
        args.kwonlyargs.len(),
        params,
        args.vararg.as_ref().map(|arg| arg.arg.to_string()),
        args.kwarg.as_ref().map(|arg| arg.arg.to_string()),
    )
}

/// Legacy `class` header base list: no bases (`class X:` / `class X():`) or a
/// sole bare `object` base (`class X(object):`). Anything else fails closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LegacyClassBaseShape {
    NoBases,
    SoleObject,
}

fn legacy_class_header_shape(line: &str) -> Option<(String, LegacyClassBaseShape)> {
    if line.contains('\n') {
        return None;
    }
    let trimmed = line.trim_start();
    if !trimmed.starts_with("class ") {
        return None;
    }
    let snippet = format!("{trimmed}\n    pass\n");
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("object_base_probe.py"), &snippet)
    else {
        return None;
    };
    let class = module.body.iter().find_map(|stmt| match stmt {
        Stmt::ClassDef(class) => Some(class),
        _ => None,
    })?;
    if !class.decorator_list.is_empty() || !class.keywords.is_empty() {
        return None;
    }
    let shape = match class.bases.as_slice() {
        [] => LegacyClassBaseShape::NoBases,
        [Expr::Name(name)] if name.id.as_str() == "object" => LegacyClassBaseShape::SoleObject,
        _ => return None,
    };
    // PEP 695 type parameters (`class A[T]:`) are part of the header's meaning:
    // they ride in the name key so `A[T]` against `A[U]` is a different class.
    let type_params: Vec<&str> = class
        .type_params
        .iter()
        .map(|param| {
            snippet
                .get(usize::from(param.range().start())..usize::from(param.range().end()))
                .unwrap_or_default()
        })
        .collect();
    let name = if type_params.is_empty() {
        class.name.to_string()
    } else {
        format!("{}[{}]", class.name, type_params.join(", "))
    };
    Some((name, shape))
}

/// Whether a single-line `class` header change only adds or removes the legacy
/// no-op `object` base (`class X(object):` ↔ `class X:` / `class X():`). Closed
/// allow-list for #11888; anything else (another base, multiple bases, metaclass,
/// decorators, or a renamed class) returns false.
fn is_object_base_only_class_change(old_line: &str, new_line: &str) -> bool {
    if old_line.trim() == new_line.trim() {
        return false;
    }
    if empty_parens_class_header_only_change(old_line, new_line) {
        return true;
    }
    let Some((old_name, old_shape)) = legacy_class_header_shape(old_line) else {
        return false;
    };
    let Some((new_name, new_shape)) = legacy_class_header_shape(new_line) else {
        return false;
    };
    if old_name != new_name {
        return false;
    }
    matches!(
        (old_shape, new_shape),
        (
            LegacyClassBaseShape::NoBases,
            LegacyClassBaseShape::SoleObject
        ) | (
            LegacyClassBaseShape::SoleObject,
            LegacyClassBaseShape::NoBases
        )
    )
}

/// `class Name():` ↔ `class Name:` with no bases, decorators, or keywords.
fn empty_parens_class_header_only_change(old_line: &str, new_line: &str) -> bool {
    let Some((old_name, old_shape)) = legacy_class_header_shape(old_line) else {
        return false;
    };
    let Some((new_name, new_shape)) = legacy_class_header_shape(new_line) else {
        return false;
    };
    if old_name != new_name
        || old_shape != LegacyClassBaseShape::NoBases
        || new_shape != LegacyClassBaseShape::NoBases
    {
        return false;
    }
    let uses_empty_parens = |line: &str, name: &str| {
        line.trim()
            .strip_prefix(&format!("class {name}"))
            .is_some_and(|rest| rest.trim_start().starts_with("():"))
    };
    uses_empty_parens(old_line, &old_name) != uses_empty_parens(new_line, &new_name)
}

/// Whether the `def`-header change modifies ONLY type annotations, leaving the
/// callable's runtime signature unchanged. Python does not enforce annotations at
/// runtime, so such a change has no behavior delta (#1289). Fails closed: returns
/// false when either line is not a parseable `def` header, when the lines are
/// identical, or when anything beyond an annotation differs (e.g. a default-value
/// change, an added/removed/renamed/reordered parameter, a `/`/`*` marker move, or
/// an async-ness change).
///
/// Also treats a legacy `object`-base-only `class` header edit as non-behavioral
/// (#11888) via [`is_object_base_only_class_change`].
pub(super) fn is_annotation_only_def_change(old_line: &str, new_line: &str) -> bool {
    if is_object_base_only_class_change(old_line, new_line) {
        return true;
    }
    if old_line.trim() == new_line.trim() {
        return false;
    }
    match (
        def_signature_skeleton(old_line),
        def_signature_skeleton(new_line),
    ) {
        (Some(old), Some(new)) => old == new,
        _ => false,
    }
}

/// Whether a paired edit of one line of a multi-line `def` header changes
/// only a type annotation (#20545), the multi-line counterpart of
/// [`is_annotation_only_def_change`]. The line is read as the whole parameter
/// list of a synthetic header (`value: float | str,`), or as its closing line
/// (`) -> str:`), and the two runtime signature skeletons must be equal: the
/// same names in the same order with the same default sources and markers.
/// Fails closed on a comment, on a line that does not parse that way and on
/// any difference beyond an annotation. The caller establishes that the line
/// sits directly in the header's parameter list
/// ([`line_is_direct_header_parameter`]).
pub(super) fn is_annotation_only_header_line_change(old_line: &str, new_line: &str) -> bool {
    let (old, new) = (old_line.trim(), new_line.trim());
    if old == new || old.contains('#') || new.contains('#') {
        return false;
    }
    if old.starts_with(')') != new.starts_with(')') {
        return false;
    }
    let skeleton = |text: &str| {
        let header = if text.starts_with(')') {
            format!("def header_probe({text}")
        } else {
            format!("def header_probe({text}):")
        };
        def_signature_skeleton(&header)
    };
    match (skeleton(old), skeleton(new)) {
        (Some(old), Some(new)) => old == new,
        _ => false,
    }
}

/// Whether `line` (1-based) is a line of the parameter list of the `def`
/// header that opens on `def_line`, at bracket depth one: a parameter of the
/// function itself or the header's closing line, not a line nested inside a
/// default value or an annotation subscript that spans lines. `false` when
/// the scan meets a string left open or a triple-quoted string.
pub(super) fn line_is_direct_header_parameter(source: &str, def_line: usize, line: usize) -> bool {
    let (Some(first), true) = (def_line.checked_sub(1), line > def_line) else {
        return false;
    };
    let mut depth: i32 = 0;
    let mut triple: Option<char> = None;
    for text in source.lines().skip(first).take(line - def_line) {
        let (_, open_quote) = header_line_code_scan(text, &mut depth, &mut triple);
        if open_quote || triple.is_some() {
            return false;
        }
    }
    depth == 1
}

/// Whether `line` (1-based) sits inside the multi-line `def` header that
/// starts at or after `owner_start_line` in `source`, and its text only names
/// parameters or opens/closes the header: `self,`, `key: int,`, `*args,`,
/// `*,`, `def __setitem__(`, `):`, `) -> bool:`. Such a line has no runtime
/// behavior of its own for a test to discriminate; a parameter default
/// (`key=None,`) or any call or expression keeps its probe.
#[cfg(test)]
pub(super) fn is_structural_def_header_line(
    source: &str,
    owner_start_line: usize,
    line: usize,
) -> bool {
    let Some(text) = source.lines().nth(line.wrapping_sub(1)) else {
        return false;
    };
    if !is_structural_def_header_text(text) {
        return false;
    }
    let Some((def_line, header_end)) = multi_line_def_header_span(source, owner_start_line) else {
        return false;
    };
    (def_line..=header_end).contains(&line)
}

/// Text-only half of `is_structural_def_header_line`; also used to require
/// that a paired old line was structural too.
pub(super) fn is_structural_def_header_text(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.contains('#') {
        return false;
    }
    if matches!(trimmed, "*" | "*," | "/" | "/,") {
        return true;
    }
    if let Some(rest) = trimmed.strip_prefix(')') {
        let rest = rest.trim();
        if matches!(rest, "" | ":" | ",") {
            return true;
        }
        return rest
            .strip_prefix("->")
            .and_then(|ret| ret.trim().strip_suffix(':'))
            .is_some_and(|ret| is_inert_annotation(ret.trim()));
    }
    let header = trimmed.strip_prefix("async ").unwrap_or(trimmed);
    if let Some(name) = header
        .strip_prefix("def ")
        .and_then(|rest| rest.trim().strip_suffix('('))
    {
        return is_simple_python_identifier(name.trim());
    }
    let param = trimmed.strip_suffix(',').unwrap_or(trimmed).trim();
    let param = param
        .strip_prefix("**")
        .or_else(|| param.strip_prefix('*'))
        .unwrap_or(param);
    match param.split_once(':') {
        Some((name, annotation)) => {
            is_simple_python_identifier(name.trim()) && is_inert_annotation(annotation.trim())
        }
        None => is_simple_python_identifier(param),
    }
}

/// A plain type expression: names, attributes, subscripts, `|` unions,
/// `None`, and string forward references. No call, default, or operator that
/// could run code when Python evaluates the annotation.
fn is_inert_annotation(annotation: &str) -> bool {
    !annotation.is_empty()
        && annotation.chars().all(|ch| {
            crate::analysis::is_name_letter(ch)
                || matches!(ch, '_' | '.' | '[' | ']' | ',' | ' ' | '|' | '"' | '\'')
        })
}

/// The 1-based `(def line, header end line)` of the first `def` at or after
/// `owner_start_line` when its header spans more than one line. The header
/// ends on the first line whose brackets balance; if that line does not end
/// in `:` (comments aside) the shape is not understood and there is no span,
/// so a span never reaches into the body.
pub(super) fn multi_line_def_header_span(
    source: &str,
    owner_start_line: usize,
) -> Option<(usize, usize)> {
    let first = owner_start_line.checked_sub(1)?;
    let mut lines = source.lines().enumerate().skip(first);
    let (def_index, def_text) = lines.by_ref().take(64).find(|(_, text)| {
        let trimmed = text.trim_start();
        trimmed.starts_with("def ") || trimmed.starts_with("async def ")
    })?;
    let mut depth: i32 = 0;
    let mut triple: Option<char> = None;
    for (index, text) in std::iter::once((def_index, def_text)).chain(lines.take(255)) {
        let (last, open_quote) = header_line_code_scan(text, &mut depth, &mut triple);
        // A one-quote string left open at the end of a line (a `\`
        // continuation or a shape not understood) gives no span.
        if open_quote {
            return None;
        }
        if depth <= 0 && triple.is_none() {
            return (index > def_index && last == Some(':')).then_some((def_index + 1, index + 1));
        }
    }
    None
}

/// Scans one header line's code for [`multi_line_def_header_span`]: brackets
/// inside string literals and text after a `#` comment do not count (#15292),
/// since a credit-affecting caller must never read a span into the body.
/// Updates `depth` and the open triple-quote state carried across lines and
/// returns the last non-whitespace code character and whether a one-quote
/// string is still open at the end of the line.
fn header_line_code_scan(
    text: &str,
    depth: &mut i32,
    triple: &mut Option<char>,
) -> (Option<char>, bool) {
    let chars: Vec<char> = text.chars().collect();
    let mut last = None;
    let mut quote: Option<char> = None;
    let mut index = 0;
    while let Some(&ch) = chars.get(index) {
        let is_triple =
            |q: char| chars.get(index + 1) == Some(&q) && chars.get(index + 2) == Some(&q);
        if let Some(open) = *triple {
            if ch == '\\' {
                index += 2;
            } else if ch == open && is_triple(open) {
                *triple = None;
                last = Some(open);
                index += 3;
            } else {
                index += 1;
            }
            continue;
        }
        if let Some(open) = quote {
            if ch == '\\' {
                index += 2;
                continue;
            }
            if ch == open {
                quote = None;
                last = Some(open);
            }
            index += 1;
            continue;
        }
        match ch {
            '\'' | '"' if is_triple(ch) => {
                *triple = Some(ch);
                index += 3;
                continue;
            }
            '\'' | '"' => quote = Some(ch),
            '#' => break,
            '(' | '[' | '{' => *depth += 1,
            ')' | ']' | '}' => *depth -= 1,
            _ => {}
        }
        if !ch.is_whitespace() {
            last = Some(ch);
        }
        index += 1;
    }
    (last, quote.is_some())
}

/// Whether `line` is a complete one-line `def` header with no default values:
/// a header alone, carrying no behavior of its own. Fails closed on a one-line
/// `def f(x): return x` (the synthesized body does not parse), a multi-line
/// header, and any parameter default (a default value is runtime behavior).
pub(super) fn is_new_def_header_without_defaults(line: &str) -> bool {
    def_signature_skeleton(line).is_some_and(|(_, _, _, _, params, _, _)| {
        params.iter().all(|(_, default)| default.is_none())
    }) && def_annotations_are_inert(line)
}

/// Whether every parameter and return annotation on a `def` header is a plain
/// type expression (names, attributes, subscripts, literals, tuples/lists and
/// `|` unions of those). Without postponed evaluation, Python evaluates
/// annotations when it defines the function, so `def f(x: record_event()):`
/// runs `record_event()` at definition time; such a header keeps its probe.
/// Fails closed on anything unparseable.
fn def_annotations_are_inert(line: &str) -> bool {
    let snippet = format!("{}\n    pass\n", line.trim_start());
    let Ok(Mod::Module(module)) =
        parse_module_result(Path::new("annotation_only_probe.py"), &snippet)
    else {
        return false;
    };
    let Some((args, returns)) = module.body.iter().find_map(|stmt| match stmt {
        Stmt::FunctionDef(f) => Some((&f.args, &f.returns)),
        Stmt::AsyncFunctionDef(f) => Some((&f.args, &f.returns)),
        _ => None,
    }) else {
        return false;
    };
    let annotations = args
        .posonlyargs
        .iter()
        .chain(args.args.iter())
        .chain(args.kwonlyargs.iter())
        .filter_map(|arg| arg.def.annotation.as_deref())
        .chain(
            args.vararg
                .iter()
                .filter_map(|arg| arg.annotation.as_deref()),
        )
        .chain(
            args.kwarg
                .iter()
                .filter_map(|arg| arg.annotation.as_deref()),
        )
        .chain(returns.as_deref());
    annotations.into_iter().all(is_inert_type_expression)
}

fn is_inert_type_expression(expr: &Expr) -> bool {
    match expr {
        Expr::Name(_) | Expr::Constant(_) => true,
        Expr::Attribute(attribute) => is_inert_type_expression(&attribute.value),
        Expr::Subscript(subscript) => {
            is_inert_type_expression(&subscript.value) && is_inert_type_expression(&subscript.slice)
        }
        Expr::Tuple(tuple) => tuple.elts.iter().all(is_inert_type_expression),
        Expr::List(list) => list.elts.iter().all(is_inert_type_expression),
        Expr::BinOp(binop) => {
            matches!(binop.op, rustpython_parser::ast::Operator::BitOr)
                && is_inert_type_expression(&binop.left)
                && is_inert_type_expression(&binop.right)
        }
        _ => false,
    }
}

/// The runtime-significant skeleton of a bare variable annotation line
/// (`x: int = 5` or `x: int`), used to decide whether a change touches ONLY the
/// annotation (#1289). Includes the target name and the optional value source
/// text; EXCLUDES the annotation. Two lines with equal skeletons differ only in
/// annotation, so a value/target change is NOT annotation-only. A simple-name
/// target only (`x`, not `obj.attr`); attribute annotations live inside class
/// bodies, which this suppression does not reach (it is module-scope only).
type VariableAnnotationSkeleton = (String, Option<String>); // (target name, value source)

fn variable_annotation_skeleton(line: &str, local: bool) -> Option<VariableAnnotationSkeleton> {
    let trimmed = line.trim();
    // Cheap reject: must contain a `:` before any `=` (or no `=` at all) and
    // start with an identifier char. This avoids parsing plain assignments.
    let name_end = trimmed.find(':').filter(|&idx| {
        trimmed[..idx]
            .chars()
            .all(|c| crate::analysis::is_name_letter(c) || c == '_')
    })?;
    if name_end == 0 {
        return None;
    }
    // Synthesize a parseable statement: an annotated assignment is a module body.
    let snippet = format!("{trimmed}\n");
    let Ok(Mod::Module(module)) =
        parse_module_result(Path::new("annotation_only_probe.py"), &snippet)
    else {
        return None;
    };
    // The line is one statement: after a `;` a second one could change with
    // nothing here to compare it (#23256).
    let [Stmt::AnnAssign(assign)] = module.body.as_slice() else {
        return None;
    };
    // A walrus, `yield`, `await` or call in the annotation is more than a
    // type: it can bind a name or change what the function is, even where
    // Python does not evaluate it.
    let inert = if local {
        is_unevaluated_type_expression(&assign.annotation)
    } else {
        is_inert_type_expression(&assign.annotation)
    };
    if !inert {
        return None;
    }
    // Simple-name target only; an attribute target (`obj.attr: int`) is not a
    // bare module-scope variable and is left to classify normally.
    let Expr::Name(target) = &*assign.target else {
        return None;
    };
    let slice = |expr: &Expr| -> String {
        let range = expr.range();
        snippet
            .get(usize::from(range.start())..usize::from(range.end()))
            .unwrap_or_default()
            .to_string()
    };
    let value = assign.value.as_deref().map(slice);
    Some((target.id.to_string(), value))
}

/// Whether a bare variable annotation change modifies ONLY the annotation,
/// leaving the runtime binding (target name and value) unchanged. Python does
/// not enforce annotations at runtime at module scope, so such a change has no
/// behavior delta (#1289). Fails closed: returns false when either line is not
/// a parseable bare-variable annotation, when the lines are identical, when
/// anything beyond the annotation differs (a value change, a target rename, an
/// added/removed value, or an attribute target), when the line holds a second
/// statement after a `;`, or when either annotation is more than names,
/// dotted names, constants, subscripts, tuples, lists and `|`.
pub(super) fn is_annotation_only_var_change(old_line: &str, new_line: &str) -> bool {
    annotation_only_var_change(old_line, new_line, false)
}

/// [`is_annotation_only_var_change`] for a line the caller has shown to be a
/// local of a function (#21137, the packaging `Pylock.select` instance).
/// Python never evaluates that annotation, so an operator in it is never
/// applied and `dict | None` to `dict & None` changes nothing; at module or
/// class level the same edit can raise. A walrus, `yield`, `await`, call,
/// `lambda` or comprehension still keeps its finding.
pub(super) fn is_annotation_only_local_change(old_line: &str, new_line: &str) -> bool {
    annotation_only_var_change(old_line, new_line, true)
}

fn annotation_only_var_change(old_line: &str, new_line: &str, local: bool) -> bool {
    if old_line.trim() == new_line.trim() {
        return false;
    }
    match (
        variable_annotation_skeleton(old_line, local),
        variable_annotation_skeleton(new_line, local),
    ) {
        (Some(old), Some(new)) => old == new,
        _ => false,
    }
}

/// [`is_inert_type_expression`] where nothing evaluates the annotation: any
/// binary or unary operator between inert parts.
fn is_unevaluated_type_expression(expr: &Expr) -> bool {
    match expr {
        Expr::Name(_) | Expr::Constant(_) => true,
        Expr::Attribute(attribute) => is_unevaluated_type_expression(&attribute.value),
        Expr::Subscript(subscript) => {
            is_unevaluated_type_expression(&subscript.value)
                && is_unevaluated_type_expression(&subscript.slice)
        }
        Expr::Tuple(tuple) => tuple.elts.iter().all(is_unevaluated_type_expression),
        Expr::List(list) => list.elts.iter().all(is_unevaluated_type_expression),
        Expr::BinOp(binop) => {
            is_unevaluated_type_expression(&binop.left)
                && is_unevaluated_type_expression(&binop.right)
        }
        Expr::UnaryOp(unary) => is_unevaluated_type_expression(&unary.operand),
        _ => false,
    }
}

/// Whether the 1-based `line` of `source` holds, as its first statement, an
/// annotated plain name that is a statement of a function body (#23256). The
/// file is parsed, so text inside a string, a bracket or a line continued
/// with `\` never counts, and a multi-line `def` header is read as one.
/// Python does not evaluate or store such an annotation. A class body written
/// inside a function does, so the nearest `def` or `class` around the
/// statement must be a `def`. A statement that runs past the line, an
/// attribute or subscript target, a `match` arm and a file that does not
/// parse all answer `false`.
pub(super) fn is_function_local_annotation_line(source: &str, line: usize) -> bool {
    let Some(index) = line.checked_sub(1) else {
        return false;
    };
    let mut start = 0;
    let mut own = None;
    for (at, text) in source.split_inclusive('\n').enumerate() {
        if at == index {
            own = Some(text);
            break;
        }
        start += text.len();
    }
    let Some(own) = own else {
        return false;
    };
    let first = start + (own.len() - own.trim_start().len());
    let end = start + own.len();
    let Ok(module) = super::module_parse::parse_module_shared(Path::new("<annotation>"), source)
    else {
        return false;
    };
    let Mod::Module(module) = &*module else {
        return false;
    };
    local_annotation_starts_at(&module.body, first, end, false)
}

/// The walk of [`is_function_local_annotation_line`]: `in_def` says whether
/// the nearest `def` or `class` around `statements` is a `def`.
fn local_annotation_starts_at(statements: &[Stmt], first: usize, end: usize, in_def: bool) -> bool {
    let Some(stmt) = statements.iter().find(|stmt| {
        let range = stmt.range();
        usize::from(range.start()) <= first && first < usize::from(range.end())
    }) else {
        return false;
    };
    let inside = |body: &[Stmt], in_def: bool| local_annotation_starts_at(body, first, end, in_def);
    match stmt {
        Stmt::AnnAssign(assign) => {
            in_def
                && usize::from(stmt.range().start()) == first
                && usize::from(stmt.range().end()) <= end
                && matches!(&*assign.target, Expr::Name(_))
        }
        Stmt::FunctionDef(def) => inside(&def.body, true),
        Stmt::AsyncFunctionDef(def) => inside(&def.body, true),
        Stmt::ClassDef(class) => inside(&class.body, false),
        Stmt::If(stmt) => inside(&stmt.body, in_def) || inside(&stmt.orelse, in_def),
        Stmt::For(stmt) => inside(&stmt.body, in_def) || inside(&stmt.orelse, in_def),
        Stmt::AsyncFor(stmt) => inside(&stmt.body, in_def) || inside(&stmt.orelse, in_def),
        Stmt::While(stmt) => inside(&stmt.body, in_def) || inside(&stmt.orelse, in_def),
        Stmt::With(stmt) => inside(&stmt.body, in_def),
        Stmt::AsyncWith(stmt) => inside(&stmt.body, in_def),
        Stmt::Try(stmt) => {
            inside(&stmt.body, in_def)
                || inside(&stmt.orelse, in_def)
                || inside(&stmt.finalbody, in_def)
                || stmt.handlers.iter().any(
                    |rustpython_parser::ast::ExceptHandler::ExceptHandler(handler)| {
                        inside(&handler.body, in_def)
                    },
                )
        }
        _ => false,
    }
}

/// A parameter whose default VALUE changed in a `def`-header diff, with the
/// position metadata needed to decide whether a call binds it.
pub(super) struct ChangedDefaultParam {
    pub(super) name: String,
    /// 0-based index in the full ordered parameter list (posonly ++ args ++ kwonly).
    pub(super) index: usize,
    /// Whether a positional argument at `index` can bind this parameter. False for
    /// a keyword-only parameter, which a positional argument can never reach.
    pub(super) positionally_bindable: bool,
    /// Whether a keyword argument can bind this parameter. False for a
    /// positional-only parameter: `f(a=5)` against `def f(a=1, /, **kw)` puts
    /// `a` in `kw` and leaves the default in place.
    pub(super) keyword_bindable: bool,
}

/// The parameters whose default VALUE changed between two `def` headers, when the
/// change is a PURE default-value change (value -> different value) and nothing
/// else about the runtime signature differs. Returns None — leaving classification
/// untouched — for a non-`def` line, an added/removed default (which changes
/// requiredness, not just a value), a renamed/reordered/added parameter, an
/// async-ness change, or a `*args`/`**kwargs` change, or when no default value
/// actually changed. Fails closed: anything it cannot prove is a pure
/// default-value change yields None.
pub(super) fn changed_default_value_params(
    old_line: &str,
    new_line: &str,
) -> Option<Vec<ChangedDefaultParam>> {
    let (old_async, old_name, old_pos, old_kw, old_params, old_va, old_kwa) =
        def_signature_skeleton(old_line)?;
    let (new_async, new_name, new_pos, new_kw, new_params, new_va, new_kwa) =
        def_signature_skeleton(new_line)?;
    if old_async != new_async
        || old_name != new_name
        || old_pos != new_pos
        || old_kw != new_kw
        || old_va != new_va
        || old_kwa != new_kwa
        || old_params.len() != new_params.len()
    {
        return None;
    }
    let positional_capacity = new_params.len().saturating_sub(new_kw);
    let mut changed = Vec::new();
    for (index, (old_param, new_param)) in old_params.iter().zip(new_params.iter()).enumerate() {
        if old_param.0 != new_param.0 {
            return None; // renamed / reordered parameter
        }
        match (&old_param.1, &new_param.1) {
            (Some(old_default), Some(new_default)) if old_default != new_default => {
                changed.push(ChangedDefaultParam {
                    name: new_param.0.clone(),
                    index,
                    positionally_bindable: index < positional_capacity,
                    keyword_bindable: index >= new_pos,
                });
            }
            (Some(_), Some(_)) | (None, None) => {}
            // Added or removed default changes requiredness, not just a value.
            (Some(_), None) | (None, Some(_)) => return None,
        }
    }
    (!changed.is_empty()).then_some(changed)
}

/// The argument shape of a single call: how many positional arguments precede any
/// keyword arguments, and the set of keyword-argument names.
pub(super) struct CallArgShape {
    pub(super) positional_count: usize,
    pub(super) keywords: Vec<String>,
}

impl CallArgShape {
    pub(super) fn binds(&self, param: &ChangedDefaultParam) -> bool {
        if param.keyword_bindable && self.keywords.iter().any(|name| name == &param.name) {
            return true;
        }
        param.positionally_bindable && param.index < self.positional_count
    }
}

/// Splits a call's argument-list text into top-level argument segments, respecting
/// quotes and nested brackets: `a, g(b, c), d=1` -> `["a", " g(b, c)", " d=1"]`.
pub(super) fn split_top_level_args(args: &str) -> Vec<&str> {
    let mut segments = Vec::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut depth = 0usize;
    let mut start = 0usize;
    for (idx, ch) in args.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if let Some(active) = quote {
            if ch == active {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                segments.push(&args[start..idx]);
                start = idx + ch.len_utf8();
            }
            _ => {}
        }
    }
    segments.push(&args[start..]);
    segments
}

/// The keyword-argument name of a single call-argument segment (`rate=0.2` ->
/// `Some("rate")`), or None when the segment is positional. Guards against
/// comparison operators (`x == 1`, `a != b`, `n <= 3`) so a positional boolean
/// expression is not misread as a keyword binding.
pub(super) fn call_segment_keyword_name(segment: &str) -> Option<&str> {
    let chars: Vec<(usize, char)> = segment.char_indices().collect();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut depth = 0usize;
    for (position, (idx, ch)) in chars.iter().copied().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if let Some(active) = quote {
            if ch == active {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '=' if depth == 0 => {
                let prev = position.checked_sub(1).map(|p| chars[p].1);
                let next = chars.get(position + 1).map(|(_, c)| *c);
                if matches!(prev, Some('=' | '!' | '<' | '>')) || next == Some('=') {
                    continue; // part of ==, !=, <=, >=
                }
                let field = segment[..idx].trim();
                return is_simple_python_identifier(field).then_some(field);
            }
            _ => {}
        }
    }
    None
}

/// Parses a call's argument-list text into a positional/keyword shape. Returns
/// None for any shape this conservative parser cannot fully account for — an
/// `*args` / `**kwargs` unpacking — so the caller fails open (keeps the existing
/// classification) rather than guessing a binding.
pub(super) fn analyze_call_args(args: &str) -> Option<CallArgShape> {
    let mut positional_count = 0usize;
    let mut keywords = Vec::new();
    for segment in split_top_level_args(args) {
        let trimmed = segment.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('*') {
            return None; // *args / **kwargs unpack: binding is undecidable
        }
        // A `#` inside an argument segment is an inline comment (legal in a
        // multi-line call). A comment can hide a `)` that `split_top_level_args`
        // already mis-counted, or carry text that inflates `positional_count`,
        // so the binding is ambiguous — fail open rather than risk a false-clean.
        if trimmed.contains('#') {
            return None;
        }
        match call_segment_keyword_name(trimmed) {
            Some(name) => keywords.push(name.to_string()),
            None => positional_count += 1,
        }
    }
    Some(CallArgShape {
        positional_count,
        keywords,
    })
}

/// The byte index of the `)` that closes the `(` at `open_idx`, respecting quotes
/// and nesting. None if unbalanced.
pub(super) fn matching_call_paren(text: &str, open_idx: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (offset, ch) in text[open_idx..].char_indices() {
        let idx = open_idx + offset;
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if let Some(active) = quote {
            if ch == active {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(idx);
                }
            }
            ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    None
}

/// The argument-list text of every direct free-function call to `name` in `body`
/// (`render(...)` but not `obj.render(...)` and not `renderer(...)`). Balanced-paren
/// aware; skips calls whose parentheses are unbalanced in the captured body text.
pub(super) fn free_function_call_arglists<'a>(body: &'a str, name: &str) -> Vec<&'a str> {
    call_arglists_with_offsets(body, name, false)
        .into_iter()
        .map(|(_, arglist)| arglist)
        .collect()
}

/// Every call to `name` in `body` with the byte offset of its name. With
/// `method_call` false only direct free calls count (`render(...)`, never
/// `obj.render(...)`); with `method_call` true only attribute calls count
/// (`obj.render(...)`, never a bare `render(...)`). Never matches a longer
/// identifier (`renderer(...)`) or a mention inside a comment or string.
pub(super) fn call_arglists_with_offsets<'a>(
    body: &'a str,
    name: &str,
    method_call: bool,
) -> Vec<(usize, &'a str)> {
    let mut arglists = Vec::new();
    if name.is_empty() {
        return arglists;
    }
    let mut search_from = 0usize;
    while let Some(rel) = body[search_from..].find(name) {
        let name_start = search_from + rel;
        let name_end = name_start + name.len();
        search_from = name_end;
        // Word boundary before the name: not part of a longer identifier. A
        // preceding `.` is an attribute access, which is the only accepted
        // form for a method call and a rejected form for a free call.
        let prev = body[..name_start].chars().next_back();
        if prev.is_some_and(|prev| prev == '_' || crate::analysis::is_name_letter(prev))
            || (prev == Some('.')) != method_call
        {
            continue;
        }
        // The match must be live code, not a mention inside a comment or a
        // string literal. A `# comment` or an unclosed quote on the same line
        // before the name means this occurrence is not an executable call; a
        // comment containing `)` would otherwise break `matching_call_paren` and
        // a string mention would invent a call that does not run.
        if line_prefix_looks_like_comment_or_string(body, name_start) {
            continue;
        }
        let rest = &body[name_end..];
        // Not part of a longer identifier after the name (`renderer`).
        if let Some(next) = rest.chars().next()
            && (next == '_' || crate::analysis::is_name_letter(next))
        {
            continue;
        }
        let trimmed = rest.trim_start();
        if !trimmed.starts_with('(') {
            continue;
        }
        let open_idx = name_end + (rest.len() - trimmed.len());
        let Some(close_idx) = matching_call_paren(body, open_idx) else {
            continue;
        };
        arglists.push((name_start, &body[open_idx + 1..close_idx]));
        search_from = close_idx + 1;
    }
    arglists
}

/// A one-line header compares the old and new signatures. A parameter line
/// inside a multi-line header (`multi_line_header_line`) carries its own
/// defaults: whether the line is new or its value changed, the defaults on it
/// are what an omitting call reaches. Each name on the line must be a declared
/// parameter of the owner with a default, which rejects a keyword inside a
/// nested default call (`retry=dict(\n    total=3,`) and gives the parameter
/// its real position and binding kind. Scoped to free-function owners: a
/// method, constructor included, is also reached through receivers,
/// subclasses and factories (`cls(...)`) this scanner does not see, so
/// methods fail open.
pub(super) fn changed_default_parameters(
    old_line_text: Option<&str>,
    new_line_text: &str,
    multi_line_header_line: bool,
    owner: &PythonOwner,
) -> Option<Vec<ChangedDefaultParam>> {
    if matches!(
        owner.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    ) {
        return None;
    }
    if multi_line_header_line {
        return declared_line_defaults(owner, new_line_text);
    }
    changed_default_value_params(old_line_text?, new_line_text)
}

/// Whether a changed default VALUE in a `def` header is left UN-exercised by every
/// strong related oracle. When the change is a pure default-value change and every
/// strong related test that calls the owner binds the changed parameter(s)
/// explicitly (keyword or positional), the changed default is never reached, so a
/// strong observing oracle cannot discriminate it (#1289 trap 45) — returns
/// Some(changed-param names) naming what to exercise by omission. Returns None (no
/// block) when no owner call can be analyzed or when at least one strong call
/// omits a changed parameter.
/// Fails open: any untracked shape yields None so a genuine exposure is never
/// suppressed.
pub(super) fn changed_default_overridden_params(
    changed: &[ChangedDefaultParam],
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<Vec<String>> {
    let mut saw_strong = false;
    for candidate in related_candidates {
        if !candidate.relation.uses_oracle() {
            continue;
        }
        // The family-selected assertion (#5572), the one the row displays.
        let is_strong = select_relevant_assertion(&candidate.test.assertions, Some(focus))
            .assertion()
            .is_some_and(|assertion| {
                assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
            });
        if !is_strong {
            continue;
        }
        saw_strong = true;
        let arglists = free_function_call_arglists(&candidate.test.body_text, &owner.name);
        if arglists.is_empty() {
            // A strong related test that reaches the owner without a direct
            // `owner(...)` call (an alias, wrapper, or indirection this scanner does
            // not resolve) might exercise the default. Fail open so a genuine
            // exposure is never suppressed.
            return None;
        }
        for arglist in arglists {
            let Some(shape) = analyze_call_args(arglist) else {
                return None; // unanalyzable call -> fail open
            };
            if changed.iter().any(|param| !shape.binds(param)) {
                return None; // omission alone does not establish a fallback result
            }
        }
    }
    if !saw_strong {
        return None; // no strong oracle -> the exposed branch is unreachable anyway
    }
    Some(changed.iter().map(|param| param.name.clone()).collect())
}

/// The defaults on one multi-line header line, each bound to the owner's
/// declared parameter of that name. None when any name is not a declared
/// parameter with a default.
fn declared_line_defaults(owner: &PythonOwner, text: &str) -> Option<Vec<ChangedDefaultParam>> {
    header_param_line_defaults(text)?
        .into_iter()
        .map(|name| {
            let (index, declared) = owner
                .parameters
                .iter()
                .enumerate()
                .find(|(_, declared)| declared.name == name)?;
            declared.default.as_ref()?;
            Some(ChangedDefaultParam {
                name,
                index,
                positionally_bindable: !declared.keyword_only,
                keyword_bindable: !declared.positional_only,
            })
        })
        .collect()
}

/// The parameters with a default on one line of a multi-line `def` header
/// (`alias_is_default=None,`, `key: str = "k", *, strict=False,`, or a
/// closing `limit=10) -> int:`). None when the line holds no default or is
/// not a plain parameter list (a comment, a nested call spanning lines).
pub(super) fn header_param_line_defaults(text: &str) -> Option<Vec<String>> {
    let trimmed = text.trim();
    if trimmed.contains('#') {
        return None;
    }
    let header = trimmed.strip_prefix("async ").unwrap_or(trimmed);
    let params = match header
        .strip_prefix("def ")
        .and_then(|rest| rest.split_once('('))
    {
        Some((name, rest)) if is_simple_python_identifier(name.trim()) => rest,
        Some(_) => return None,
        None => trimmed,
    };
    let params = match header_params_close(params) {
        Some(close) => {
            let rest = params[close + 1..].trim();
            if !(rest.is_empty() || rest == ":" || rest == "," || rest.starts_with("->")) {
                return None;
            }
            &params[..close]
        }
        None => params,
    };
    let mut defaults = Vec::new();
    for segment in split_top_level_args(params) {
        let segment = segment.trim();
        if segment.is_empty() || matches!(segment, "*" | "/") || segment.starts_with('*') {
            continue;
        }
        let (declaration, default) = match segment.split_once('=') {
            Some((declaration, default)) => (declaration, Some(default.trim())),
            None => (segment, None),
        };
        let name = declaration
            .split_once(':')
            .map_or(declaration, |(name, _)| name)
            .trim();
        if !is_simple_python_identifier(name) {
            return None;
        }
        if default.is_some_and(|default| !default.is_empty()) {
            defaults.push(name.to_string());
        }
    }
    (!defaults.is_empty()).then_some(defaults)
}

/// The byte index of the first `)` at bracket depth zero, outside quotes: the
/// close of a `def` header's parameter list.
fn header_params_close(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (idx, ch) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if let Some(active) = quote {
            if ch == active {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' if depth == 0 => return Some(idx),
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    None
}

/// Backtick-quotes and comma-joins parameter names for a `missing` message.
pub(super) fn format_param_name_list(params: &[String]) -> String {
    params
        .iter()
        .map(|name| format!("`{name}`"))
        .collect::<Vec<_>>()
        .join(", ")
}
