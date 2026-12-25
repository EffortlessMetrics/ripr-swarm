use super::mask_with_char_literals;
use crate::analysis::facts::LiteralFact;

pub(crate) fn extract_literals(body: &str) -> Vec<String> {
    let mut literals = extract_literal_facts(body, 1)
        .into_iter()
        .map(|literal| literal.value)
        .collect::<Vec<_>>();
    literals.sort();
    literals.dedup();
    literals
}

pub(crate) fn extract_literal_facts(body: &str, start_line: usize) -> Vec<LiteralFact> {
    // Comments (line and block, nested) and string contents are erased
    // before scanning so commented-out numbers never become evidence.
    // Masking preserves newlines and byte layout, so line attribution
    // stays exact.
    let (masked, char_literals) = mask_with_char_literals(body);
    let mut literals = char_literal_facts(body, &char_literals, start_line);
    for (offset, line) in masked.lines().enumerate() {
        let mut cursor = 0;
        while cursor < line.len() {
            if let Some((literal, next_cursor)) = numeric_literal_at(line, cursor) {
                literals.push(LiteralFact {
                    line: start_line + offset,
                    value: literal,
                });
                cursor = next_cursor;
            } else if let Some(ch) = line[cursor..].chars().next() {
                cursor += ch.len_utf8();
            } else {
                break;
            }
        }
    }
    literals.sort_by(|a, b| a.line.cmp(&b.line).then(a.value.cmp(&b.value)));
    literals.dedup_by(|a, b| a.line == b.line && a.value == b.value);
    literals
}

/// Character and byte literals (`'9'`, `b'9'`) read back from the spans the
/// mask erased. A boundary such as `digit > b'9'` is a literal boundary;
/// masking alone would hide it and leave infection unknown.
fn char_literal_facts(body: &str, spans: &[(usize, usize)], start_line: usize) -> Vec<LiteralFact> {
    let bytes = body.as_bytes();
    // Spans arrive in source order, so lines are counted once, forward.
    let (mut counted, mut line) = (0, start_line);
    spans
        .iter()
        .filter_map(|&(quote, close)| {
            line += bytes
                .get(counted..quote)?
                .iter()
                .filter(|byte| **byte == b'\n')
                .count();
            counted = quote;
            let literal = body.get(quote..=close)?;
            let byte_prefix = quote
                .checked_sub(1)
                .is_some_and(|prefix| bytes[prefix] == b'b')
                && quote.checked_sub(2).is_none_or(|before| {
                    !((bytes[before].is_ascii_alphanumeric() || !bytes[before].is_ascii())
                        || bytes[before] == b'_')
                });
            Some(LiteralFact {
                line,
                value: if byte_prefix {
                    format!("b{literal}")
                } else {
                    literal.to_string()
                },
            })
        })
        .collect()
}

