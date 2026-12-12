//! Which arm of the changed line a test's props select (#17571, review of
//! #18729).
//!
//! A screen query passes whenever any element renders the literal. On
//! `return <span>{n > 9 ? "9+" : label(n)}</span>;` with `n={7}`, the
//! helper arm may render `"9+"` on both sides of an edit of the first arm.
//! The credit therefore needs the test's literal props to decide every
//! conditional on the changed line:
//!
//! - on the side that renders the literal, the selected arm holds it;
//! - on both sides, every top-level `{...}` container selects a plain arm (a
//!   string literal, or JSX with no expression or call) or nothing, so no
//!   identifier, arithmetic or call can render the literal instead.
//!
//! A condition is decided only when it compares a shorthand-destructured
//! prop the owner never reassigns, or a literal, with `===`, `!==`, `==`,
//! `!=`, `<`, `<=`, `>`, `>=`, `!` or plain truthiness. `&&`/`||`/`??`
//! inside a condition, a missing prop, a default value, a renamed or
//! reassigned binding, and any other expression leave it undecided, and an
//! undecided condition withholds the credit.

use super::string_literal_prefix;
use std::collections::BTreeMap;

/// The literal props of one rendered owner element.
pub(super) type Props = BTreeMap<String, JsValue>;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum JsValue {
    Num(f64),
    Str(String),
    Bool(bool),
    Null,
    Undefined,
}

impl JsValue {
    /// A number, boolean, `null`, `undefined` or plain string literal.
    pub(super) fn literal(text: &str) -> Option<Self> {
        match text {
            "true" => return Some(Self::Bool(true)),
            "false" => return Some(Self::Bool(false)),
            "null" => return Some(Self::Null),
            "undefined" => return Some(Self::Undefined),
            _ => {}
        }
        if let Some((value, rest)) = string_literal_prefix(text) {
            return rest.trim().is_empty().then_some(Self::Str(value));
        }
        let numeric = text
            .strip_prefix('-')
            .unwrap_or(text)
            .starts_with(|ch: char| ch.is_ascii_digit() || ch == '.');
        numeric
            .then(|| text.parse::<f64>().ok())
            .flatten()
            .filter(|value| value.is_finite())
            .map(Self::Num)
    }

    fn truthy(&self) -> bool {
        match self {
            Self::Num(value) => *value != 0.0,
            Self::Str(value) => !value.is_empty(),
            Self::Bool(value) => *value,
            Self::Null | Self::Undefined => false,
        }
    }
}

/// Whether every owner element's props select the literal's arm on
/// `present` (the line that renders `text` once) and only plain arms on
/// both lines.
pub(super) fn literal_arm_selected(
    present: &str,
    absent: &str,
    text: &str,
    props: &[Props],
    owner_source: &str,
) -> bool {
    let Some(pos) = present.find(text) else {
        return false;
    };
    let Some(params) = destructured_params(owner_source) else {
        return false;
    };
    let owner = Owner {
        source: owner_source,
        params,
    };
    !props.is_empty()
        && props.iter().all(|props| {
            line_selects(present, Some(pos), props, &owner)
                && line_selects(absent, None, props, &owner)
        })
}

struct Owner<'a> {
    source: &'a str,
    /// Shorthand names of the owner's destructured first parameter.
    params: Vec<&'a str>,
}

fn line_selects(line: &str, pos: Option<usize>, props: &Props, owner: &Owner<'_>) -> bool {
    // Only a self-contained `return <jsx>` line: a line inside a multi-line
    // expression has conditions the line does not show.
    if !line.trim_start().starts_with("return <") {
        return false;
    }
    let Some(containers) = top_level_containers(line) else {
        return false;
    };
    containers.iter().all(|&(start, end)| {
        let Some(leaf) = select(&line[start..end], start, props, owner) else {
            return false;
        };
        let holds_pos = pos.is_some_and(|pos| pos >= start && pos < end);
        match leaf {
            None => !holds_pos,
            Some((leaf_start, leaf_end)) => {
                plain_leaf(&line[leaf_start..leaf_end])
                    && (!holds_pos || pos.is_some_and(|pos| pos >= leaf_start && pos < leaf_end))
            }
        }
    })
}

