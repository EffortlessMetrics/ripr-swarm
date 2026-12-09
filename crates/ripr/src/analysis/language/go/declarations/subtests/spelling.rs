//! The first selector terms cover printable ASCII and Go whitespace. A literal
//! with an unverified rewrite still has an exact source occurrence.
use super::SelectorLimit;

pub(super) fn component(literal: &str) -> Result<String, SelectorLimit> {
    let mut out = String::new();
    let raw = literal.starts_with('`');
    let mut text = literal
        .get(1..literal.len().saturating_sub(1))
        .ok_or(SelectorLimit::UnsupportedLiteral)?
        .chars();
    while let Some(c) = text.next() {
        if raw && c == '\r' {
            continue;
        }
        let c = if !raw && c == '\\' {
            escape(&mut text).ok_or(SelectorLimit::UnsupportedLiteral)?
        } else {
            c
        };
        if c == '/' {
            return Err(SelectorLimit::Slash);
        }
        if matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{b}' | '\u{c}') {
            out.push('_');
        } else if c.is_ascii_graphic() {
            out.push(c);
        } else {
            return Err(SelectorLimit::UnsupportedLiteral);
        }
    }
    if out.is_empty() {
        return Err(SelectorLimit::Empty);
    }
    if out
        .rsplit_once('#')
        .is_some_and(|(_, tail)| tail.len() >= 2 && tail.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(SelectorLimit::NumberedSuffix);
    }
    Ok(out)
}

fn escape(chars: &mut std::str::Chars<'_>) -> Option<char> {
    let first = chars.next()?;
    let (base, digits, mut value) = match first {
        't' => return Some('\t'),
        'n' => return Some('\n'),
        'r' => return Some('\r'),
        'v' => return Some('\u{b}'),
        'f' => return Some('\u{c}'),
        '\\' | '"' => return Some(first),
        'x' => (16, 2, 0),
        'u' => (16, 4, 0),
        'U' => (16, 8, 0),
        '0'..='7' => (8, 2, first.to_digit(8)?),
        _ => return None,
    };
    for _ in 0..digits {
        value = value
            .checked_mul(base)?
            .checked_add(chars.next()?.to_digit(base)?)?;
    }
    char::from_u32(value)
}
