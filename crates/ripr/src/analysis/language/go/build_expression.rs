//! Go directive bodies. A bounded truth table checks semantic equivalence
//! between modern and legacy syntax without relying on the current platform.
const MAX_BYTES: usize = 4096;
const MAX_NESTING: usize = 32;
// Limits of Go's go/build/constraint parser.
const MAX_MODERN_OPERANDS: usize = 1000;
const MAX_LEGACY_TERMS: usize = 101;
const MAX_TAGS: usize = 10;
const WORDS: usize = (1 << MAX_TAGS) / u64::BITS as usize;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Error {
    Invalid,
    TooComplex,
    Mismatch,
    Contradictory,
}

#[derive(Debug, Eq, PartialEq)]
struct Truth([u64; WORDS]);

impl Truth {
    const TRUE: Self = Self([u64::MAX; WORDS]);
    const FALSE: Self = Self([0; WORDS]);

    fn variable(index: usize) -> Self {
        // Bit i represents assignment i. The first six variables repeat their
        // patterns in every word; higher variables select entire words.
        const PATTERNS: [u64; 6] = [
            0xaaaa_aaaa_aaaa_aaaa,
            0xcccc_cccc_cccc_cccc,
            0xf0f0_f0f0_f0f0_f0f0,
            0xff00_ff00_ff00_ff00,
            0xffff_0000_ffff_0000,
            0xffff_ffff_0000_0000,
        ];
        if let Some(&pattern) = PATTERNS.get(index) {
            return Self([pattern; WORDS]);
        }
        Self(std::array::from_fn(|word| {
            if word & (1 << (index - PATTERNS.len())) == 0 {
                0
            } else {
                u64::MAX
            }
        }))
    }

    fn and(mut self, rhs: Self) -> Self {
        for (a, b) in self.0.iter_mut().zip(rhs.0) {
            *a &= b;
        }
        self
    }

    fn or(mut self, rhs: Self) -> Self {
        for (a, b) in self.0.iter_mut().zip(rhs.0) {
            *a |= b;
        }
        self
    }

    fn not(self) -> Self {
        Self(self.0.map(|bits| !bits))
    }
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct Expression<'a> {
    tags: Vec<&'a str>,
    truth: Truth,
}

impl Expression<'_> {
    /// A missing tag value remains unknown. Return a definite decision only if
    /// all assignments consistent with the supplied facts agree.
    pub(super) fn evaluate(&self, mut tag: impl FnMut(&str) -> Option<bool>) -> Option<bool> {
        let mut possible = Truth::TRUE;
        for (i, &name) in self.tags.iter().enumerate() {
            if let Some(value) = tag(name) {
                let matches = Truth::variable(i);
                possible = possible.and(if value { matches } else { matches.not() });
            }
        }
        let mut included = false;
        let mut excluded = false;
        for (possible, &result) in possible.0.into_iter().zip(&self.truth.0) {
            included |= possible & result != 0;
            excluded |= possible & !result != 0;
        }
        match (included, excluded) {
            (true, false) => Some(true),
            (false, true) => Some(false),
            _ => None,
        }
    }
}

/// Inputs are individual comment bodies with their directive prefixes removed.
/// Each legacy line is ANDed with the others, its space-separated options are
/// ORed, and comma-separated terms within an option are ANDed.
pub(super) fn parse<'a>(
    modern: Option<&'a str>,
    legacy: &[&'a str],
) -> Result<Option<Expression<'a>>, Error> {
    if legacy.len() > MAX_BYTES {
        return Err(Error::TooComplex);
    }
    let mut bytes = modern.map_or(0, str::len);
    for &body in legacy {
        bytes = bytes.saturating_add(body.len()).saturating_add(1);
    }
    if bytes > MAX_BYTES {
        return Err(Error::TooComplex);
    }
    let mut tags = Vec::new();
    let modern = modern
        .map(|body| Parser::parse(body, &mut tags))
        .transpose()?;
    let legacy = if legacy.is_empty() {
        None
    } else {
        let mut lines = Truth::TRUE;
        for &line in legacy {
            if line.trim().is_empty() || line.contains('\n') {
                return Err(Error::Invalid);
            }
            let mut term_count = 0;
            let mut alternatives = Truth::FALSE;
            for alternative in line.split_whitespace() {
                let mut terms = Truth::TRUE;
                for term in alternative.split(',') {
                    term_count += 1;
                    if term_count > MAX_LEGACY_TERMS {
                        return Err(Error::TooComplex);
                    }
                    let (positive, name) =
                        term.strip_prefix('!').map_or((true, term), |n| (false, n));
                    let value = variable(name, &mut tags)?;
                    terms = terms.and(if positive { value } else { value.not() });
                }
                alternatives = alternatives.or(terms);
            }
            lines = lines.and(alternatives);
        }
        Some(lines)
    };
    let truth = match (modern, legacy) {
        (Some(lhs), Some(rhs)) if lhs != rhs => return Err(Error::Mismatch),
        (None, None) => return Ok(None),
        (Some(value), _) | (None, Some(value)) => value,
    };
    if truth == Truth::FALSE {
        return Err(Error::Contradictory);
    }
    Ok(Some(Expression { truth, tags }))
}

