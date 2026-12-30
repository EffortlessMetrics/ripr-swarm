//! Pre-parse budget for oversized decimal integer literals (#20754).
//!
//! `rustpython_parser` builds `num_bigint::BigInt` values for integer literals.
//! Decimal parsing there is quadratic in digit count, so a multi-megabyte literal
//! can stall analysis for minutes. CPython 3.11+ refuses decimal integer literals
//! longer than 4,300 digits by default (`sys.set_int_max_str_digits`); the preview
//! adapter declines such literals before invoking the parser and surfaces the same
//! `parse_budget:` limitation contract as bracket and tree-depth budgets (#4109).

/// Most decimal digits accepted in one plain integer literal, matching CPython's
/// default `int_max_str_digits` for decimal strings.
pub(in crate::analysis::language::python) const MAX_PYTHON_DECIMAL_INTEGER_DIGITS: usize = 4300;

/// Refuse `source` before `rustpython_parser` when a decimal integer literal
/// exceeds [`MAX_PYTHON_DECIMAL_INTEGER_DIGITS`].
pub(in crate::analysis::language::python) fn decimal_integer_budget_reason(
    source: &str,
) -> Option<String> {
    if may_hold_a_long_literal(source.as_bytes())
        && scan_decimal_digits(source.as_bytes()) > MAX_PYTHON_DECIMAL_INTEGER_DIGITS
    {
        return Some(format!(
            "parse_budget: decimal integer literal exceeded {MAX_PYTHON_DECIMAL_INTEGER_DIGITS} digits"
        ));
    }
    None
}

/// Whether two bytes in a row, sampled at a distance that no over-long literal
/// can hide between, can belong to a number. Every lex asks first, so the full
/// scan runs only on a source that holds such a run.
fn may_hold_a_long_literal(bytes: &[u8]) -> bool {
    const STEP: usize = MAX_PYTHON_DECIMAL_INTEGER_DIGITS / 2;
    let mut previous = false;
    bytes.iter().step_by(STEP).any(|byte| {
        let digit = byte.is_ascii_digit() || *byte == b'_';
        std::mem::replace(&mut previous, digit) && digit
    })
}

#[derive(Clone, Copy)]
enum ScanMode {
    Code,
    Comment,
    String {
        quote: u8,
        triple: bool,
        raw: bool,
        format: bool,
        escaped: bool,
        field: Option<FStringField>,
    },
}

/// An open f-string replacement field.
#[derive(Clone, Copy)]
struct FStringField {
    start: usize,
    braces: usize,
    quote: Option<u8>,
}

enum FieldStep {
    Literal(usize),
    Open(Option<FStringField>),
    Closed(usize),
}

/// Maximum decimal digits in any code-mode integer literal.
fn scan_decimal_digits(bytes: &[u8]) -> usize {
    scan_decimal_digits_range(bytes, 0, bytes.len())
}