/// A leaf that renders only its own literal text.
fn plain_leaf(leaf: &str) -> bool {
    string_literal_prefix(leaf).is_some_and(|(_, rest)| rest.trim().is_empty())
        || (leaf.starts_with('<') && !leaf.contains(['{', '(']))
}

/// The content spans of the `{...}` containers at brace depth zero. `None`
/// when a string is unterminated or the braces do not balance on the line.
fn top_level_containers(line: &str) -> Option<Vec<(usize, usize)>> {
    let mut spans = Vec::new();
    let mut depth = 0usize;
    let mut open = 0usize;
    let mut idx = 0usize;
    while idx < line.len() {
        let ch = line[idx..].chars().next()?;
        match ch {
            '"' | '\'' | '`' => {
                idx = skip_string(line, idx)?;
                continue;
            }
            '{' => {
                if depth == 0 {
                    open = idx + 1;
                }
                depth += 1;
            }
            '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    spans.push((open, idx));
                }
            }
            _ => {}
        }
        idx += ch.len_utf8();
    }
    (depth == 0).then_some(spans)
}

/// The index after the string literal that starts at `idx`.
fn skip_string(text: &str, idx: usize) -> Option<usize> {
    let quote = text[idx..].chars().next()?;
    let rest = &text[idx + 1..];
    Some(idx + 1 + rest.find(quote)? + 1)
}

/// The byte offsets of `ch` at nesting depth zero (outside strings and
/// brackets) in `text`. `None` for an unterminated string or bracket.
fn top_level_positions(text: &str, accept: impl Fn(&str, usize) -> bool) -> Option<Vec<usize>> {
    let mut found = Vec::new();
    let mut depth = 0usize;
    let mut idx = 0usize;
    while idx < text.len() {
        let ch = text[idx..].chars().next()?;
        match ch {
            '"' | '\'' | '`' => {
                idx = skip_string(text, idx)?;
                continue;
            }
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.checked_sub(1)?,
            _ if depth == 0 && accept(text, idx) => found.push(idx),
            _ => {}
        }
        idx += ch.len_utf8();
    }
    (depth == 0).then_some(found)
}

/// The arm `content` renders for `props`: `Some(None)` when it renders
/// nothing, `Some(Some(span))` for the selected leaf (absolute offsets),
/// `None` when undecided.
fn select(
    content: &str,
    base: usize,
    props: &Props,
    owner: &Owner<'_>,
) -> Option<Option<(usize, usize)>> {
    let marks = top_level_positions(content, |text, idx| {
        matches!(text.as_bytes()[idx], b'?' | b':' | b'&' | b'|')
    })?;
    let bytes = content.as_bytes();
    // `??` and `||` render a value chosen at runtime; `?.` is a member read.
    if marks
        .iter()
        .any(|&idx| bytes[idx] == b'|' || (bytes[idx] == b'?' && bytes.get(idx + 1) == Some(&b'?')))
    {
        return None;
    }
    let questions: Vec<usize> = marks
        .iter()
        .copied()
        .filter(|&idx| bytes[idx] == b'?' && bytes.get(idx + 1) != Some(&b'.'))
        .collect();
    if let Some(&question) = questions.first() {
        let colon = matching_colon(content, &marks, question)?;
        let condition = condition_value(&content[..question], props, owner)?;
        return if condition.truthy() {
            select(
                &content[question + 1..colon],
                base + question + 1,
                props,
                owner,
            )
        } else {
            select(&content[colon + 1..], base + colon + 1, props, owner)
        };
    }
    if let Some(and) = content.find("&&").filter(|idx| marks.contains(idx)) {
        let condition = condition_value(&content[..and], props, owner)?;
        return match condition {
            // `0 && x` renders "0", not nothing.
            JsValue::Num(_) if !condition.truthy() => None,
            _ if condition.truthy() => select(&content[and + 2..], base + and + 2, props, owner),
            _ => Some(None),
        };
    }
    if marks.iter().any(|&idx| bytes[idx] == b'&') {
        return None;
    }
    let lead = content.len() - content.trim_start().len();
    let end = content.trim_end().len();
    (lead < end).then_some(Some((base + lead, base + end)))
}

