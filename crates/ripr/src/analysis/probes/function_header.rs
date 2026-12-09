//! #17366: a function header that git re-aligned is not a changed header.
//!
//! Extracting a helper out of a generic function is a common refactor. Git
//! often aligns the old function's header with the new helper, so the old
//! function's unchanged `where` clause reads as added lines and the helper's
//! `fn` line reads as added while part of its body is context. Neither is a
//! behavior change, yet each seeded a `static_unknown` probe that no test can
//! close, so an agent loop could never reach DONE.
//!
//! Both questions are answered from base source, never from the shape of the
//! added lines:
//!
//! - a header is *unchanged* when the file holds exactly one function of
//!   that name on each side and both headers (from the first token after the
//!   attributes through the body's opening `{`) are the same token sequence;
//! - a function is *absent at base* when the base file holds no function of
//!   that name at all and the current file holds exactly one.
//!
//! A line is credited to a header only when every byte of it outside the
//! header is whitespace, so a line that also carries body code, an attribute
//! or another item keeps its probe. Either side failing a clean parse leaves
//! both sets empty: the probes stay (fail closed).

use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::ast::HasName;
use ra_ap_syntax::{AstNode, NodeOrToken, SyntaxKind, ast};
use std::collections::{BTreeMap, BTreeSet};

/// Header lines of one file's functions, judged against base source.
#[derive(Debug, Default)]
pub(super) struct FunctionHeaders {
    unchanged: BTreeSet<usize>,
    absent_at_base: BTreeSet<usize>,
}

impl FunctionHeaders {
    /// Judges `new_source` against `old_source`. `None` for either side, or
    /// a side that does not parse cleanly, judges nothing.
    pub(super) fn of(new_source: Option<&str>, old_source: Option<&str>) -> Self {
        let (Some(new_source), Some(old_source)) = (new_source, old_source) else {
            return Self::default();
        };
        let (Some(new), Some(old)) = (headers(new_source), headers(old_source)) else {
            return Self::default();
        };
        let mut out = Self::default();
        for (name, found) in &new {
            let [header] = found.as_slice() else {
                continue;
            };
            match old.get(name).map(Vec::as_slice) {
                Some([base]) if base.tokens == header.tokens => {
                    out.unchanged.extend(header.lines.iter().copied());
                }
                None => out.absent_at_base.extend(header.lines.iter().copied()),
                Some(_) => {}
            }
        }
        out
    }

    /// Whether `line` lies wholly in a header that is token-for-token the
    /// same as its base counterpart.
    pub(super) fn is_unchanged_header_line(&self, line: usize) -> bool {
        self.unchanged.contains(&line)
    }

    /// Whether `line` lies wholly in the header of a function that did not
    /// exist at base.
    pub(super) fn is_header_of_function_absent_at_base(&self, line: usize) -> bool {
        self.absent_at_base.contains(&line)
    }
}

struct Header {
    tokens: Vec<String>,
    /// 1-based lines made only of header text and whitespace.
    lines: Vec<usize>,
}

/// Every function with a body, by name. `None` when the source does not
/// parse cleanly.
fn headers(source: &str) -> Option<BTreeMap<String, Vec<Header>>> {
    let parse = parse_clean_source_file(source)?;
    let line_starts = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(at, _)| at + 1))
        .collect::<Vec<_>>();
    let mut out = BTreeMap::<String, Vec<Header>>::new();
    for function in parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
    {
        let Some(name) = function.name() else {
            continue;
        };
        let Some(header) = header(&function, source, &line_starts) else {
            // A body-less declaration or an unreadable shape still counts
            // toward the name, so it can never look unique or absent.
            out.entry(name.text().to_string())
                .or_default()
                .push(Header {
                    tokens: Vec::new(),
                    lines: Vec::new(),
                });
            continue;
        };
        out.entry(name.text().to_string()).or_default().push(header);
    }
    Some(out)
}

fn header(function: &ast::Fn, source: &str, line_starts: &[usize]) -> Option<Header> {
    let start = function
        .syntax()
        .children_with_tokens()
        .find(|element| {
            !matches!(
                element.kind(),
                SyntaxKind::ATTR | SyntaxKind::COMMENT | SyntaxKind::WHITESPACE
            )
        })?
        .text_range()
        .start();
    let open = function.body()?.stmt_list()?.l_curly_token()?;
    let end = open.text_range().end();
    let tokens = function
        .syntax()
        .descendants_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .filter(|token| {
            !token.kind().is_trivia()
                && token.text_range().start() >= start
                && token.text_range().end() <= end
        })
        .map(|token| token.text().to_string())
        .collect::<Vec<_>>();
    let (start, end) = (usize::from(start), usize::from(end));
    let first = line_of(line_starts, start);
    let last = line_of(line_starts, end.checked_sub(1)?);
    let lines = (first..=last)
        .filter(|line| {
            let Some(from) = line_starts.get(line - 1).copied() else {
                return false;
            };
            let to = line_starts.get(*line).copied().unwrap_or(source.len());
            let text = source.get(from..to).unwrap_or_default();
            let before = source.get(from..start.max(from).min(to)).unwrap_or("x");
            let after = source.get(end.clamp(from, to)..to).unwrap_or("x");
            !text.is_empty() && before.trim().is_empty() && after.trim().is_empty()
        })
        .collect();
    Some(Header { tokens, lines })
}

