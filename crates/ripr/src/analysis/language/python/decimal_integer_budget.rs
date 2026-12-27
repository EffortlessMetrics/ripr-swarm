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
    if scan_decimal_digits(source.as_bytes()) > MAX_PYTHON_DECIMAL_INTEGER_DIGITS {
        return Some(format!(
            "parse_budget: decimal integer literal exceeded {MAX_PYTHON_DECIMAL_INTEGER_DIGITS} digits"
        ));
    }
    None
}

#[derive(Clone, Copy)]
enum ScanMode {
    Code,
    Comment,
    String {
        quote: u8,
        triple: bool,
        raw: bool,
        escaped: bool,
    },
}

/// Maximum decimal digits in any code-mode integer literal.
fn scan_decimal_digits(bytes: &[u8]) -> usize {
    let mut index = 0usize;
    let mut mode = ScanMode::Code;
    let mut max_digits = 0usize;
    while index < bytes.len() {
        match mode {
            ScanMode::Comment => {
                if byte_ends_line(bytes, index) {
                    mode = ScanMode::Code;
                }
                index += 1;
            }
            ScanMode::String {
                quote,
                triple,
                raw,
                escaped,
            } => {
                if !raw && escaped {
                    mode = ScanMode::String {
                        quote,
                        triple,
                        raw,
                        escaped: false,
                    };
                    index += 1;
                    continue;
                }
                if !raw && bytes[index] == b'\\' {
                    mode = ScanMode::String {
                        quote,
                        triple,
                        raw,
                        escaped: true,
                    };
                    index += 1;
                    continue;
                }
                if bytes[index] == quote && raw_quote_can_terminate(bytes, index, raw) {
                    let closing = if triple { 3 } else { 1 };
                    if bytes
                        .get(index..index + closing)
                        .is_some_and(|run| run.iter().all(|&next| next == quote))
                    {
                        mode = ScanMode::Code;
                        index += closing;
                        continue;
                    }
                }
                mode = ScanMode::String {
                    quote,
                    triple,
                    raw,
                    escaped: false,
                };
                index += 1;
            }
            ScanMode::Code => {
                if bytes[index] == b'#' {
                    mode = ScanMode::Comment;
                    index += 1;
                    continue;
                }
                if bytes[index] == b'\'' || bytes[index] == b'"' {
                    let triple = index + 2 < bytes.len()
                        && bytes[index + 1] == bytes[index]
                        && bytes[index + 2] == bytes[index];
                    let (raw, _) = string_prefix(bytes, index);
                    mode = ScanMode::String {
                        quote: bytes[index],
                        triple,
                        raw,
                        escaped: false,
                    };
                    index += if triple { 3 } else { 1 };
                    continue;
                }
                if bytes[index].is_ascii_digit()
                    || (bytes[index] == b'.'
                        && bytes
                            .get(index + 1)
                            .is_some_and(|next| next.is_ascii_digit()))
                {
                    let token = scan_numeric_token(bytes, index);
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
    if bytes.get(index) == Some(&b'.') && next_is_digit(bytes, index + 1) {
        index += 1;
        let end = skip_fraction_and_exponent(bytes, index);
        return NumericToken {
            consumed: end - start,
            plain_decimal_digits: None,
        };
    }
    if matches!(bytes.get(index), Some(b'e' | b'E')) {
        let end = skip_exponent(bytes, index + 1);
        return NumericToken {
            consumed: end - start,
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