/// The `:` that closes the ternary whose `?` is at `question`.
fn matching_colon(content: &str, marks: &[usize], question: usize) -> Option<usize> {
    let bytes = content.as_bytes();
    let mut open = 0usize;
    for &idx in marks.iter().filter(|&&idx| idx > question) {
        match bytes[idx] {
            b'?' if bytes.get(idx + 1) != Some(&b'.') => open += 1,
            b':' if open == 0 => return Some(idx),
            b':' => open -= 1,
            _ => {}
        }
    }
    None
}

const COMPARISONS: [&str; 8] = ["===", "!==", "==", "!=", ">=", "<=", ">", "<"];

/// The value of a condition, or `None` when undecided.
fn condition_value(text: &str, props: &Props, owner: &Owner<'_>) -> Option<JsValue> {
    let text = strip_parens(text.trim());
    if text.contains("&&") || text.contains("||") || text.contains("??") {
        return None;
    }
    let positions = top_level_positions(text, |text, idx| {
        COMPARISONS.iter().any(|op| text[idx..].starts_with(op))
    })?;
    if let Some(&idx) = positions.first() {
        let op = COMPARISONS
            .iter()
            .find(|op| text[idx..].starts_with(**op))?;
        let left = operand(&text[..idx], props, owner)?;
        let right = operand(&text[idx + op.len()..], props, owner)?;
        return compare(&left, op, &right).map(JsValue::Bool);
    }
    if let Some(rest) = text.strip_prefix('!') {
        let value = condition_value(rest, props, owner)?;
        return Some(JsValue::Bool(!value.truthy()));
    }
    operand(text, props, owner)
}

fn strip_parens(mut text: &str) -> &str {
    while let Some(inner) = text
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
    {
        // `(a) > (b)` must keep its parentheses.
        if top_level_positions(inner, |_, _| false).is_none() {
            break;
        }
        text = inner.trim();
    }
    text
}

fn operand(text: &str, props: &Props, owner: &Owner<'_>) -> Option<JsValue> {
    let text = strip_parens(text.trim());
    if let Some(value) = JsValue::literal(text) {
        return Some(value);
    }
    let is_ident = text.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_' || ch == '$')
        && text
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$');
    if !is_ident || !owner.params.contains(&text) || reassigned(owner.source, text) {
        return None;
    }
    props.get(text).cloned()
}

fn compare(left: &JsValue, op: &str, right: &JsValue) -> Option<bool> {
    use JsValue::{Null, Num, Undefined};
    let loose_nullish = matches!((left, right), (Null, Undefined) | (Undefined, Null));
    match op {
        "===" => Some(left == right),
        "!==" => Some(left != right),
        "==" | "!=" => {
            let same_kind = std::mem::discriminant(left) == std::mem::discriminant(right);
            if !same_kind && !loose_nullish {
                return None;
            }
            Some((left == right || loose_nullish) == (op == "=="))
        }
        _ => {
            let (Num(left), Num(right)) = (left, right) else {
                return None;
            };
            Some(match op {
                ">" => left > right,
                ">=" => left >= right,
                "<" => left < right,
                _ => left <= right,
            })
        }
    }
}