fn scan_decimal_digits_range(bytes: &[u8], start: usize, end: usize) -> usize {
    let Some(slice) = bytes.get(start..end) else {
        return 0;
    };
    let mut index = 0usize;
    let mut mode = ScanMode::Code;
    let mut max_digits = 0usize;
    while index < slice.len() {
        match mode {
            ScanMode::Comment => {
                if byte_ends_line(slice, index) {
                    mode = ScanMode::Code;
                }
                index += 1;
            }
            ScanMode::String {
                quote,
                triple,
                raw,
                format,
                escaped,
                field,
            } => {
                if !raw && escaped {
                    mode = ScanMode::String {
                        quote,
                        triple,
                        raw,
                        format,
                        escaped: false,
                        field,
                    };
                    index += 1;
                    continue;
                }
                if !raw && slice[index] == b'\\' {
                    mode = ScanMode::String {
                        quote,
                        triple,
                        raw,
                        format,
                        escaped: true,
                        field,
                    };
                    index += 1;
                    continue;
                }
                if slice[index] == quote && raw_quote_can_terminate(slice, index, raw) {
                    let closing = if triple { 3 } else { 1 };
                    if slice
                        .get(index..index + closing)
                        .is_some_and(|run| run.iter().all(|&next| next == quote))
                    {
                        if let Some(open) = field {
                            let field_max =
                                scan_decimal_digits_range(bytes, start + open.start, start + index);
                            max_digits = max_digits.max(field_max);
                            if max_digits > MAX_PYTHON_DECIMAL_INTEGER_DIGITS {
                                return max_digits;
                            }
                        }
                        mode = ScanMode::Code;
                        index += closing;
                        continue;
                    }
                }
                let mut step = 1usize;
                let mut field = field;
                if format {
                    match fstring_byte(slice, index, field) {
                        FieldStep::Literal(consumed) => step = consumed,
                        FieldStep::Open(next) => field = next,
                        FieldStep::Closed(field_start) => {
                            let field_max = scan_decimal_digits_range(
                                bytes,
                                start + field_start,
                                start + index,
                            );
                            max_digits = max_digits.max(field_max);
                            if max_digits > MAX_PYTHON_DECIMAL_INTEGER_DIGITS {
                                return max_digits;
                            }
                            field = None;
                        }
                    }
                }
                mode = ScanMode::String {
                    quote,
                    triple,
                    raw,
                    format,
                    escaped: false,
                    field,
                };
                index += step;
            }
            ScanMode::Code => {
                if slice[index] == b'#' {
                    mode = ScanMode::Comment;
                    index += 1;
                    continue;
                }
                if slice[index] == b'\'' || slice[index] == b'"' {
                    let triple = index + 2 < slice.len()
                        && slice[index + 1] == slice[index]
                        && slice[index + 2] == slice[index];
                    let (raw, format) = string_prefix(slice, index);
                    mode = ScanMode::String {
                        quote: slice[index],
                        triple,
                        raw,
                        format,
                        escaped: false,
                        field: None,
                    };
                    index += if triple { 3 } else { 1 };
                    continue;
                }
                if slice[index].is_ascii_digit()
                    || (slice[index] == b'.'
                        && slice
                            .get(index + 1)
                            .is_some_and(|next| next.is_ascii_digit()))
                {
                    let token = scan_numeric_token(slice, index);
                    if let Some(run) = token.plain_decimal_digits {
                        max_digits = max_digits.max(run);
                        if max_digits > MAX_PYTHON_DECIMAL_INTEGER_DIGITS {
                            return max_digits;
                        }
                    }
                    index += token.consumed.max(1);
                    continue;
                }
                index += 1;
            }
        }
    }
    max_digits
}

fn fstring_byte(bytes: &[u8], index: usize, field: Option<FStringField>) -> FieldStep {
    let byte = bytes[index];
    let Some(mut open) = field else {
        return match byte {
            b'{' | b'}' if bytes.get(index + 1) == Some(&byte) => FieldStep::Literal(2),
            b'{' => FieldStep::Open(Some(FStringField {
                start: index + 1,
                braces: 1,
                quote: None,
            })),
            _ => FieldStep::Literal(1),
        };
    };
    match (open.quote, byte) {
        (Some(inner), _) if byte == inner => {
            open.quote = None;
        }
        (Some(_), _) => {}
        (None, b'\'' | b'"') => open.quote = Some(byte),
        (None, b'{') => open.braces += 1,
        (None, b'}') if open.braces == 1 => return FieldStep::Closed(open.start),
        (None, b'}') => open.braces -= 1,
        (None, _) => {}
    }
    FieldStep::Open(Some(open))
}

struct NumericToken {
    consumed: usize,
    plain_decimal_digits: Option<usize>,
}

/// One numeric literal at `start`: counts digits only for plain decimal integers.
fn scan_numeric_token(bytes: &[u8], start: usize) -> NumericToken {
    if bytes[start] == b'.' {
        return scan_float_fraction(bytes, start);
    }
    if preceded_by_identifier(bytes, start) {
        return NumericToken {
            consumed: 1,
            plain_decimal_digits: None,
        };
    }
    if bytes[start] == b'0'
        && matches!(
            bytes.get(start + 1),
            Some(b'x' | b'X' | b'o' | b'O' | b'b' | b'B')
        )
    {
        return scan_radix_literal(bytes, start);
    }
    let mut index = start;
    let digits = match read_decimal_digits(bytes, &mut index) {
        Some(count) => count,
        None => {
            return NumericToken {
                consumed: 1,
                plain_decimal_digits: None,
            };
        }
    };
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        if next_is_digit(bytes, index) {
            index = skip_fraction_and_exponent(bytes, index);
        } else if matches!(bytes.get(index), Some(b'e' | b'E')) {
            index = skip_exponent(bytes, index + 1);
        }
        return NumericToken {
            consumed: index - start,
            plain_decimal_digits: None,
        };
    }
    if exponent_starts(bytes, index) {
        let end = skip_exponent(bytes, index + 1);
        return NumericToken {
            consumed: end - start,
            plain_decimal_digits: None,
        };
    }
    if matches!(bytes.get(index), Some(b'j' | b'J')) {
        return NumericToken {
            consumed: index + 1 - start,
            plain_decimal_digits: None,
        };
    }
    if matches!(bytes.get(index), Some(b'l' | b'L')) {
        index += 1;
    }
    NumericToken {
        consumed: index - start,
        plain_decimal_digits: Some(digits),
    }
}