fn numeric_literal_at(line: &str, cursor: usize) -> Option<(String, usize)> {
    let rest = line.get(cursor..)?;
    let first = rest.chars().next()?;
    let negative = first == '-';
    if negative && !is_unary_minus_context(line, cursor) {
        return None;
    }

    let mut current = cursor + if negative { first.len_utf8() } else { 0 };
    let digit = line.get(current..)?.chars().next()?;
    if !digit.is_ascii_digit() || is_identifier_tail_before(line, cursor) {
        return None;
    }

    let numeric_start = cursor;
    if digit == '0' {
        let prefix_cursor = current + digit.len_utf8();
        if let Some((radix, prefix_len)) = radix_prefix(line, prefix_cursor) {
            let digit_start = prefix_cursor + prefix_len;
            let digit_end = consume_digits_and_underscores(line, digit_start, radix);
            if contains_digit_for_radix(&line[digit_start..digit_end], radix) {
                let numeric_end = digit_end;
                let next_cursor = consume_literal_suffix(line, digit_end);
                let value = canonical_radix_literal(&line[numeric_start..numeric_end]);
                return Some((value, next_cursor));
            }
            return None;
        }
    }

    current = consume_digits_and_underscores(line, current, 10);

    if line
        .get(current..)
        .is_some_and(|suffix| suffix.starts_with('.'))
        && line
            .get(current + 1..)
            .and_then(|suffix| suffix.chars().next())
            .is_some_and(|ch| ch.is_ascii_digit())
    {
        current += 1;
        current = consume_digits_and_underscores(line, current, 10);
    }

    if line
        .get(current..)
        .and_then(|suffix| suffix.chars().next())
        .is_some_and(|ch| matches!(ch, 'e' | 'E'))
    {
        let exponent_start = current;
        let mut exponent_cursor = current + 1;
        if line
            .get(exponent_cursor..)
            .and_then(|suffix| suffix.chars().next())
            .is_some_and(|ch| matches!(ch, '+' | '-'))
        {
            exponent_cursor += 1;
        }
        let exponent_digits = consume_digits_and_underscores(line, exponent_cursor, 10);
        if contains_digit_for_radix(&line[exponent_cursor..exponent_digits], 10) {
            current = exponent_digits;
        } else {
            current = exponent_start;
        }
    }

    let numeric_end = current;
    let next_cursor = consume_literal_suffix(line, current);
    let value = canonical_decimal_literal(&line[numeric_start..numeric_end]);
    Some((value, next_cursor))
}

fn consume_digits_and_underscores(line: &str, mut cursor: usize, radix: u32) -> usize {
    while let Some(ch) = line.get(cursor..).and_then(|suffix| suffix.chars().next()) {
        if ch == '_' || ch.is_digit(radix) {
            cursor += ch.len_utf8();
        } else {
            break;
        }
    }
    cursor
}

fn consume_literal_suffix(line: &str, mut cursor: usize) -> usize {
    while let Some(ch) = line.get(cursor..).and_then(|suffix| suffix.chars().next()) {
        if ch == '_' || crate::analysis::is_name_letter(ch) {
            cursor += ch.len_utf8();
        } else {
            break;
        }
    }
    cursor
}

fn contains_digit_for_radix(value: &str, radix: u32) -> bool {
    value.chars().any(|ch| ch.is_digit(radix))
}

fn radix_prefix(line: &str, cursor: usize) -> Option<(u32, usize)> {
    let suffix = line.get(cursor..)?;
    if suffix.starts_with('x') || suffix.starts_with('X') {
        Some((16, 1))
    } else if suffix.starts_with('o') || suffix.starts_with('O') {
        Some((8, 1))
    } else if suffix.starts_with('b') || suffix.starts_with('B') {
        Some((2, 1))
    } else {
        None
    }
}

fn canonical_decimal_literal(raw: &str) -> String {
    raw.chars()
        .filter(|ch| *ch != '_')
        .flat_map(char::to_lowercase)
        .collect()
}

fn canonical_radix_literal(raw: &str) -> String {
    raw.chars()
        .filter(|ch| *ch != '_')
        .flat_map(char::to_lowercase)
        .collect()
}

fn is_unary_minus_context(line: &str, cursor: usize) -> bool {
    line[..cursor]
        .chars()
        .rev()
        .find(|ch| !ch.is_whitespace())
        .is_none_or(|ch| {
            matches!(
                ch,
                '(' | '['
                    | '{'
                    | ','
                    | '='
                    | '!'
                    | '<'
                    | '>'
                    | '&'
                    | '|'
                    | '+'
                    | '-'
                    | '*'
                    | '/'
                    | '%'
                    | ':'
                    | ';'
            )
        })
}

fn is_identifier_tail_before(line: &str, cursor: usize) -> bool {
    line[..cursor]
        .chars()
        .next_back()
        .is_some_and(|ch| ch == '_' || crate::analysis::is_name_letter(ch))
}

#[cfg(test)]
mod tests;
