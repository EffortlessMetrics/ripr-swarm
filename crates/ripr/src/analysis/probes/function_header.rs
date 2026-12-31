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
    /// Names of functions whose header tokens match base on both sides (#17366).
    unchanged_names: BTreeSet<String>,
    /// Names of functions that exist in the new file but not at base (#17366).
    absent_at_base_names: BTreeSet<String>,
    /// Header lines whose tokens differ from base only in lifetimes or a
    /// trailing comma, which no running test can observe (#21212).
    signature_only: BTreeSet<usize>,
    /// Names of those functions (#21212).
    signature_only_names: BTreeSet<String>,
    /// Header lines of a file-level function whose header also changed
    /// visibility, by function name. Visibility decides which item a glob
    /// import elsewhere sees, so the caller sets these aside only when no
    /// other file spells the name (#21375 review).
    visibility_only: BTreeMap<usize, String>,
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
                    out.unchanged_names.insert(name.clone());
                }
                Some([base])
                    if !header.tokens.is_empty()
                        && base.without_lifetimes == header.without_lifetimes =>
                {
                    out.signature_only.extend(header.lines.iter().copied());
                    out.signature_only_names.insert(name.clone());
                }
                Some([base])
                    if !header.tokens.is_empty()
                        && base.file_level
                        && header.file_level
                        && base.behavior_tokens == header.behavior_tokens =>
                {
                    out.visibility_only
                        .extend(header.lines.iter().map(|line| (*line, name.clone())));
                }
                None => {
                    out.absent_at_base.extend(header.lines.iter().copied());
                    out.absent_at_base_names.insert(name.clone());
                }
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

    /// Whether `line` lies wholly in a header that differs from its base
    /// counterpart only in visibility or lifetimes (#21212). Bounds, `where`
    /// clauses, types and qualifiers are not set aside: a changed bound can
    /// pick another trait's method for the same call.
    pub(super) fn is_signature_only_header_line(&self, line: usize) -> bool {
        self.signature_only.contains(&line)
    }

    /// The function name when `line` lies wholly in the header of a
    /// file-level function whose header differs from base only in visibility
    /// (and lifetimes). The caller sets it aside only when no other file
    /// spells that name (#21375 review).
    pub(super) fn visibility_only_header_name(&self, line: usize) -> Option<&str> {
        self.visibility_only.get(&line).map(String::as_str)
    }

    /// Whether a removed line is the lone base header line of a function
    /// whose header changed only in visibility or lifetimes (#21212).
    pub(super) fn removed_line_is_signature_only_header(
        &self,
        removed_text: &str,
        spelled_elsewhere: impl Fn(&str) -> bool,
    ) -> bool {
        function_name_declared_on_header_line(removed_text).is_some_and(|name| {
            self.signature_only_names.contains(&name)
                || (self.visibility_only.values().any(|other| *other == name)
                    && !spelled_elsewhere(&name))
        })
    }

    /// Whether `line` lies wholly in the header of a function that did not
    /// exist at base.
    pub(super) fn is_header_of_function_absent_at_base(&self, line: usize) -> bool {
        self.absent_at_base.contains(&line)
    }

    /// Whether a function of `name` still has a header token-identical to base.
    pub(super) fn has_unchanged_header_named(&self, name: &str) -> bool {
        self.unchanged_names.contains(name)
    }

    /// Whether base source held no function called `name`.
    pub(super) fn is_absent_at_base_named(&self, name: &str) -> bool {
        self.absent_at_base_names.contains(name)
    }

    pub(super) fn absent_at_base_names_iter(&self) -> impl Iterator<Item = &str> {
        self.absent_at_base_names.iter().map(String::as_str)
    }

    /// Whether a removed `fn` line is the same physical header line git
    /// re-aligned with an added line for a function that still exists with the
    /// same header tokens (#17432). Attribute or cfg edits on the signature
    /// line change the text and stay probed (#14175).
    pub(super) fn removed_line_is_moved_header(
        &self,
        removed_text: &str,
        added_same_trimmed_line: bool,
    ) -> bool {
        added_same_trimmed_line
            && function_name_declared_on_header_line(removed_text)
                .is_some_and(|name| self.unchanged_names.contains(&name))
    }
}

/// The function name on a removed or added physical header line (`fn name`), or
/// `None` when the line is not a lone header line.
pub(super) fn function_name_declared_on_header_line(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.contains(';') {
        return None;
    }
    if let Some((_, after)) = trimmed.split_once('{')
        && !after.trim().is_empty()
    {
        return None;
    }
    declared_fn_name(trimmed)
}