/// 1-based line holding byte `offset`.
fn line_of(line_starts: &[usize], offset: usize) -> usize {
    line_starts.partition_point(|start| *start <= offset)
}

#[cfg(test)]
mod tests {
    use super::FunctionHeaders;

    const BASE: &str = "pub fn scaled<T>(value: T) -> u64\nwhere\n    T: Into<u64>,\n{\n    let v: u64 = value.into();\n    v * 2\n}\n";

    const EXTRACTED: &str = "pub fn scaled<T>(value: T) -> u64\nwhere\n    T: Into<u64>,\n{\n    scaled_by(value, 2)\n}\n\npub fn scaled_by<T>(value: T, factor: u64) -> u64\nwhere\n    T: Into<u64>,\n{\n    let v: u64 = value.into();\n    v * factor\n}\n";

    #[test]
    fn extracted_helper_reads_unchanged_and_new_headers() {
        let headers = FunctionHeaders::of(Some(EXTRACTED), Some(BASE));
        for line in 1..=4 {
            assert!(headers.is_unchanged_header_line(line), "line {line}");
            assert!(!headers.is_header_of_function_absent_at_base(line));
        }
        for line in 8..=11 {
            assert!(
                headers.is_header_of_function_absent_at_base(line),
                "line {line}"
            );
            assert!(!headers.is_unchanged_header_line(line));
        }
        for line in [5, 6, 7, 12, 13, 14] {
            assert!(!headers.is_unchanged_header_line(line), "body line {line}");
            assert!(!headers.is_header_of_function_absent_at_base(line));
        }
    }

    #[test]
    fn changed_bound_or_signature_is_not_unchanged() {
        for changed in [
            BASE.replace("T: Into<u64>,", "T: Into<u64> + Copy,"),
            BASE.replace("(value: T)", "(value: T, _extra: u8)"),
            BASE.replace("-> u64\n", "-> u128\n"),
            BASE.replace("pub fn", "pub(crate) fn"),
            BASE.replace("pub fn", "pub async fn"),
        ] {
            let headers = FunctionHeaders::of(Some(&changed), Some(BASE));
            for line in 1..=4 {
                assert!(!headers.is_unchanged_header_line(line), "{changed}");
                assert!(!headers.is_header_of_function_absent_at_base(line));
            }
        }
    }

    #[test]
    fn ambiguous_or_unreadable_sides_judge_nothing() {
        let twice = format!("{BASE}mod inner {{\n{BASE}}}\n");
        let unparsable = format!("{EXTRACTED}fn broken( {{\n");
        for (new, old) in [
            (twice.as_str(), BASE),
            (EXTRACTED, twice.as_str()),
            (unparsable.as_str(), BASE),
            (EXTRACTED, unparsable.as_str()),
        ] {
            let headers = FunctionHeaders::of(Some(new), Some(old));
            for line in 1..=20 {
                assert!(!headers.is_unchanged_header_line(line), "{new}");
                assert!(
                    !headers.is_header_of_function_absent_at_base(line) || new == EXTRACTED,
                    "{new}"
                );
            }
        }
        let none = FunctionHeaders::of(Some(EXTRACTED), None);
        assert!(!none.is_unchanged_header_line(2));
        assert!(!none.is_header_of_function_absent_at_base(8));
    }

    #[test]
    fn a_line_shared_with_body_code_or_another_item_is_not_a_header_line() {
        let base = "fn f(x: u8) -> u8 { x }\n";
        let new = "fn f(x: u8) -> u8 { x + 1 }\n";
        let headers = FunctionHeaders::of(Some(new), Some(base));
        assert!(!headers.is_unchanged_header_line(1));
        let base = "#[inline] fn g(x: u8) -> u8 {\n    x\n}\n";
        let new = "#[inline(always)] fn g(x: u8) -> u8 {\n    x\n}\n";
        let headers = FunctionHeaders::of(Some(new), Some(base));
        assert!(!headers.is_unchanged_header_line(1));
    }
}
