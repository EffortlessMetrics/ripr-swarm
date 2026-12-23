//! Closed integer arithmetic in a guard operand or a call argument, for the
//! guarded-arm reader (#17965; RIPR-SPEC-0260, "Understood guard forms").
//!
//! `elif size < 1024**3:` guards a line exactly as `elif size < 1073741824:`
//! does, and a parametrize row `1024 * 1024` binds exactly `1048576`, but the
//! readers only take a scalar literal. This module computes the value of an
//! expression built from nothing but integer literals, so the same readers
//! decide the row.
//!
//! The expression is read only when its value is the same on every run and
//! exact:
//!
//! - decimal integer literals (with `_` separators), unary `+`/`-`, binary
//!   `+`, `-`, `*`, `**` and parentheses;
//! - no name, call, attribute, subscript, string, float, or other operator.
//!   Division, floor division, modulo, shifts and bit operators are left
//!   unread rather than modelled;
//! - a `**` exponent must be non-negative (a negative one makes a float), and
//!   every intermediate value must fit the reader's integer range.
//!
//! Anything else answers `None`, which leaves the text as written: the guard
//! reader cannot decide it and the row keeps its credit.

/// The decimal spelling of `text` when it is a closed integer expression.
/// A plain literal answers `None`: the literal readers already take it, and
/// its spelling must not change.
pub(super) fn folded_integer(text: &str) -> Option<String> {
    let text = text.trim();
    if plain_integer(text) {
        return None;
    }
    let mut parser = Parser {
        bytes: text.as_bytes(),
        position: 0,
        depth: 0,
    };
    let value = parser.sum()?;
    parser.skip_spaces();
    (parser.position == parser.bytes.len()).then(|| value.to_string())
}

/// `text`, one `left <op> right` comparison whose operator spans
/// `operator_start..operator_start + operator_len`, with each operand that is
/// a closed integer expression respelled as its value. Returns the respelled
/// text and the operator's new start, or `None` when neither operand folds.
///
/// The comparison may sit inside grouping the caller has not removed
/// (`not (size < 1024**2)`), so the left operand is searched for after any
/// leading `not` and `(`, and the right operand before any trailing `)`.
pub(super) fn fold_comparison_operands(
    text: &str,
    operator_start: usize,
    operator_len: usize,
) -> Option<(String, usize)> {
    let left_side = text.get(..operator_start)?;
    let operator = text.get(operator_start..operator_start + operator_len)?;
    let right_side = text.get(operator_start + operator_len..)?;
    let left = fold_left(left_side);
    let right = fold_right(right_side);
    if left.is_none() && right.is_none() {
        return None;
    }
    let left = left.unwrap_or_else(|| left_side.to_string());
    let right = right.unwrap_or_else(|| right_side.to_string());
    let start = left.len();
    Some((format!("{left}{operator}{right}"), start))
}

/// The left side with its operand folded: the longest suffix that is a
/// closed integer expression, behind only `not` keywords and open brackets.
fn fold_left(side: &str) -> Option<String> {
    let mut start = 0;
    loop {
        let candidate = side.get(start..)?;
        if let Some(value) = folded_integer(candidate) {
            let prefix = &side[..start];
            // `not` needs its space back; a bracket reads either way.
            let gap = if prefix.is_empty() { "" } else { " " };
            return Some(format!("{prefix}{gap}{value} "));
        }
        let trimmed = candidate.trim_start();
        let offset = start + (candidate.len() - trimmed.len());
        if trimmed.starts_with('(') {
            start = offset + 1;
        } else if trimmed.starts_with("not ") || trimmed.starts_with("not(") {
            start = offset + 3;
        } else {
            return None;
        }
    }
}

/// The right side with its operand folded: the longest prefix that is a
/// closed integer expression, before only closing brackets.
fn fold_right(side: &str) -> Option<String> {
    let mut end = side.len();
    loop {
        let candidate = side.get(..end)?;
        if let Some(value) = folded_integer(candidate) {
            return Some(format!(" {value}{}", &side[end..]));
        }
        let trimmed = candidate.trim_end();
        if !trimmed.ends_with(')') {
            return None;
        }
        end = trimmed.len() - 1;
    }
}