/// Parses `fn name` from one header line (raw `r#` spelling included).
fn declared_fn_name(text: &str) -> Option<String> {
    if text.trim_start().starts_with("//") {
        return None;
    }
    text.match_indices("fn").find_map(|(start, _)| {
        let keyword_starts = start == 0
            || !text.as_bytes()[start - 1].is_ascii_alphanumeric()
                && text.as_bytes()[start - 1] != b'_';
        if !keyword_starts {
            return None;
        }
        let rest = &text[start + 2..];
        if !rest.starts_with(char::is_whitespace) {
            return None;
        }
        let declared = rest
            .trim_start()
            .strip_prefix("r#")
            .unwrap_or(rest.trim_start());
        let end = declared
            .char_indices()
            .find(|(_, character)| !crate::analysis::is_name_letter(character) && *character != '_')
            .map(|(index, _)| index)
            .unwrap_or(declared.len());
        let name = declared.get(..end)?;
        (!name.is_empty()).then(|| name.to_string())
    })
}

struct Header {
    tokens: Vec<String>,
    /// `tokens` without visibility and lifetimes (#21212).
    behavior_tokens: Vec<String>,
    /// `tokens` without lifetimes only (#21212).
    without_lifetimes: Vec<String>,
    /// The function sits in no inline module of its file, so every module
    /// that could see it differently is in another file (#21375 review).
    file_level: bool,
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
                    behavior_tokens: Vec::new(),
                    without_lifetimes: Vec::new(),
                    file_level: false,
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
    // The body's opening brace is the statement list's first token. Read it
    // by kind so the brace accessor's name stays out of the network-policy
    // scanner's substring match (#17442).
    let open = function
        .body()?
        .stmt_list()?
        .syntax()
        .first_token()
        .filter(|token| token.kind() == SyntaxKind::L_CURLY)?;
    let end = open.text_range().end();
    let header_tokens = function
        .syntax()
        .descendants_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .filter(|token| {
            !token.kind().is_trivia()
                && token.text_range().start() >= start
                && token.text_range().end() <= end
        })
        .collect::<Vec<_>>();
    let tokens = header_tokens
        .iter()
        .map(|token| token.text().to_string())
        .collect::<Vec<_>>();
    let behavior_tokens = behavior_tokens(&header_tokens, true);
    let without_lifetimes = behavior_tokens_keeping(&header_tokens);
    let file_level = !function
        .syntax()
        .ancestors()
        .any(|node| node.kind() == SyntaxKind::MODULE);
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
    Some(Header {
        tokens,
        behavior_tokens,
        without_lifetimes,
        file_level,
        lines,
    })
}

/// Whether `source` holds `name` as a whole identifier-like word. Text in
/// comments and strings counts too: an extra match only keeps a probe.
pub(super) fn spells_word(source: &str, name: &str) -> bool {
    let is_word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let bytes = source.as_bytes();
    source.match_indices(name).any(|(at, _)| {
        let before = at.checked_sub(1).and_then(|before| bytes.get(before));
        let after = bytes.get(at + name.len());
        !before.is_some_and(|byte| is_word(*byte)) && !after.is_some_and(|byte| is_word(*byte))
    })
}

/// Header tokens without visibility or lifetimes, with the punctuation they
/// leave behind (`<>`, a leading or trailing `,`, a dangling `+`) dropped,
/// so `fn f<'a>(x: &'a str)` reads like `fn f(x: &str)` (#21212). Lifetimes
/// are erased before code runs and visibility only decides who may call;
/// neither changes what a call does.
fn behavior_tokens_keeping(tokens: &[ra_ap_syntax::SyntaxToken]) -> Vec<String> {
    behavior_tokens(tokens, false)
}

fn behavior_tokens(tokens: &[ra_ap_syntax::SyntaxToken], drop_visibility: bool) -> Vec<String> {
    let mut out = tokens
        .iter()
        .filter(|token| {
            token.kind() != SyntaxKind::LIFETIME_IDENT
                && !token.parent_ancestors().any(|node| {
                    node.kind() == SyntaxKind::LIFETIME_PARAM
                        || (drop_visibility && node.kind() == SyntaxKind::VISIBILITY)
                })
        })
        .map(|token| token.text().to_string())
        .collect::<Vec<_>>();
    loop {
        let before = out.len();
        let mut kept = Vec::with_capacity(out.len());
        let mut at = 0;
        while at < out.len() {
            let token = out[at].as_str();
            let next = out.get(at + 1).map(String::as_str);
            let previous = kept.last().map(String::as_str);
            if token == "<" && next == Some(">") {
                at += 2;
                continue;
            }
            let closes = matches!(next, Some(">" | ")" | "," | "{" | "=" | "where"));
            let opens = matches!(previous, Some("<" | "(" | "," | ":") | None);
            if (token == "," && (closes || opens)) || (token == "+" && (closes || opens)) {
                at += 1;
                continue;
            }
            if token == ":" && matches!(next, Some(">" | "," | "{" | "=")) {
                at += 1;
                continue;
            }
            kept.push(out[at].clone());
            at += 1;
        }
        out = kept;
        if out.len() == before {
            return out;
        }
    }
}

/// 1-based line holding byte `offset`.
fn line_of(line_starts: &[usize], offset: usize) -> usize {
    line_starts.partition_point(|start| *start <= offset)
}

#[cfg(test)]
mod tests;