/// The shorthand names of the owner's destructured first parameter
/// (`function Badge({ n, label }: Props)`). `None` for any other parameter
/// shape; an entry with a rename or a default is left out.
fn destructured_params(source: &str) -> Option<Vec<&str>> {
    let open = source.find('(')?;
    let pattern = source[open + 1..].trim_start().strip_prefix('{')?;
    let close = pattern.find('}')?;
    Some(
        pattern[..close]
            .split(',')
            .map(str::trim)
            .filter(|entry| {
                !entry.is_empty()
                    && entry
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$')
            })
            .collect(),
    )
}

/// Whether the owner source can give `name` another value: a declaration,
/// an assignment (plain, compound or shift), an update, or a parameter
/// default or rename. Fail-closed: any use outside the parameter pattern
/// and the returned JSX line counts, since a destructuring assignment
/// (`[n] = ..`) or a statement before the return can rebind it.
fn reassigned(source: &str, name: &str) -> bool {
    let is_ident = |ch: char| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$';
    source.match_indices(name).any(|(idx, _)| {
        let before = source[..idx].chars().next_back();
        let after = source[idx + name.len()..].chars().next();
        if before.is_some_and(|ch| is_ident(ch) || ch == '.') || after.is_some_and(is_ident) {
            return false;
        }
        let in_pattern = in_params(source, idx);
        if !in_signature(source, idx) && !on_returned_jsx_line(source, idx) {
            return true;
        }
        let prefix = source[..idx].trim_end();
        let rest = source[idx + name.len()..].trim_start();
        let declared = ["const", "let", "var", "function"].iter().any(|keyword| {
            prefix
                .strip_suffix(keyword)
                .is_some_and(|head| head.chars().next_back().is_none_or(|ch| !is_ident(ch)))
        });
        let assigned = rest.starts_with('=') && !rest.starts_with("==") && !rest.starts_with("=>");
        let compound = [
            "+=", "-=", "*=", "/=", "%=", "++", "--", "&&=", "||=", "??=", "**=", "<<=", ">>=",
            ">>>=", "&=", "|=", "^=",
        ]
        .iter()
        .any(|op| rest.starts_with(op));
        let prefixed = prefix.ends_with("++") || prefix.ends_with("--");
        // `{ n: count }` renames the prop; `{ count: n }` binds `n` to
        // another prop.
        let renamed = rest.starts_with(':') && !rest.starts_with("::") && in_pattern;
        let bound_by_rename = prefix.ends_with(':') && in_pattern;
        declared || assigned || compound || prefixed || renamed || bound_by_rename
    })
}

/// Whether `idx` falls inside the owner's parameter list (`({ n }: { n:
/// number })`), pattern and type annotation alike.
fn in_signature(source: &str, idx: usize) -> bool {
    let Some(open) = source.find('(') else {
        return false;
    };
    let mut depth = 0usize;
    for (offset, ch) in source[open..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return idx > open && idx < open + offset;
                }
            }
            _ => {}
        }
    }
    false
}

/// Whether `idx` is on the owner's `return <...` line, the only line whose
/// reads arm selection evaluates.
fn on_returned_jsx_line(source: &str, idx: usize) -> bool {
    let start = source[..idx].rfind('\n').map_or(0, |pos| pos + 1);
    let end = source[idx..]
        .find('\n')
        .map_or(source.len(), |pos| idx + pos);
    source[start..end]
        .trim_start()
        .strip_prefix("return")
        .is_some_and(|rest| rest.trim_start().starts_with('<'))
}

/// Whether `idx` falls inside the destructuring pattern of the owner's first
/// parameter (`{ n, label }`), not its type annotation.
fn in_params(source: &str, idx: usize) -> bool {
    let Some(open) = source.find('(') else {
        return false;
    };
    let after = &source[open + 1..];
    let Some(brace) = after
        .find(|ch: char| !ch.is_whitespace())
        .filter(|offset| after[*offset..].starts_with('{'))
    else {
        return false;
    };
    let start = open + 1 + brace;
    source[start..]
        .find('}')
        .is_some_and(|close| idx > start && idx < start + close)
}