fn scan_float_fraction(bytes: &[u8], start: usize) -> NumericToken {
    let mut index = start + 1;
    while let Some(byte) = bytes.get(index) {
        if byte.is_ascii_digit() || *byte == b'_' {
            index += 1;
        } else {
            break;
        }
    }
    if matches!(bytes.get(index), Some(b'e' | b'E')) {
        index = skip_exponent(bytes, index + 1);
    }
    NumericToken {
        consumed: index - start,
        plain_decimal_digits: None,
    }
}

fn scan_radix_literal(bytes: &[u8], start: usize) -> NumericToken {
    let mut index = start + 2;
    while let Some(byte) = bytes.get(index) {
        if byte.is_ascii_alphanumeric() || *byte == b'_' {
            index += 1;
        } else {
            break;
        }
    }
    NumericToken {
        consumed: index - start,
        plain_decimal_digits: None,
    }
}

fn read_decimal_digits(bytes: &[u8], index: &mut usize) -> Option<usize> {
    let start = *index;
    let mut digits = 0usize;
    while *index < bytes.len() {
        match bytes[*index] {
            b'0'..=b'9' => {
                digits += 1;
                *index += 1;
            }
            b'_' if next_is_digit(bytes, *index + 1) => *index += 1,
            _ => break,
        }
    }
    if digits == 0 || *index == start {
        None
    } else {
        Some(digits)
    }
}

fn skip_fraction_and_exponent(bytes: &[u8], mut index: usize) -> usize {
    while let Some(byte) = bytes.get(index) {
        if byte.is_ascii_digit() || *byte == b'_' {
            index += 1;
        } else {
            break;
        }
    }
    if matches!(bytes.get(index), Some(b'e' | b'E')) {
        index = skip_exponent(bytes, index + 1);
    }
    index
}

fn skip_exponent(bytes: &[u8], mut index: usize) -> usize {
    if matches!(bytes.get(index), Some(b'+' | b'-')) {
        index += 1;
    }
    while let Some(byte) = bytes.get(index) {
        if byte.is_ascii_digit() || *byte == b'_' {
            index += 1;
        } else {
            break;
        }
    }
    index
}

/// An `e` that digits follow, with or without a sign, as the lexer decides:
/// in `999else 2` the digits are an integer in front of a keyword.
fn exponent_starts(bytes: &[u8], index: usize) -> bool {
    matches!(bytes.get(index), Some(b'e' | b'E'))
        && match bytes.get(index + 1) {
            Some(b'+' | b'-') => next_is_digit(bytes, index + 2),
            _ => next_is_digit(bytes, index + 1),
        }
}

fn next_is_digit(bytes: &[u8], index: usize) -> bool {
    bytes.get(index).is_some_and(|byte| byte.is_ascii_digit())
}

fn preceded_by_identifier(bytes: &[u8], index: usize) -> bool {
    if index == 0 {
        return false;
    }
    let previous = bytes[index - 1];
    previous.is_ascii_alphanumeric() || previous == b'_' || !previous.is_ascii()
}

fn byte_ends_line(bytes: &[u8], index: usize) -> bool {
    matches!(bytes[index], b'\n') || (bytes[index] == b'\r' && bytes.get(index + 1) != Some(&b'\n'))
}

fn raw_quote_can_terminate(bytes: &[u8], index: usize, raw: bool) -> bool {
    if !raw {
        return true;
    }
    let mut slashes = 0usize;
    let mut cursor = index;
    while cursor > 0 && bytes[cursor - 1] == b'\\' {
        slashes += 1;
        cursor -= 1;
    }
    slashes.is_multiple_of(2)
}

fn string_prefix(bytes: &[u8], quote_index: usize) -> (bool, bool) {
    let mut start = quote_index;
    while start > 0
        && matches!(
            bytes[start - 1],
            b'r' | b'R' | b'u' | b'U' | b'b' | b'B' | b'f' | b'F'
        )
    {
        start -= 1;
    }
    if start > 0 {
        let previous = bytes[start - 1];
        if previous.is_ascii_alphanumeric() || previous == b'_' || !previous.is_ascii() {
            return (false, false);
        }
    }
    let prefix = &bytes[start..quote_index];
    (
        prefix.iter().any(|byte| matches!(byte, b'r' | b'R')),
        prefix.iter().any(|byte| matches!(byte, b'f' | b'F')),
    )
}

#[cfg(test)]
#[path = "decimal_integer_budget/tests.rs"]
mod tests;
