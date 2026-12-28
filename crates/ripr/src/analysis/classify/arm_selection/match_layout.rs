//! One whole-body `match` on a bare parameter, read once per owner in a run
//! and indexed for arm selection and grip (#20763).
//!
//! Every judgment that needs earlier arms, later arms, or the match head
//! used to rescan the masked owner body; on a generated `n`-arm table that
//! cost `n` squared work across the check. The layout holds every arm's
//! pattern, body, line and byte offset from a single parse.

use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::rust_index::FunctionSummary;
use crate::analysis::syntax::run_memo::{self, Product};
use std::rc::Rc;

/// One arm's pattern, body, source line and masked pattern start offset.
#[derive(Clone, Debug)]
pub(in crate::analysis) struct LayoutArm {
    pub(in crate::analysis) line: usize,
    pub(in crate::analysis) pattern: String,
    pub(in crate::analysis) body: String,
    pub(in crate::analysis) pattern_start: usize,
}

/// Parsed layout of an owner whose body is exactly `match <identifier> { .. }`.
#[derive(Clone, Debug)]
pub(in crate::analysis) struct OwnerMatchLayout {
    pub(in crate::analysis) masked: Rc<str>,
    pub(in crate::analysis) source: Rc<str>,
    pub(in crate::analysis) scrutinee: String,
    pub(in crate::analysis) scrutinee_source: String,
    pub(in crate::analysis) keyword: usize,
    pub(in crate::analysis) brace: usize,
    pub(in crate::analysis) arms_close: usize,
    pub(in crate::analysis) arms: Vec<LayoutArm>,
}

impl OwnerMatchLayout {
    /// `(pattern, line)` tuples for the literal-arm grip table.
    pub(in crate::analysis) fn grip_arms(&self) -> (String, Vec<(String, usize)>) {
        let arms = self
            .arms
            .iter()
            .map(|arm| (arm.pattern.clone(), arm.line))
            .collect();
        (self.scrutinee.clone(), arms)
    }

    pub(in crate::analysis) fn arm_index_for_line(&self, line: usize) -> Option<usize> {
        self.arms.iter().position(|arm| arm.line == line)
    }
}

/// The arm layout of `owner`, read once per owner text and start line in a
/// run scope; `None` when the body is not one whole match on an identifier.
pub(in crate::analysis) fn owner_match_layout(
    owner: &FunctionSummary,
) -> Rc<Option<OwnerMatchLayout>> {
    run_memo::memoize(
        Product::OwnerMatchLayout,
        owner.start_line,
        owner.body.as_str(),
        || Rc::new(read_layout(owner)),
    )
}

pub(in crate::analysis) fn read_layout(owner: &FunctionSummary) -> Option<OwnerMatchLayout> {
    let original = owner.body.as_str();
    let masked = mask_comments_and_strings(original);
    let source = super::without_comments(original)?;
    let body = masked.as_str();
    let params_open = body.find('(')?;
    let body_open = params_open + body[params_open..].find('{')?;
    let body_close = body.rfind('}')?;
    if body_close <= body_open {
        return None;
    }
    let inner = &body[body_open + 1..body_close];
    let lead = inner.len() - inner.trim_start().len();
    let rest = inner.trim_start().strip_prefix("match ")?;
    let arms_open_rel = rest.find('{')?;
    let scrutinee = rest[..arms_open_rel].trim();
    if scrutinee.is_empty()
        || !scrutinee
            .chars()
            .all(|ch| ch.is_alphanumeric() || ch == '_')
    {
        return None;
    }
    let match_prefix = body_open + 1 + lead;
    let keyword = match_prefix;
    let brace = match_prefix + "match ".len() + arms_open_rel;
    let arms_open = brace + 1;
    let arms_close = matching_close(body, brace)?;
    if !body[arms_close + 1..body_close].trim().is_empty() {
        return None;
    }
    let scrutinee_source = source
        .get(keyword + "match".len()..brace)
        .map_or_else(|| scrutinee.to_string(), |text| text.trim().to_string());
    let mut line = owner.start_line;
    let mut counted_to = 0usize;
    let mut line_of = |offset: usize| {
        line += body[counted_to..offset].matches('\n').count();
        counted_to = offset;
        line
    };
    let mut arms = Vec::new();
    let mut at = arms_open;
    loop {
        let separator = |text: &str| text.starts_with(char::is_whitespace) || text.starts_with(',');
        while at < arms_close && separator(&body[at..]) && separator(original.get(at..)?) {
            at += body[at..].chars().next()?.len_utf8();
        }
        if at >= arms_close {
            break;
        }
        let pattern_start = at;
        let arrow = find_top_level(body, at, arms_close, "=>")?;
        let pattern = original.get(at..arrow)?.to_string();
        let mut end = arrow + 2;
        while let Some(ch) = body[end..].chars().next().filter(|ch| ch.is_whitespace()) {
            end += ch.len_utf8();
        }
        let body_end = if body[end..].starts_with('{') {
            matching_close(body, end)? + 1
        } else {
            find_top_level(body, end, arms_close, ",").unwrap_or(arms_close)
        };
        let arm_body = original.get(arrow + 2..body_end)?.trim().to_string();
        arms.push(LayoutArm {
            line: line_of(pattern_start),
            pattern,
            body: arm_body,
            pattern_start,
        });
        at = body_end;
    }
    Some(OwnerMatchLayout {
        masked: Rc::from(masked.as_str()),
        source: Rc::from(source.as_str()),
        scrutinee: scrutinee.to_string(),
        scrutinee_source,
        keyword,
        brace,
        arms_close,
        arms,
    })
}

fn matching_close(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut at = open;
    while at < text.len() {
        at = skip_literal(text, at);
        let ch = text[at..].chars().next()?;
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
        at += ch.len_utf8();
    }
    None
}

fn find_top_level(text: &str, from: usize, to: usize, needle: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut at = from;
    while at < to {
        at = skip_literal(text, at);
        if at >= to {
            return None;
        }
        if depth == 0 && text[at..].starts_with(needle) {
            return Some(at);
        }
        let ch = text[at..].chars().next()?;
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.checked_sub(1)?,
            _ => {}
        }
        at += ch.len_utf8();
    }
    None
}

fn skip_literal(text: &str, at: usize) -> usize {
    let bytes = text.as_bytes();
    match bytes.get(at) {
        Some(b'"') => {
            let mut index = at + 1;
            while index < bytes.len() {
                match bytes[index] {
                    b'\\' => index += 2,
                    b'"' => return skip_literal(text, index + 1),
                    _ => index += 1,
                }
            }
            text.len()
        }
        Some(b'\'') => {
            let closing = if bytes.get(at + 1) == Some(&b'\\') {
                bytes
                    .get(at + 3..)
                    .and_then(|tail| tail.iter().position(|b| *b == b'\''))
                    .map(|p| at + 3 + p)
            } else if bytes.get(at + 2) == Some(&b'\'') {
                Some(at + 2)
            } else {
                None
            };
            closing.map_or(at, |close| skip_literal(text, close + 1))
        }
        _ => at,
    }
}