/// An optionally signed run of digits and `_`: what the literal readers take.
fn plain_integer(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    !digits.is_empty() && digits.chars().all(|ch| ch.is_ascii_digit() || ch == '_')
}

/// Nesting allowed before the expression is refused; real constants nest a
/// level or two.
const MAX_DEPTH: usize = 16;

struct Parser<'a> {
    bytes: &'a [u8],
    position: usize,
    depth: usize,
}

impl Parser<'_> {
    fn skip_spaces(&mut self) {
        while self.bytes.get(self.position) == Some(&b' ') {
            self.position += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_spaces();
        self.bytes.get(self.position).copied()
    }

    /// Whether the next token is `**`.
    fn at_power(&mut self) -> bool {
        self.peek() == Some(b'*') && self.bytes.get(self.position + 1) == Some(&b'*')
    }

    /// `product (('+' | '-') product)*`
    fn sum(&mut self) -> Option<i128> {
        let mut value = self.product()?;
        loop {
            match self.peek() {
                Some(b'+') => {
                    self.position += 1;
                    value = value.checked_add(self.product()?)?;
                }
                Some(b'-') => {
                    self.position += 1;
                    value = value.checked_sub(self.product()?)?;
                }
                _ => return Some(value),
            }
        }
    }

    /// `unary ('*' unary)*`
    fn product(&mut self) -> Option<i128> {
        let mut value = self.unary()?;
        while self.peek() == Some(b'*') && !self.at_power() {
            self.position += 1;
            value = value.checked_mul(self.unary()?)?;
        }
        Some(value)
    }

    /// `('+' | '-') unary | power`: `-2**2` is `-(2**2)`.
    fn unary(&mut self) -> Option<i128> {
        match self.peek() {
            Some(b'-') => {
                self.position += 1;
                self.nested(Self::unary)?.checked_neg()
            }
            Some(b'+') => {
                self.position += 1;
                self.nested(Self::unary)
            }
            _ => self.power(),
        }
    }

    /// `atom ('**' unary)?`: the exponent binds to the right, and a negative
    /// one would make a float.
    fn power(&mut self) -> Option<i128> {
        let base = self.atom()?;
        if !self.at_power() {
            return Some(base);
        }
        self.position += 2;
        let exponent = u32::try_from(self.nested(Self::unary)?).ok()?;
        base.checked_pow(exponent)
    }

    /// A decimal integer literal or a parenthesized sum.
    fn atom(&mut self) -> Option<i128> {
        if self.peek()? == b'(' {
            self.position += 1;
            let value = self.nested(Self::sum)?;
            if self.peek()? != b')' {
                return None;
            }
            self.position += 1;
            return Some(value);
        }
        let start = self.position;
        while self
            .bytes
            .get(self.position)
            .is_some_and(|byte| byte.is_ascii_digit() || *byte == b'_')
        {
            self.position += 1;
        }
        let literal = std::str::from_utf8(self.bytes.get(start..self.position)?).ok()?;
        // A following letter or `.` makes this a float, a prefixed literal
        // (`0x10`), an imaginary number or an attribute: none is read.
        if self
            .bytes
            .get(self.position)
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'.')
        {
            return None;
        }
        decimal_integer(literal)
    }

    fn nested(&mut self, parse: fn(&mut Self) -> Option<i128>) -> Option<i128> {
        if self.depth >= MAX_DEPTH {
            return None;
        }
        self.depth += 1;
        let value = parse(self);
        self.depth -= 1;
        value
    }
}

/// A Python decimal integer literal: digits with single `_` separators
/// between them, and no leading zero unless the value is zero.
fn decimal_integer(literal: &str) -> Option<i128> {
    if literal.is_empty()
        || literal.starts_with('_')
        || literal.ends_with('_')
        || literal.contains("__")
    {
        return None;
    }
    let digits: String = literal.chars().filter(|ch| *ch != '_').collect();
    if digits.len() > 1 && digits.starts_with('0') && digits.chars().any(|ch| ch != '0') {
        return None;
    }
    digits.parse().ok()
}