/// Go's build tags permit Unicode letters and decimal digits, plus "_" and ".".
pub(super) fn valid_tag(tag: &str) -> bool {
    use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};
    !tag.is_empty()
        && tag.chars().all(|c| {
            if c.is_ascii() {
                return c.is_ascii_alphanumeric() || matches!(c, '_' | '.');
            }
            matches!(
                c.general_category(),
                GeneralCategory::UppercaseLetter
                    | GeneralCategory::LowercaseLetter
                    | GeneralCategory::TitlecaseLetter
                    | GeneralCategory::ModifierLetter
                    | GeneralCategory::OtherLetter
                    | GeneralCategory::DecimalNumber
            )
        })
}

fn variable<'a>(tag: &'a str, tags: &mut Vec<&'a str>) -> Result<Truth, Error> {
    if !valid_tag(tag) {
        return Err(Error::Invalid);
    }
    let index = match tags.iter().position(|&existing| existing == tag) {
        Some(index) => index,
        None if tags.len() < MAX_TAGS => {
            tags.push(tag);
            tags.len() - 1
        }
        None => return Err(Error::TooComplex),
    };
    Ok(Truth::variable(index))
}

struct Parser<'a, 'tags> {
    remaining: &'a str,
    tags: &'tags mut Vec<&'a str>,
    operands: usize,
}

impl<'a, 'tags> Parser<'a, 'tags> {
    fn parse(body: &'a str, tags: &'tags mut Vec<&'a str>) -> Result<Truth, Error> {
        if body.contains('\n') {
            return Err(Error::Invalid);
        }
        let mut parser = Self {
            remaining: body.trim(),
            tags,
            operands: 0,
        };
        let result = parser.or(0)?;
        if parser.remaining.is_empty() {
            Ok(result)
        } else {
            Err(Error::Invalid)
        }
    }

    fn consume(&mut self, token: &str) -> bool {
        self.remaining = self.remaining.trim_start_matches([' ', '\t']);
        if let Some(rest) = self.remaining.strip_prefix(token) {
            self.remaining = rest;
            true
        } else {
            false
        }
    }

    fn or(&mut self, depth: usize) -> Result<Truth, Error> {
        let mut left = self.and(depth)?;
        while self.consume("||") {
            left = left.or(self.and(depth)?);
        }
        Ok(left)
    }

    fn and(&mut self, depth: usize) -> Result<Truth, Error> {
        let mut left = self.unary(depth)?;
        while self.consume("&&") {
            left = left.and(self.unary(depth)?);
        }
        Ok(left)
    }

    fn unary(&mut self, depth: usize) -> Result<Truth, Error> {
        self.operands += 1;
        if self.operands > MAX_MODERN_OPERANDS {
            return Err(Error::TooComplex);
        }
        let negate = self.consume("!");
        let value = if self.consume("(") {
            if depth >= MAX_NESTING {
                return Err(Error::TooComplex);
            }
            let value = self.or(depth + 1)?;
            if !self.consume(")") {
                return Err(Error::Invalid);
            }
            value
        } else {
            let end = self
                .remaining
                .find(|c: char| c.is_whitespace() || matches!(c, '!' | '&' | '|' | '(' | ')'))
                .unwrap_or(self.remaining.len());
            let (tag, rest) = self.remaining.split_at(end);
            self.remaining = rest;
            variable(tag, self.tags)?
        };
        Ok(if negate { value.not() } else { value })
    }
}

#[cfg(test)]
#[path = "build_expression_tests.rs"]
mod tests;
