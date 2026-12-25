//! A case-only edit to the text of a format string (#20313).
//!
//! `return "%s has %d items" % (kind, n)` to `"%s has %d Items"` changes the
//! case of the result and nothing else, so `.lower()` hides it, as it does
//! for a plain literal. A letter inside a field (`%d`, `{name}`, `{n:x}`) is
//! code: its case picks another conversion or name (#19496).

use super::super::source_utils::text_for_range;
use rustpython_parser::ast::{self, Constant, Expr, Mod, Ranged};
use rustpython_parser::{Mode, parse};
use std::ops::Range;

/// How a template spells its fields.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fields {
    Percent,
    Braces,
}

/// The literal of `"..." % args`, `"...".format(args)` or `f"..."` that is
/// the whole value, as source text, and the text after it.
struct Template {
    fields: Fields,
    literal: String,
    rest: String,
}

/// Whether both lines return or yield the same template with the same
/// arguments, and only ASCII letters outside its fields change case.
pub(super) fn template_case_only(old: &str, new: &str) -> bool {
    let value = |line: &str| {
        ["return ", "yield "].into_iter().find_map(|keyword| {
            line.strip_prefix(keyword)
                .map(|value| (keyword, template(value)))
        })
    };
    let (Some((old_keyword, Some(old))), Some((new_keyword, Some(new)))) = (value(old), value(new))
    else {
        return false;
    };
    if old_keyword != new_keyword
        || old.fields != new.fields
        || old.rest != new.rest
        || !old.literal.eq_ignore_ascii_case(&new.literal)
    {
        return false;
    }
    let changed: Vec<usize> = old
        .literal
        .bytes()
        .zip(new.literal.bytes())
        .enumerate()
        .filter(|(_, (a, b))| a != b)
        .map(|(at, _)| at)
        .collect();
    let Some(spans) = field_spans(&old.literal, old.fields) else {
        return false;
    };
    !changed.is_empty()
        && !changed
            .iter()
            .any(|at| spans.iter().any(|span| span.contains(at)))
}

fn template(value: &str) -> Option<Template> {
    let value = value.trim();
    let Mod::Expression(expression) = parse(value, Mode::Expression, "<returned value>").ok()?
    else {
        return None;
    };
    let is_text = |expr: &Expr| {
        matches!(
            expr,
            Expr::Constant(ast::ExprConstant {
                value: Constant::Str(_),
                ..
            })
        )
    };
    let (fields, literal) = match expression.body.as_ref() {
        Expr::JoinedStr(joined) => (Fields::Braces, joined.range()),
        Expr::BinOp(format) if format.op == ast::Operator::Mod && is_text(&format.left) => {
            (Fields::Percent, format.left.range())
        }
        Expr::Call(call) => match call.func.as_ref() {
            Expr::Attribute(method)
                if method.attr.as_str() == "format" && is_text(&method.value) =>
            {
                (Fields::Braces, method.value.range())
            }
            _ => return None,
        },
        _ => return None,
    };
    let text = text_for_range(value, literal);
    let quote = text.find(['"', '\''])?;
    // One literal, spelled plainly: an escape (`\n`) or a raw or implicitly
    // joined literal has letters that are not text.
    let mark = text.as_bytes()[quote] as char;
    let prefix = &text[..quote];
    let plain = (prefix.is_empty() || prefix.eq_ignore_ascii_case("f"))
        && !text.contains('\\')
        && text.matches(mark).count() == 2
        && text.ends_with(mark);
    plain.then(|| Template {
        fields,
        rest: value.replacen(&text, prefix, 1),
        literal: text[quote..].to_string(),
    })
}

/// The byte ranges of the fields in a template; None when one does not end.
fn field_spans(text: &str, fields: Fields) -> Option<Vec<Range<usize>>> {
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut at = 0usize;
    while at < bytes.len() {
        let open = match fields {
            Fields::Percent => b'%',
            Fields::Braces => b'{',
        };
        if bytes[at] != open {
            at += 1;
            continue;
        }
        if bytes.get(at + 1) == Some(&open) {
            at += 2;
            continue;
        }
        let end = match fields {
            Fields::Percent => percent_field_end(bytes, at)?,
            Fields::Braces => {
                let mut depth = 0usize;
                bytes[at..].iter().position(|byte| {
                    match byte {
                        b'{' => depth += 1,
                        b'}' => depth -= 1,
                        _ => {}
                    }
                    depth == 0
                })? + at
                    + 1
            }
        };
        spans.push(at..end);
        at = end;
    }
    Some(spans)
}

/// The end of a `%` conversion: `%`, an optional `(name)`, flags, width,
/// precision and length letters, then the conversion letter.
fn percent_field_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut at = start + 1;
    if bytes.get(at) == Some(&b'(') {
        at += bytes[at..].iter().position(|byte| *byte == b')')? + 1;
    }
    while bytes
        .get(at)
        .is_some_and(|byte| byte.is_ascii_digit() || b"#-+ .*hlL".contains(byte))
    {
        at += 1;
    }
    bytes.get(at).map(|_| at + 1)
}
