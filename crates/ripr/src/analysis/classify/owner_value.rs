//! #12716: a pinned literal that tells neither version of the owner apart.
//!
//! An owner-return pin credits a test that compares the owner's call with a
//! literal. A literal pinned to the value the owner returned before the diff
//! discriminates the change: the test passes before and fails after. So does a
//! literal pinned to the value it returns after. A literal that is neither,
//! `assert_eq!(checked_div(17, 5), Ok(9))` against a tail that moved from
//! `Ok(4)` to `Ok(3)`, fails on both versions and cannot notice the change.
//!
//! This module answers one question over a deliberately closed subset: does
//! the owner, before and after the diff, run on the call's literal arguments,
//! provably return something other than the pinned value? Anything it cannot
//! evaluate, including a diff with no old line, answers "no evidence" and
//! leaves today's reading untouched, so the actionability flip stays
//! fail-closed and no shape it cannot judge gains a refusal.
//!
//! The subset:
//! - the owner is `fn name(p: int, ..) -> .. { guards; tail }` where every
//!   parameter is a plain `ident: <one integer type>`;
//! - a guard is `if COND { return RET; }`, a `COND` being comparisons of
//!   integer expressions joined by `&&` / `||`;
//! - an integer expression is decimal literals and parameters joined by
//!   `+ - * / %`, unary `-` and parentheses, checked in the parameter type;
//! - `RET` and the tail are an integer expression, `Ok(expr)`, `Some(expr)`,
//!   `Err(..)` or `None`.
//!
//! An overflow, a division by zero, a suffixed or non-decimal literal, a
//! statement of any other kind, a name that is not a parameter and any call
//! argument that is not a plain decimal literal make the answer "no evidence".
//! The shared `value_transfer` evaluator is untyped and credit-only, so it
//! cannot say that `u8` arithmetic overflowed; this one is typed.

/// An arithmetic panic Rust raises whatever the overflow-check setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ArithmeticPanic {
    DivideByZero,
    RemainderByZero,
    DivideOverflow,
    RemainderOverflow,
}

/// A value the closed subset can compute.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Outcome {
    Plain(i128),
    /// A float, bool or string literal (RIPR-SPEC-0197 early-return literal
    /// guards); only the `&str` reading produces it.
    Lit(Lit),
    Ok(i128),
    Some(i128),
    /// `Err(..)`: the payload is not evaluated.
    Err,
    /// The scalar payload of the one requested and authenticated enum variant.
    SelectedErr(i128),
    None,
}

/// A non-integer literal value. A float is its canonical `f64` bit pattern, so
/// `1.0` and `1.00` are one value and `-0.0` is `0.0`, as `==` reads them.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Lit {
    Float(u64),
    Bool(bool),
    Str(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Ident(String),
    Int(String),
    Sym(&'static str),
    /// `digits.digits`, read only by the `&str` reading.
    Float(String),
    /// A plain string literal's content (no escapes, not raw, not prefixed),
    /// read only by the `&str` reading.
    Str(String),
    /// Anything the `&str` reading's lexer does not name: never matched by its
    /// grammar, so a guard holding one is not a guard.
    Other,
}

const SYMBOLS: [&str; 20] = [
    "==", "!=", "<=", ">=", "&&", "||", "(", ")", "{", "}", "<", ">", "+", "-", "*", "/", "%", ",",
    ";", ":",
];

/// The extra symbols only the `&str` reading lexes: a borrow, a negation and a
/// method call. Integer owners never see them, so a `.` or `!` still refuses
/// an integer owner at the lexer.
const STR_SYMBOLS: [&str; 3] = ["&", "!", "."];

/// The string literals of a text, from the shared masking scan: where each
/// opens and closes in `original`, and whether it is raw.
struct StringSource<'a> {
    original: &'a str,
    spans: &'a [(usize, usize, bool)],
}

fn lex(text: &str) -> Option<Vec<Token>> {
    lex_range(text, None, 0..text.len())
}

/// Step past `&self`, `&mut self`, `mut self` or `self,` in a signature.
fn skip_method_receiver(signature: &[Token], mut at: usize) -> usize {
    if signature.get(at) == Some(&Token::Sym("&")) {
        at += 1;
        if signature.get(at) == Some(&Token::Ident("mut".to_string())) {
            at += 1;
        }
    } else if signature.get(at) == Some(&Token::Ident("mut".to_string())) {
        at += 1;
    }
    if signature.get(at) == Some(&Token::Ident("self".to_string())) {
        at += 1;
        if signature.get(at) == Some(&Token::Sym(",")) {
            at += 1;
        }
    }
    at
}

/// `lex` for the `&str` reading: `text` is the unmasked source, whose string
/// literals come back as [`Token::Str`], and a byte the grammar does not name
/// is [`Token::Other`] instead of refusing, so an opaque tail still lexes.
fn lex_source(text: &str) -> Option<Vec<Token>> {
    let (masked, spans) = crate::analysis::extract::mask::mask_with_string_spans(text);
    let source = StringSource {
        original: text,
        spans: &spans,
    };
    lex_range(&masked, Some(&source), 0..masked.len())
}

/// The tokens of `masked[range]`. With a `source` the lexer is the `&str`
/// reading's: total, and string literals are read from the original text.
fn lex_range(
    text: &str,
    source: Option<&StringSource<'_>>,
    range: std::ops::Range<usize>,
) -> Option<Vec<Token>> {
    let bytes = text.as_bytes();
    let end = range.end;
    let mut tokens = Vec::new();
    let mut at = range.start;
    while at < end {
        let byte = bytes[at];
        if let Some(source) = source
            && let Some(&(open, close, raw)) = source.spans.iter().find(|span| span.0 == at)
        {
            let content = source.original.get(open + 1..close)?;
            let prefixed = at > 0 && is_word_byte(bytes[at - 1]);
            tokens.push(if raw || prefixed || content.contains('\\') {
                Token::Other
            } else {
                Token::Str(content.to_string())
            });
            at = close + 1;
            continue;
        }
        if byte.is_ascii_whitespace() {
            at += 1;
        } else if (byte.is_ascii_alphabetic() || !byte.is_ascii()) || byte == b'_' {
            let start = at;
            while at < end
                && ((bytes[at].is_ascii_alphanumeric() || !bytes[at].is_ascii())
                    || bytes[at] == b'_')
            {
                at += 1;
            }
            tokens.push(Token::Ident(text[start..at].to_string()));
        } else if byte.is_ascii_digit() {
            let start = at;
            while at < end && (bytes[at].is_ascii_digit() || bytes[at] == b'_') {
                at += 1;
            }
            if source.is_some() {
                // `digits.digits` is a float; a suffix, a radix prefix, an
                // underscore or an exponent is not read.
                let mut float = false;
                if at + 1 < end && bytes[at] == b'.' && bytes[at + 1].is_ascii_digit() {
                    float = true;
                    at += 1;
                    while at < end && bytes[at].is_ascii_digit() {
                        at += 1;
                    }
                }
                let odd = at < end
                    && ((bytes[at].is_ascii_alphanumeric() || !bytes[at].is_ascii())
                        || bytes[at] == b'_');
                if odd || text[start..at].contains('_') {
                    while at < end
                        && ((bytes[at].is_ascii_alphanumeric() || !bytes[at].is_ascii())
                            || bytes[at] == b'_')
                    {
                        at += 1;
                    }
                    tokens.push(Token::Other);
                } else if float {
                    tokens.push(Token::Float(text[start..at].to_string()));
                } else {
                    tokens.push(Token::Int(text[start..at].to_string()));
                }
                continue;
            }
            // A suffix (`3u8`), a radix prefix (`0x1`) or a float tail
            // changes the type or the value this reader assumes.
            if at < end && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'.') {
                return None;
            }
            let digits = &text[start..at];
            if digits.contains('_') {
                return None;
            }
            tokens.push(Token::Int(digits.to_string()));
        } else {
            let rest = &text[at..end];
            // `->` is the one two-byte symbol only the signature uses.
            if rest.starts_with("->") {
                tokens.push(Token::Sym("->"));
                at += 2;
                continue;
            }
            let found = SYMBOLS
                .iter()
                .find(|symbol| rest.starts_with(**symbol))
                .or_else(|| {
                    source
                        .and_then(|_| STR_SYMBOLS.iter().find(|symbol| rest.starts_with(**symbol)))
                });
            match (found, source) {
                (Some(symbol), _) => {
                    tokens.push(Token::Sym(symbol));
                    at += symbol.len();
                }
                (None, Some(_)) => {
                    tokens.push(Token::Other);
                    at += rest.chars().next()?.len_utf8();
                }
                (None, None) => return None,
            }
        }
    }
    Some(tokens)
}

/// The canonical `f64` bit pattern of a float literal's text, `None` when it
/// is not finite. Zero is one value whatever its sign, as `==` reads it.
fn float_bits(text: &str, negative: bool) -> Option<u64> {
    let value: f64 = text.parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    let value = if negative { -value } else { value };
    Some((if value == 0.0 { 0.0f64 } else { value }).to_bits())
}

/// The inclusive range of a built-in integer type. `usize` / `isize` take the
/// 32-bit range so a result beyond it, which another target could wrap, is not
/// evaluated; `u128` stops at `i128::MAX` for the same reason.
fn range_of(ty: &str) -> Option<(i128, i128)> {
    Some(match ty {
        "i8" => (i8::MIN.into(), i8::MAX.into()),
        "i16" => (i16::MIN.into(), i16::MAX.into()),
        "i32" | "isize" => (i32::MIN.into(), i32::MAX.into()),
        "i64" => (i64::MIN.into(), i64::MAX.into()),
        "i128" => (i128::MIN, i128::MAX),
        "u8" => (0, u8::MAX.into()),
        "u16" => (0, u16::MAX.into()),
        "u32" | "usize" => (0, u32::MAX.into()),
        "u64" => (0, u64::MAX.into()),
        "u128" => (0, i128::MAX),
        _ => return None,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Expr {
    Literal(i128),
    Param(usize),
    Negate(Box<Expr>),
    Binary(Box<Expr>, char, Box<Expr>),
}

impl Expr {
    /// Whether a parameter appears anywhere under this expression.
    fn names_a_parameter(&self) -> bool {
        match self {
            Expr::Literal(_) => false,
            Expr::Param(_) => true,
            Expr::Negate(inner) => inner.names_a_parameter(),
            Expr::Binary(left, _, right) => left.names_a_parameter() || right.names_a_parameter(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Cond {
    Compare(Expr, &'static str, Expr),
    /// `<&str parameter>.is_empty()`: the parameter's position.
    Empty(usize),
    /// `<rebuilt parameter> == <rebuilt parameter>` in the `&str` reading
    /// (#19534 residual): the two parameters' positions. Both parameters
    /// must first be rebuilt by the one exact whitespace-stripping `let`
    /// shape [`Parser::str_rebuild_let`] reads, so the guard's truth is
    /// decided from the call's literal arguments (see
    /// [`ClosedOwner::run_str`]).
    ParamEq(usize, usize),
    /// `<rebuilt parameter>.len() <op> <bound>` in the `&str` reading
    /// (#19534): the parameter's position, the operator and the bound. Only
    /// a parameter rebuilt by [`Parser::str_rebuild_let`] may take it, and
    /// its truth is decided from the rebuilt value's byte length (see
    /// [`ClosedOwner::run_str`]).
    LenCmp(usize, &'static str, i128),
    Not(Box<Cond>),
    And(Box<Cond>, Box<Cond>),
    Or(Box<Cond>, Box<Cond>),
}

fn compare_len(length: i128, operator: &str, bound: i128) -> Option<bool> {
    Some(match operator {
        "==" => length == bound,
        "!=" => length != bound,
        "<=" => length <= bound,
        ">=" => length >= bound,
        "<" => length < bound,
        ">" => length > bound,
        _ => return None,
    })
}

fn cond_uses_len(cond: &Cond) -> bool {
    match cond {
        Cond::LenCmp(..) => true,
        Cond::Not(inner) => cond_uses_len(inner),
        Cond::And(left, right) | Cond::Or(left, right) => {
            cond_uses_len(left) || cond_uses_len(right)
        }
        Cond::Compare(..) | Cond::Empty(_) | Cond::ParamEq(..) => false,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Ret {
    /// A float, bool or string literal (the `&str` reading only).
    Lit(Lit),
    /// The tail of a `&str` owner: never evaluated, so reaching it answers
    /// "no evidence".
    Opaque,
    Plain(Expr),
    Ok(Expr),
    Some(Expr),
    SelectedErr(Expr),
    Err,
    None,
}

/// The owner as the closed subset reads it.
#[derive(Clone, Debug)]
pub(super) struct ClosedOwner {
    parameters: Vec<String>,
    range: (i128, i128),
    /// The parameters are `isize`/`usize`, whose range here is the 32-bit
    /// one: the low bound is not the type's minimum on a 64-bit target.
    pointer_sized: bool,
    guards: Vec<(Cond, Ret)>,
    tail: Ret,
    /// The declared return type when the signature ends in exactly
    /// `-> <one type name>` (#19142 reads it to match a helper's parameter).
    returns: Option<String>,
    /// RIPR-SPEC-0197: every parameter is `&str`, the guards are built from
    /// `p.is_empty()`, and an argument is the byte length of a plain string
    /// literal (only whether it is zero is read). The tail is opaque.
    strings: bool,
    /// RIPR-SPEC-0197 integer guards: every parameter is one built-in integer
    /// type, the guards are comparisons of those parameters and integer
    /// literals, and the tail is opaque. Only owners the integer rule refuses.
    int_guards: bool,
    /// Per-parameter: rebuilt by the exact whitespace-stripping `let` shape
    /// before the guards (`&str` reading only; empty elsewhere).
    rebuilt: Vec<bool>,
    /// A guard is a [`Cond::ParamEq`] over two rebuilt parameters, so the
    /// owner's run for a call is read from its string-literal contents, not
    /// their lengths (`&str` reading only).
    param_eq: bool,
    /// A guard is a [`Cond::LenCmp`] over a rebuilt parameter, likewise read
    /// from its rebuilt contents' byte length (`&str` reading only).
    len_guard: bool,
}

struct Parser<'a> {
    tokens: &'a [Token],
    at: usize,
    parameters: &'a [String],
    selected_err: Option<(&'a str, &'a str)>,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn eat_sym(&mut self, symbol: &str) -> bool {
        if matches!(self.peek(), Some(Token::Sym(found)) if *found == symbol) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    /// One byte the `&str` lexer does not name (`=` or a closure bar).
    fn eat_other(&mut self) -> bool {
        if matches!(self.peek(), Some(Token::Other)) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn eat_ident(&mut self, word: &str) -> bool {
        if matches!(self.peek(), Some(Token::Ident(found)) if found == word) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn expr(&mut self) -> Option<Expr> {
        let mut left = self.term()?;
        loop {
            let operator = if self.eat_sym("+") {
                '+'
            } else if self.eat_sym("-") {
                '-'
            } else {
                return Some(left);
            };
            left = Expr::Binary(Box::new(left), operator, Box::new(self.term()?));
        }
    }

    fn term(&mut self) -> Option<Expr> {
        let mut left = self.unary()?;
        loop {
            let operator = if self.eat_sym("*") {
                '*'
            } else if self.eat_sym("/") {
                '/'
            } else if self.eat_sym("%") {
                '%'
            } else {
                return Some(left);
            };
            left = Expr::Binary(Box::new(left), operator, Box::new(self.unary()?));
        }
    }

    fn unary(&mut self) -> Option<Expr> {
        if self.eat_sym("-") {
            return Some(Expr::Negate(Box::new(self.unary()?)));
        }
        if self.eat_sym("(") {
            let inner = self.expr()?;
            return self.eat_sym(")").then_some(inner);
        }
        let token = self.peek()?.clone();
        self.at += 1;
        match token {
            Token::Int(digits) => digits.parse().ok().map(Expr::Literal),
            Token::Ident(name) => self
                .parameters
                .iter()
                .position(|parameter| *parameter == name)
                .map(Expr::Param),
            Token::Sym(_) | Token::Float(_) | Token::Str(_) | Token::Other => None,
        }
    }

    fn compare(&mut self) -> Option<Cond> {
        let left = self.expr()?;
        let operator = ["==", "!=", "<=", ">=", "<", ">"]
            .into_iter()
            .find(|operator| self.eat_sym(operator))?;
        Some(Cond::Compare(left, operator, self.expr()?))
    }

    fn and(&mut self) -> Option<Cond> {
        let mut left = self.compare()?;
        while self.eat_sym("&&") {
            left = Cond::And(Box::new(left), Box::new(self.compare()?));
        }
        Some(left)
    }

    fn cond(&mut self) -> Option<Cond> {
        let mut left = self.and()?;
        while self.eat_sym("||") {
            left = Cond::Or(Box::new(left), Box::new(self.and()?));
        }
        Some(left)
    }

    /// The balanced `( .. )` that follows, skipped; every token in it was
    /// lexed, so a string or a macro inside already refused the owner.
    fn skip_group(&mut self) -> Option<()> {
        if !self.eat_sym("(") {
            return None;
        }
        let mut depth = 1usize;
        while depth > 0 {
            match self.peek()? {
                Token::Sym("(") => depth += 1,
                Token::Sym(")") => depth -= 1,
                _ => {}
            }
            self.at += 1;
        }
        Some(())
    }

    /// `let p: String = p.chars().filter(|&x| !char::is_whitespace(x)).collect();`
    /// — the one rebuild the `ParamEq` reading admits (#19534 residual,
    /// strsim's `sorensen_dice`). The bound name and the receiver must be the
    /// same parameter, marked in `rebuilt`. `=` and the closure bars lex as
    /// [`Token::Other`], so they are matched as such. Any other `let`, a
    /// second rebuild of one parameter, or a receiver that is not the bound
    /// parameter is not this shape.
    fn str_rebuild_let(&mut self, rebuilt: &mut [bool]) -> Option<()> {
        if !self.eat_ident("let") {
            return None;
        }
        let Some(Token::Ident(bound)) = self.peek().cloned() else {
            return None;
        };
        let position = self
            .parameters
            .iter()
            .position(|parameter| *parameter == bound)?;
        if rebuilt.get(position).copied() != Some(false) {
            return None;
        }
        self.at += 1;
        // `|&x| !char::is_whitespace(x)` (the closure bars and `=` lex as Other).
        let closed = self.eat_sym(":")
            && self.eat_ident("String")
            && self.eat_other()
            && self.eat_ident(&bound)
            && self.eat_sym(".")
            && self.eat_ident("chars")
            && self.eat_sym("(")
            && self.eat_sym(")")
            && self.eat_sym(".")
            && self.eat_ident("filter")
            && self.eat_sym("(")
            && self.eat_other()
            && self.eat_sym("&");
        if !closed {
            return None;
        }
        let Some(Token::Ident(var)) = self.peek().cloned() else {
            return None;
        };
        self.at += 1;
        let closed = self.eat_other()
            && self.eat_sym("!")
            && self.eat_ident("char")
            && self.eat_sym(":")
            && self.eat_sym(":")
            && self.eat_ident("is_whitespace")
            && self.eat_sym("(")
            && self.eat_ident(&var)
            && self.eat_sym(")")
            && self.eat_sym(")")
            && self.eat_sym(".")
            && self.eat_ident("collect")
            && self.eat_sym("(")
            && self.eat_sym(")")
            && self.eat_sym(";");
        if !closed {
            return None;
        }
        rebuilt[position] = true;
        Some(())
    }

    /// `if p == q { return LIT; }` where `p` and `q` are distinct parameters
    /// both rebuilt by [`Self::str_rebuild_let`].
    fn str_eq_guard(&mut self, rebuilt: &[bool]) -> Option<(Cond, Ret)> {
        if !self.eat_ident("if") {
            return None;
        }
        let position_of = |parser: &Self| -> Option<usize> {
            let Some(Token::Ident(name)) = parser.peek() else {
                return None;
            };
            parser
                .parameters
                .iter()
                .position(|parameter| parameter == name)
        };
        let left = position_of(self)?;
        self.at += 1;
        if !self.eat_sym("==") {
            return None;
        }
        let right = position_of(self)?;
        self.at += 1;
        if left == right || rebuilt.get(left) != Some(&true) || rebuilt.get(right) != Some(&true) {
            return None;
        }
        if !(self.eat_sym("{") && self.eat_ident("return")) {
            return None;
        }
        let ret = self.str_literal()?;
        (self.eat_sym(";") && self.eat_sym("}")).then_some((Cond::ParamEq(left, right), ret))
    }

    /// `if COND { return LIT; }` where `COND` joins `<rebuilt p>.len() <op> K`
    /// and `<parameter>.is_empty()` with `!`, `&&`, `||` and parentheses
    /// (#19534). A `.len()` comparison on a parameter that was not rebuilt
    /// is not this shape: the plain `&str` grammar still refuses it.
    fn str_len_guard(&mut self, rebuilt: &[bool]) -> Option<(Cond, Ret)> {
        if !self.eat_ident("if") {
            return None;
        }
        let cond = self.len_or(rebuilt)?;
        if !(self.eat_sym("{") && self.eat_ident("return")) {
            return None;
        }
        let ret = self.str_literal()?;
        (self.eat_sym(";") && self.eat_sym("}")).then_some((cond, ret))
    }

    fn len_or(&mut self, rebuilt: &[bool]) -> Option<Cond> {
        let mut left = self.len_and(rebuilt)?;
        while self.eat_sym("||") {
            left = Cond::Or(Box::new(left), Box::new(self.len_and(rebuilt)?));
        }
        Some(left)
    }

    fn len_and(&mut self, rebuilt: &[bool]) -> Option<Cond> {
        let mut left = self.len_unary(rebuilt)?;
        while self.eat_sym("&&") {
            left = Cond::And(Box::new(left), Box::new(self.len_unary(rebuilt)?));
        }
        Some(left)
    }

    fn len_unary(&mut self, rebuilt: &[bool]) -> Option<Cond> {
        if self.eat_sym("!") {
            return Some(Cond::Not(Box::new(self.len_negated(rebuilt)?)));
        }
        if self.eat_sym("(") {
            let inner = self.len_or(rebuilt)?;
            return self.eat_sym(")").then_some(inner);
        }
        let Some(Token::Ident(parameter)) = self.peek().cloned() else {
            return None;
        };
        let position = self
            .parameters
            .iter()
            .position(|known| *known == parameter)?;
        self.at += 1;
        if !self.eat_sym(".") {
            return None;
        }
        if self.eat_ident("is_empty") {
            return (self.eat_sym("(") && self.eat_sym(")")).then_some(Cond::Empty(position));
        }
        if rebuilt.get(position).copied() != Some(true) || !self.eat_ident("len") {
            return None;
        }
        if !(self.eat_sym("(") && self.eat_sym(")")) {
            return None;
        }
        let operator = ["==", "!=", "<=", ">=", "<", ">"]
            .into_iter()
            .find(|operator| self.eat_sym(operator))?;
        let Some(Token::Int(digits)) = self.peek().cloned() else {
            return None;
        };
        self.at += 1;
        let bound: i128 = digits.parse().ok()?;
        Some(Cond::LenCmp(position, operator, bound))
    }

    /// The operand of `!` in a length guard: a parenthesised condition, a
    /// further negation, or a bare `p.is_empty()` (a bool, so `!` negates
    /// it directly). A bare `!p.len() < K` is a bitwise not of the length
    /// followed by a comparison, not `!(p.len() < K)`, so it refuses.
    fn len_negated(&mut self, rebuilt: &[bool]) -> Option<Cond> {
        if self.eat_sym("!") {
            return Some(Cond::Not(Box::new(self.len_negated(rebuilt)?)));
        }
        if self.eat_sym("(") {
            let inner = self.len_or(rebuilt)?;
            return self.eat_sym(")").then_some(inner);
        }
        let Some(Token::Ident(parameter)) = self.peek().cloned() else {
            return None;
        };
        let position = self
            .parameters
            .iter()
            .position(|known| *known == parameter)?;
        self.at += 1;
        (self.eat_sym(".") && self.eat_ident("is_empty") && self.eat_sym("(") && self.eat_sym(")"))
            .then_some(Cond::Empty(position))
    }

    /// `if COND { return LIT; }`.
    fn str_guard(&mut self) -> Option<(Cond, Ret)> {
        if !self.eat_ident("if") {
            return None;
        }
        let cond = self.str_or()?;
        if !(self.eat_sym("{") && self.eat_ident("return")) {
            return None;
        }
        let ret = self.str_literal()?;
        (self.eat_sym(";") && self.eat_sym("}")).then_some((cond, ret))
    }

    fn str_or(&mut self) -> Option<Cond> {
        let mut left = self.str_and()?;
        while self.eat_sym("||") {
            left = Cond::Or(Box::new(left), Box::new(self.str_and()?));
        }
        Some(left)
    }

    fn str_and(&mut self) -> Option<Cond> {
        let mut left = self.str_unary()?;
        while self.eat_sym("&&") {
            left = Cond::And(Box::new(left), Box::new(self.str_unary()?));
        }
        Some(left)
    }

    fn str_unary(&mut self) -> Option<Cond> {
        if self.eat_sym("!") {
            return Some(Cond::Not(Box::new(self.str_unary()?)));
        }
        if self.eat_sym("(") {
            let inner = self.str_or()?;
            return self.eat_sym(")").then_some(inner);
        }
        let Some(Token::Ident(parameter)) = self.peek().cloned() else {
            return None;
        };
        let position = self
            .parameters
            .iter()
            .position(|known| *known == parameter)?;
        self.at += 1;
        (self.eat_sym(".") && self.eat_ident("is_empty") && self.eat_sym("(") && self.eat_sym(")"))
            .then_some(Cond::Empty(position))
    }

    /// A signed integer, a signed float, `true`, `false`, a plain string, or
    /// owned text built from one (#20724): `"a".to_string()`, `.to_owned()`,
    /// `.into()`, `String::from("a")` and `String::new()`. Whether `String`
    /// is the standard one is the owner-level check's question.
    fn str_literal(&mut self) -> Option<Ret> {
        let negative = self.eat_sym("-");
        let token = self.peek()?.clone();
        self.at += 1;
        match token {
            Token::Int(digits) => {
                let value: i128 = digits.parse().ok()?;
                Some(Ret::Plain(Expr::Literal(if negative {
                    -value
                } else {
                    value
                })))
            }
            Token::Float(text) => {
                float_bits(&text, negative).map(|bits| Ret::Lit(Lit::Float(bits)))
            }
            Token::Ident(word) if !negative && (word == "true" || word == "false") => {
                Some(Ret::Lit(Lit::Bool(word == "true")))
            }
            Token::Str(content) if !negative => {
                if self.eat_sym(".") && !self.owning_method() {
                    return None;
                }
                Some(Ret::Lit(Lit::Str(content)))
            }
            Token::Ident(word) if !negative && word == "String" => {
                if !(self.eat_sym(":") && self.eat_sym(":")) {
                    return None;
                }
                let content = if self.eat_ident("new") {
                    self.eat_sym("(").then(String::new)?
                } else {
                    if !(self.eat_ident("from") && self.eat_sym("(")) {
                        return None;
                    }
                    let Some(Token::Str(content)) = self.peek().cloned() else {
                        return None;
                    };
                    self.at += 1;
                    content
                };
                self.eat_sym(")").then_some(Ret::Lit(Lit::Str(content)))
            }
            _ => None,
        }
    }

    /// The call after `"text".` that builds the same text as a `String`.
    fn owning_method(&mut self) -> bool {
        ["to_string", "to_owned", "into"]
            .into_iter()
            .any(|method| self.eat_ident(method))
            && self.eat_sym("(")
            && self.eat_sym(")")
    }

    /// `if COND { return LIT; }` over integer comparisons (the integer
    /// guards reading); `LIT` is whatever [`Self::str_literal`] reads, and the
    /// reading checks it against the declared return type.
    fn int_guard(&mut self) -> Option<(Cond, Ret)> {
        if !self.eat_ident("if") {
            return None;
        }
        let cond = self.int_or()?;
        if !(self.eat_sym("{") && self.eat_ident("return")) {
            return None;
        }
        let ret = self.str_literal()?;
        (self.eat_sym(";") && self.eat_sym("}")).then_some((cond, ret))
    }

    fn int_or(&mut self) -> Option<Cond> {
        let mut left = self.int_and()?;
        while self.eat_sym("||") {
            left = Cond::Or(Box::new(left), Box::new(self.int_and()?));
        }
        Some(left)
    }

    fn int_and(&mut self) -> Option<Cond> {
        let mut left = self.int_unary()?;
        while self.eat_sym("&&") {
            left = Cond::And(Box::new(left), Box::new(self.int_unary()?));
        }
        Some(left)
    }

    fn int_unary(&mut self) -> Option<Cond> {
        if self.eat_sym("!") {
            return Some(Cond::Not(Box::new(self.int_negated()?)));
        }
        // `( .. )` is a grouped condition, or the start of an arithmetic
        // operand (`(n + 1) > 5`) when it is not one.
        if self.peek() == Some(&Token::Sym("(")) {
            let start = self.at;
            self.at += 1;
            if let Some(inner) = self.int_or()
                && self.eat_sym(")")
            {
                return Some(inner);
            }
            self.at = start;
        }
        self.compare()
    }

    /// The operand of `!`: a parenthesised condition or another negation.
    /// `!n < 5` negates the integer `n` bitwise, so a bare operand refuses.
    fn int_negated(&mut self) -> Option<Cond> {
        if self.eat_sym("!") {
            return Some(Cond::Not(Box::new(self.int_negated()?)));
        }
        if !self.eat_sym("(") {
            return None;
        }
        let inner = self.int_or()?;
        self.eat_sym(")").then_some(inner)
    }

    fn ret(&mut self) -> Option<Ret> {
        if self.eat_ident("Err") {
            let start = self.at;
            if let Some((ty, variant)) = self.selected_err
                && self.eat_sym("(")
                && self.eat_ident(ty)
                && self.eat_sym(":")
                && self.eat_sym(":")
                && self.eat_ident(variant)
            {
                if !self.eat_sym("(") {
                    return None;
                }
                let payload = self.expr()?;
                return (self.eat_sym(")") && self.eat_sym(")"))
                    .then_some(Ret::SelectedErr(payload));
            }
            self.at = start;
            self.skip_group()?;
            return Some(Ret::Err);
        }
        if self.eat_ident("None") {
            return Some(Ret::None);
        }
        for wrapper in ["Ok", "Some"] {
            if self.eat_ident(wrapper) {
                if !self.eat_sym("(") {
                    return None;
                }
                let payload = self.expr()?;
                if !self.eat_sym(")") {
                    return None;
                }
                return Some(if wrapper == "Ok" {
                    Ret::Ok(payload)
                } else {
                    Ret::Some(payload)
                });
            }
        }
        self.expr().map(Ret::Plain)
    }
}

impl ClosedOwner {
    /// [`Self::read`] of an owner's current text, read once per run scope
    /// (#11738). The owner-return pin reads the current owner for every
    /// changed line it pins and every repo seam it audits, so a long owner
    /// with many changed lines paid a mask and lex of its whole text each
    /// time. The reading is a pure function of the text and the name, which
    /// key the entry. A reconstructed pre-change text is new for every
    /// changed line and is still read by [`Self::read`] directly.
    pub(super) fn read_current(definition: &str, name: &str) -> Option<Self> {
        crate::analysis::syntax::run_memo::memoize_with(
            crate::analysis::syntax::run_memo::Product::ClosedOwnerRead,
            0,
            name,
            definition,
            || std::rc::Rc::new(Self::read(definition, name)),
        )
        .as_ref()
        .clone()
    }

    /// Read `definition` (the owner's `fn` text) as the closed subset, or
    /// `None` when any part of it is outside it.
    pub(super) fn read(definition: &str, name: &str) -> Option<Self> {
        Self::read_ints(definition, name)
            .or_else(|| Self::read_strs(definition, name))
            .or_else(|| Self::read_int_guards(definition, name))
    }

    /// [`Self::read`] without the `&str` reading: the integer subset only.
    pub(super) fn read_ints(definition: &str, name: &str) -> Option<Self> {
        Self::read_ints_with_selected_err(definition, name, None)
    }

    /// [`Self::read_ints`], also evaluating the scalar payload of one
    /// requested `Err(Type::Variant(..))` (#17309).
    fn read_ints_with_selected_err(
        definition: &str,
        name: &str,
        selected_err: Option<(&str, &str)>,
    ) -> Option<Self> {
        #[cfg(test)]
        CLOSED_OWNER_READS.with(|reads| reads.set(reads.get() + 1));
        let masked = crate::analysis::extract::mask_comments_and_strings(definition);
        // Attributes and visibility before `fn` are not part of the subset's
        // concern: the reading starts at the `fn <name>` item itself.
        let item = masked.find(&format!("fn {name}"))?;
        let masked = &masked[item..];
        let open = masked.find('{')?;
        let close = masked.rfind('}')?;
        // Mismatched braces (a `}` before the first `{`) leave no body to slice.
        if close <= open {
            return None;
        }
        let signature = lex(&masked[..open])?;
        let fn_at = 0;
        if signature.get(fn_at + 1) != Some(&Token::Ident(name.to_string()))
            || signature.get(fn_at + 2) != Some(&Token::Sym("("))
        {
            return None;
        }
        let mut at = fn_at + 3;
        at = skip_method_receiver(&signature, at);
        let mut parameters = Vec::new();
        let mut parameter_type: Option<String> = None;
        while signature.get(at) != Some(&Token::Sym(")")) {
            let (Some(Token::Ident(parameter)), Some(Token::Sym(":")), Some(Token::Ident(ty))) = (
                signature.get(at),
                signature.get(at + 1),
                signature.get(at + 2),
            ) else {
                return None;
            };
            range_of(ty)?;
            // Mixed integer types need casts, which the subset does not read.
            if parameter_type.as_ref().is_some_and(|seen| seen != ty) {
                return None;
            }
            parameter_type = Some(ty.clone());
            parameters.push(parameter.clone());
            at += 3;
            match signature.get(at) {
                Some(Token::Sym(",")) => at += 1,
                Some(Token::Sym(")")) => {}
                _ => return None,
            }
        }
        let range = range_of(parameter_type.as_deref()?)?;
        let pointer_sized = matches!(parameter_type.as_deref(), Some("isize" | "usize"));
        // Only `-> <type>` may follow the parameter list: no generics, no
        // `where`, no lifetimes.
        if signature.get(at + 1) != Some(&Token::Sym("->")) {
            return None;
        }
        let returns = match (signature.get(at + 2), signature.len() == at + 3) {
            (Some(Token::Ident(returned)), true) => Some(returned.clone()),
            _ => None,
        };
        let body = lex(&masked[open + 1..close])?;
        let mut parser = Parser {
            tokens: &body,
            at: 0,
            parameters: &parameters,
            selected_err,
        };
        let mut guards = Vec::new();
        let mut tail = None;
        while parser.eat_ident("if") {
            let cond = parser.cond()?;
            if !parser.eat_sym("{") {
                return None;
            }
            if parser.eat_ident("return") {
                let ret = parser.ret()?;
                if !(parser.eat_sym(";") && parser.eat_sym("}")) {
                    return None;
                }
                guards.push((cond, ret));
                continue;
            }
            // #14387: a tail `if C { A } else if D { B } else { E }` runs as
            // the guards `C -> A`, `D -> B` and the tail `E`: each branch
            // block holds only its value, and the chain ends the body.
            let ret = parser.ret()?;
            if !(parser.eat_sym("}") && parser.eat_ident("else")) {
                return None;
            }
            guards.push((cond, ret));
            if parser.peek() == Some(&Token::Ident("if".to_string())) {
                continue;
            }
            if !parser.eat_sym("{") {
                return None;
            }
            let last = parser.ret()?;
            if !parser.eat_sym("}") {
                return None;
            }
            tail = Some(last);
            break;
        }
        let tail = match tail {
            Some(tail) => tail,
            None => parser.ret()?,
        };
        (parser.at == body.len()).then_some(Self {
            parameters,
            range,
            pointer_sized,
            guards,
            tail,
            returns,
            strings: false,
            int_guards: false,
            rebuilt: Vec::new(),
            param_eq: false,
            len_guard: false,
        })
    }

    /// The `&str` reading of `definition` (RIPR-SPEC-0197 early-return
    /// literal guards): `fn name(a: &str, ..) -> T { guards; <opaque tail> }`
    /// where a guard is `if COND { return LIT; }`, a `COND` is `p.is_empty()`
    /// joined by `!`, `&&`, `||` and parentheses, and `LIT` is an integer,
    /// float, bool or plain string literal. Statements stop the guard
    /// sequence: whatever follows the last guard is the tail, which is never
    /// evaluated, so a call that reaches it is "no evidence". Qualifiers,
    /// attributes and where the `fn` sits are the caller's (syntax) check.
    fn read_strs(definition: &str, name: &str) -> Option<Self> {
        let (signature, body) = Self::opaque_front(definition, name)?;
        let mut at = 3;
        let mut parameters: Vec<String> = Vec::new();
        while signature.get(at) != Some(&Token::Sym(")")) {
            let (
                Some(Token::Ident(parameter)),
                Some(Token::Sym(":")),
                Some(Token::Sym("&")),
                Some(Token::Ident(ty)),
            ) = (
                signature.get(at),
                signature.get(at + 1),
                signature.get(at + 2),
                signature.get(at + 3),
            )
            else {
                return None;
            };
            if ty != "str" || parameters.contains(parameter) {
                return None;
            }
            parameters.push(parameter.clone());
            at += 4;
            match signature.get(at) {
                Some(Token::Sym(",")) => at += 1,
                Some(Token::Sym(")")) => {}
                _ => return None,
            }
        }
        if parameters.is_empty() || signature.get(at + 1) != Some(&Token::Sym("->")) {
            return None;
        }
        // Only a bare scalar or `&str` return: no generics, `impl`, `where`.
        let returns = match &signature[at + 2..] {
            [Token::Ident(returned)] if ["f64", "bool", "String"].contains(&returned.as_str()) => {
                Some(returned.clone())
            }
            [Token::Ident(returned)] if range_of(returned).is_some() => Some(returned.clone()),
            [Token::Sym("&"), Token::Ident(returned)] if returned == "str" => None,
            _ => return None,
        };
        let mut parser = Parser {
            tokens: &body,
            at: 0,
            parameters: &parameters,
            selected_err: None,
        };
        // #19534 residual: the exact rebuild `let`s may precede the guards;
        // only a parameter they rebuild may take a `ParamEq` guard.
        let mut rebuilt = vec![false; parameters.len()];
        while parser.at < body.len() {
            let start = parser.at;
            if parser.str_rebuild_let(&mut rebuilt).is_none() {
                parser.at = start;
                break;
            }
        }
        let mut guards = Vec::new();
        while parser.at < body.len() {
            let start = parser.at;
            let guard = parser
                .str_guard()
                .or_else(|| {
                    parser.at = start;
                    parser.str_eq_guard(&rebuilt)
                })
                .or_else(|| {
                    parser.at = start;
                    parser.str_len_guard(&rebuilt)
                });
            match guard {
                Some(guard) => guards.push(guard),
                None => {
                    parser.at = start;
                    break;
                }
            }
        }
        // An owner that ends on its last guard has no tail to return.
        if parser.at >= body.len() {
            return None;
        }
        let param_eq = guards
            .iter()
            .any(|(cond, _)| matches!(cond, Cond::ParamEq(..)));
        let len_guard = guards.iter().any(|(cond, _)| cond_uses_len(cond));
        let floats = guards
            .iter()
            .any(|(_, ret)| matches!(ret, Ret::Lit(Lit::Float(_))));
        // A float literal is read as `f64`; another width could make two
        // distinct decimal texts one value.
        if floats && returns.as_deref() != Some("f64") {
            return None;
        }
        Some(Self {
            parameters,
            range: (0, i128::MAX),
            guards,
            tail: Ret::Opaque,
            returns,
            // A `&str` owner has no integer parameter type to be pointer-sized.
            pointer_sized: false,
            strings: true,
            int_guards: false,
            rebuilt,
            param_eq,
            len_guard,
        })
    }

    /// The signature (from `fn`) and body tokens of `fn name` in `definition`,
    /// lexed by the total `&str`-reading lexer, for the readings whose tail is
    /// opaque. `None` when the item is not found or its braces do not pair.
    fn opaque_front(definition: &str, name: &str) -> Option<(Vec<Token>, Vec<Token>)> {
        let (masked, spans) = crate::analysis::extract::mask::mask_with_string_spans(definition);
        let item = masked.find(&format!("fn {name}"))?;
        let open = item + masked[item..].find('{')?;
        let close = masked.rfind('}')?;
        if close <= open {
            return None;
        }
        let source = StringSource {
            original: definition,
            spans: &spans,
        };
        let signature = lex_range(&masked, Some(&source), item..open)?;
        if signature.first() != Some(&Token::Ident("fn".to_string()))
            || signature.get(1) != Some(&Token::Ident(name.to_string()))
            || signature.get(2) != Some(&Token::Sym("("))
        {
            return None;
        }
        let body = lex_range(&masked, Some(&source), open + 1..close)?;
        Some((signature, body))
    }

    /// The leading guards `read_guard` reads, and whether a tail follows them.
    fn leading_guards<'p>(
        parser: &mut Parser<'p>,
        body_len: usize,
        read_guard: fn(&mut Parser<'p>) -> Option<(Cond, Ret)>,
    ) -> Option<Vec<(Cond, Ret)>> {
        let mut guards = Vec::new();
        while parser.at < body_len {
            let start = parser.at;
            match read_guard(parser) {
                Some(guard) => guards.push(guard),
                None => {
                    parser.at = start;
                    break;
                }
            }
        }
        // An owner that ends on its last guard has no tail to return.
        (parser.at < body_len).then_some(guards)
    }

    /// The integer-guard reading of `definition` (RIPR-SPEC-0197): `fn
    /// name(n: T, ..) -> R { guards; <opaque tail> }` where every parameter is
    /// one built-in integer type `T` (the type [`range_of`] knows; the one
    /// range the evaluator checks), a guard is `if COND { return LIT; }`, a
    /// `COND` is integer comparisons joined by `!(..)`, `&&`, `||` and
    /// parentheses (the integer rule's own `Cond::Compare` and `Expr`), `LIT`
    /// is a float (`R` is `f64`), a bool (`R` is `bool`), text (`R` is `String`
    /// or `&'static str`) or an integer that fits `R`, and the tail is never
    /// evaluated. Only for an owner the integer rule refuses, so it never
    /// changes what that rule reads.
    fn read_int_guards(definition: &str, name: &str) -> Option<Self> {
        let (signature, body) = Self::opaque_front(definition, name)?;
        let mut at = 3;
        let mut parameters: Vec<String> = Vec::new();
        let mut parameter_type: Option<&str> = None;
        while signature.get(at) != Some(&Token::Sym(")")) {
            let (Some(Token::Ident(parameter)), Some(Token::Sym(":")), Some(Token::Ident(ty))) = (
                signature.get(at),
                signature.get(at + 1),
                signature.get(at + 2),
            ) else {
                return None;
            };
            range_of(ty)?;
            // Mixed integer types need casts, and `&str` parameters a second
            // evaluator: the one range checks every value.
            if parameter_type.is_some_and(|seen| seen != ty) || parameters.contains(parameter) {
                return None;
            }
            parameter_type = Some(ty);
            parameters.push(parameter.clone());
            at += 3;
            match signature.get(at) {
                Some(Token::Sym(",")) => at += 1,
                Some(Token::Sym(")")) => {}
                _ => return None,
            }
        }
        let range = range_of(parameter_type?)?;
        let returned = match &signature[at + 1..] {
            [Token::Sym("->"), Token::Ident(returned)] => returned,
            // `&'static str`: the lexer names no quote.
            [
                Token::Sym("->"),
                Token::Sym("&"),
                Token::Other,
                Token::Ident(lifetime),
                Token::Ident(returned),
            ] if lifetime == "static" && returned == "str" => returned,
            _ => return None,
        };
        let mut parser = Parser {
            tokens: &body,
            at: 0,
            parameters: &parameters,
            selected_err: None,
        };
        let guards = Self::leading_guards(&mut parser, body.len(), Parser::int_guard)?;
        let fits = |ret: &Ret| match ret {
            Ret::Lit(Lit::Float(_)) => returned == "f64",
            Ret::Lit(Lit::Bool(_)) => returned == "bool",
            Ret::Lit(Lit::Str(_)) => returned == "String" || returned == "str",
            Ret::Plain(Expr::Literal(value)) => {
                range_of(returned).is_some_and(|(low, high)| (low..=high).contains(value))
            }
            _ => false,
        };
        if guards.is_empty() || !guards.iter().all(|(_, ret)| fits(ret)) {
            return None;
        }
        Some(Self {
            parameters,
            range,
            guards,
            tail: Ret::Opaque,
            returns: Some(returned.clone()),
            pointer_sized: matches!(parameter_type, Some("isize" | "usize")),
            strings: false,
            int_guards: true,
            rebuilt: Vec::new(),
            param_eq: false,
            len_guard: false,
        })
    }

    /// Whether `other` is this owner with exactly one guard's returned value
    /// changed: the same parameters, conditions and tail, and one `return`.
    fn differs_in_one_guard_return(&self, other: &Self) -> bool {
        self.parameters == other.parameters
            && self.range == other.range
            && self.returns == other.returns
            && self.tail == other.tail
            && self.guards.len() == other.guards.len()
            && self
                .guards
                .iter()
                .zip(&other.guards)
                .all(|((cond, _), (other_cond, _))| cond == other_cond)
            && self
                .guards
                .iter()
                .zip(&other.guards)
                .filter(|((_, ret), (_, other_ret))| ret != other_ret)
                .count()
                == 1
    }

    fn eval(&self, expr: &Expr, arguments: &[i128]) -> Option<i128> {
        self.strict(expr, arguments).ok()
    }

    /// `expr` evaluated in Rust's order. `Err(Some(..))` is an arithmetic
    /// panic every build profile raises; `Err(None)` is anything else the
    /// subset cannot represent (an out-of-range value, which panics only
    /// with overflow checks on).
    fn strict(&self, expr: &Expr, arguments: &[i128]) -> Result<i128, Option<ArithmeticPanic>> {
        let (low, high) = self.range;
        let value = match expr {
            Expr::Literal(value) => Some(*value),
            Expr::Param(position) => arguments.get(*position).copied(),
            Expr::Negate(inner) => self.strict(inner, arguments)?.checked_neg(),
            Expr::Binary(left, operator, right) => {
                let (left, right) = (
                    self.strict(left, arguments)?,
                    self.strict(right, arguments)?,
                );
                let divides = matches!(operator, '/' | '%');
                if divides && right == 0 {
                    return Err(Some(match operator {
                        '/' => ArithmeticPanic::DivideByZero,
                        _ => ArithmeticPanic::RemainderByZero,
                    }));
                }
                // #19571: `MIN / -1` and `MIN % -1` overflow at the declared
                // signed width and panic in Rust. In `i128` the remainder is
                // an in-range `0`, which is not what the call computes. A
                // pointer-sized owner's low bound here is not its minimum on
                // a 64-bit target, where that remainder is `0`, so it keeps
                // the plain reading below.
                if divides && right == -1 && low < 0 && left == low && !self.pointer_sized {
                    return Err(Some(match operator {
                        '/' => ArithmeticPanic::DivideOverflow,
                        _ => ArithmeticPanic::RemainderOverflow,
                    }));
                }
                match operator {
                    '+' => left.checked_add(right),
                    '-' => left.checked_sub(right),
                    '*' => left.checked_mul(right),
                    '/' => left.checked_div(right),
                    '%' => left.checked_rem(right),
                    _ => None,
                }
            }
        };
        value
            .filter(|value| (low..=high).contains(value))
            .ok_or(None)
    }

    /// A condition in Rust's order: `&&` and `||` skip the right side when
    /// the left decides, so a division the left side guards does not run.
    fn strict_holds(
        &self,
        cond: &Cond,
        arguments: &[i128],
    ) -> Result<bool, Option<ArithmeticPanic>> {
        Ok(match cond {
            // A rebuilt-parameter equality is read from string contents, not
            // integer arguments: no arithmetic-panic evidence.
            Cond::ParamEq(..) | Cond::LenCmp(..) => return Err(None),
            // The `&str` reading's conditions hold no arithmetic.
            Cond::Empty(position) => *arguments.get(*position).ok_or(None)? == 0,
            Cond::Not(inner) => !self.strict_holds(inner, arguments)?,
            Cond::Compare(left, operator, right) => {
                let (left, right) = (
                    self.strict(left, arguments)?,
                    self.strict(right, arguments)?,
                );
                match *operator {
                    "==" => left == right,
                    "!=" => left != right,
                    "<=" => left <= right,
                    ">=" => left >= right,
                    "<" => left < right,
                    ">" => left > right,
                    _ => return Err(None),
                }
            }
            Cond::And(left, right) => {
                self.strict_holds(left, arguments)? && self.strict_holds(right, arguments)?
            }
            Cond::Or(left, right) => {
                self.strict_holds(left, arguments)? || self.strict_holds(right, arguments)?
            }
        })
    }

    /// #19571: the arithmetic panic the call provably raises (a zero divisor,
    /// or the signed minimum divided by `-1`), in every build profile.
    /// `None` is "no evidence": the call returns, or stops on something the
    /// subset cannot read.
    fn arithmetic_panic(&self, arguments: &[i128]) -> Option<ArithmeticPanic> {
        if arguments.len() != self.parameters.len()
            || arguments
                .iter()
                .any(|argument| !(self.range.0..=self.range.1).contains(argument))
        {
            return None;
        }
        let returned = |ret: &Ret| match ret {
            Ret::Plain(expr) | Ret::Ok(expr) | Ret::Some(expr) | Ret::SelectedErr(expr) => {
                self.strict(expr, arguments).err().flatten()
            }
            // A literal cannot panic and the opaque tail is never evaluated.
            Ret::Err | Ret::None | Ret::Lit(_) | Ret::Opaque => None,
        };
        for (cond, ret) in &self.guards {
            match self.strict_holds(cond, arguments) {
                Ok(true) => return returned(ret),
                Ok(false) => {}
                Err(stop) => return stop,
            }
        }
        returned(&self.tail)
    }

    /// `expr` as a release build computes it: an operation that leaves the
    /// declared range wraps, and `overflowed` records that one did (a default
    /// test build panics there). `None` is anything the subset cannot read,
    /// including the arithmetic panics every profile raises and a type whose
    /// width this evaluator does not wrap.
    fn wrapped(&self, expr: &Expr, arguments: &[i128], overflowed: &mut bool) -> Option<i128> {
        let (low, high) = self.range;
        let width = high.checked_sub(low)?.checked_add(1)?;
        // An operation with no parameter under it is typed by its context,
        // not by the parameters (`fn f(a: u8) -> u32 { 100 * 100 }`, or an
        // `i32` literal-only guard), and a constant overflow does not
        // compile: either way, a literal-only overflow is unread.
        let typed_by_parameters = expr.names_a_parameter();
        let fit = |value: i128, overflowed: &mut bool| {
            if (low..=high).contains(&value) {
                return Some(value);
            }
            if !typed_by_parameters {
                return None;
            }
            *overflowed = true;
            value
                .checked_sub(low)
                .map(|offset| low + offset.rem_euclid(width))
        };
        match expr {
            Expr::Literal(value) => (low..=high).contains(value).then_some(*value),
            Expr::Param(position) => arguments.get(*position).copied(),
            Expr::Negate(inner) => {
                let inner = self.wrapped(inner, arguments, overflowed)?;
                match low < 0 {
                    true => fit(inner.checked_neg()?, overflowed),
                    false => None,
                }
            }
            Expr::Binary(left, operator, right) => {
                let left = self.wrapped(left, arguments, overflowed)?;
                let right = self.wrapped(right, arguments, overflowed)?;
                let value = match operator {
                    '+' => left.checked_add(right)?,
                    '-' => left.checked_sub(right)?,
                    '*' => left.checked_mul(right)?,
                    '/' | '%' => {
                        if right == 0 || (right == -1 && low < 0 && left == low) {
                            return None;
                        }
                        match operator {
                            '/' => left.checked_div(right)?,
                            _ => left.checked_rem(right)?,
                        }
                    }
                    _ => return None,
                };
                fit(value, overflowed)
            }
        }
    }

    /// A condition as a release build evaluates it, `&&` and `||` skipping
    /// their right side when the left decides.
    fn wrapped_holds(
        &self,
        cond: &Cond,
        arguments: &[i128],
        overflowed: &mut bool,
    ) -> Option<bool> {
        Some(match cond {
            Cond::ParamEq(..) | Cond::LenCmp(..) => return None,
            // The `&str` reading holds no arithmetic to wrap: not read here.
            Cond::Empty(_) => return None,
            Cond::Not(inner) => !self.wrapped_holds(inner, arguments, overflowed)?,
            Cond::Compare(left, operator, right) => {
                let left = self.wrapped(left, arguments, overflowed)?;
                let right = self.wrapped(right, arguments, overflowed)?;
                match *operator {
                    "==" => left == right,
                    "!=" => left != right,
                    "<=" => left <= right,
                    ">=" => left >= right,
                    "<" => left < right,
                    ">" => left > right,
                    _ => return None,
                }
            }
            Cond::And(left, right) => {
                self.wrapped_holds(left, arguments, overflowed)?
                    && self.wrapped_holds(right, arguments, overflowed)?
            }
            Cond::Or(left, right) => {
                self.wrapped_holds(left, arguments, overflowed)?
                    || self.wrapped_holds(right, arguments, overflowed)?
            }
        })
    }

    /// #19611: the outcome a release build returns for `arguments`, and
    /// whether any step left the declared range on the way (so a default test
    /// build panics instead). A pointer-sized owner's range here is the
    /// 32-bit one, which is not where that type wraps, so it is unread.
    fn run_wrapped(&self, arguments: &[i128]) -> Option<(Outcome, bool)> {
        // The arithmetic wraps at the parameters' type, which is the
        // returned value's type only when the signature returns that same
        // plain type: `fn f(a: u8) -> u32` widens, and a `Result`/`Option`
        // payload type is not read. `u128` stops at `i128::MAX` here, which
        // is not where it wraps, so it is unread too.
        if self.returns.as_deref().and_then(range_of) != Some(self.range)
            || self.range == (0, i128::MAX)
            || self.pointer_sized
            || arguments.len() != self.parameters.len()
            || arguments
                .iter()
                .any(|argument| !(self.range.0..=self.range.1).contains(argument))
        {
            return None;
        }
        let mut overflowed = false;
        let mut returned = &self.tail;
        for (cond, ret) in &self.guards {
            if self.wrapped_holds(cond, arguments, &mut overflowed)? {
                returned = ret;
                break;
            }
        }
        let outcome = match returned {
            Ret::Plain(expr) => Outcome::Plain(self.wrapped(expr, arguments, &mut overflowed)?),
            Ret::Ok(expr) => Outcome::Ok(self.wrapped(expr, arguments, &mut overflowed)?),
            Ret::Some(expr) => Outcome::Some(self.wrapped(expr, arguments, &mut overflowed)?),
            Ret::Err => Outcome::Err,
            Ret::SelectedErr(expr) => {
                Outcome::SelectedErr(self.wrapped(expr, arguments, &mut overflowed)?)
            }
            Ret::None => Outcome::None,
            // A literal payload or an opaque tail is the `&str` reading's,
            // which the overflow rule never reads.
            Ret::Lit(_) | Ret::Opaque => return None,
        };
        Some((outcome, overflowed))
    }

    fn holds(&self, cond: &Cond, arguments: &[i128]) -> Option<bool> {
        Some(match cond {
            // Lengths cannot decide a rebuilt-parameter equality.
            Cond::ParamEq(..) | Cond::LenCmp(..) => return None,
            Cond::Empty(position) => *arguments.get(*position)? == 0,
            Cond::Not(inner) => !self.holds(inner, arguments)?,
            Cond::Compare(left, operator, right) => {
                let (left, right) = (self.eval(left, arguments)?, self.eval(right, arguments)?);
                match *operator {
                    "==" => left == right,
                    "!=" => left != right,
                    "<=" => left <= right,
                    ">=" => left >= right,
                    "<" => left < right,
                    ">" => left > right,
                    _ => return None,
                }
            }
            // Both sides are evaluated even when the first decides: a side
            // the subset cannot read must not be skipped over.
            Cond::And(left, right) => {
                let (left, right) = (self.holds(left, arguments)?, self.holds(right, arguments)?);
                left && right
            }
            Cond::Or(left, right) => {
                let (left, right) = (self.holds(left, arguments)?, self.holds(right, arguments)?);
                left || right
            }
        })
    }

    fn outcome(&self, ret: &Ret, arguments: &[i128]) -> Option<Outcome> {
        Some(match ret {
            Ret::Lit(lit) => Outcome::Lit(lit.clone()),
            Ret::Opaque => return None,
            Ret::Plain(expr) => Outcome::Plain(self.eval(expr, arguments)?),
            Ret::Ok(expr) => Outcome::Ok(self.eval(expr, arguments)?),
            Ret::Some(expr) => Outcome::Some(self.eval(expr, arguments)?),
            Ret::Err => Outcome::Err,
            Ret::SelectedErr(expr) => Outcome::SelectedErr(self.eval(expr, arguments)?),
            Ret::None => Outcome::None,
        })
    }

    fn run(&self, arguments: &[i128]) -> Option<Outcome> {
        self.run_with_exit(arguments).map(|(_, outcome)| outcome)
    }

    /// Guard positions identify the returned arm; the tail follows all guards.
    fn run_with_exit(&self, arguments: &[i128]) -> Option<(usize, Outcome)> {
        if arguments.len() != self.parameters.len()
            || arguments
                .iter()
                .any(|argument| !(self.range.0..=self.range.1).contains(argument))
        {
            return None;
        }
        for (exit, (cond, ret)) in self.guards.iter().enumerate() {
            if self.holds(cond, arguments)? {
                return Some((exit, self.outcome(ret, arguments)?));
            }
        }
        Some((self.guards.len(), self.outcome(&self.tail, arguments)?))
    }

    /// A condition over the call's string-literal contents, each rebuilt
    /// parameter first stripped of its whitespace characters exactly as the
    /// admitted `let` shape does. `None` is "no evidence".
    fn str_holds(&self, cond: &Cond, values: &[String]) -> Option<bool> {
        Some(match cond {
            Cond::Empty(position) => values.get(*position)?.is_empty(),
            Cond::ParamEq(left, right) => values.get(*left)? == values.get(*right)?,
            Cond::LenCmp(position, operator, bound) => compare_len(
                i128::try_from(values.get(*position)?.len()).ok()?,
                operator,
                *bound,
            )?,
            Cond::Not(inner) => !self.str_holds(inner, values)?,
            // Both sides are read even when the first decides, as in `holds`.
            Cond::And(left, right) => {
                let (left, right) = (
                    self.str_holds(left, values)?,
                    self.str_holds(right, values)?,
                );
                left && right
            }
            Cond::Or(left, right) => {
                let (left, right) = (
                    self.str_holds(left, values)?,
                    self.str_holds(right, values)?,
                );
                left || right
            }
            Cond::Compare(..) => return None,
        })
    }

    /// The run of a `param_eq` owner on the call's string-literal contents:
    /// each argument rebuilt exactly as its admitted `let` spells (a
    /// parameter with no rebuild keeps its literal), then the guards in
    /// order. Reaching the opaque tail is "no evidence", so a call the
    /// equality guard does not take credits nothing here.
    fn run_str(&self, contents: &[String]) -> Option<(usize, Outcome)> {
        if contents.len() != self.parameters.len() {
            return None;
        }
        let values: Vec<String> = contents
            .iter()
            .enumerate()
            .map(|(position, raw)| {
                if self.rebuilt.get(position).copied() == Some(true) {
                    raw.chars().filter(|c| !c.is_whitespace()).collect()
                } else {
                    raw.clone()
                }
            })
            .collect();
        for (exit, (cond, ret)) in self.guards.iter().enumerate() {
            if self.str_holds(cond, &values)? {
                return Some((exit, self.outcome(ret, &[])?));
            }
        }
        Some((self.guards.len(), self.outcome(&self.tail, &[])?))
    }

    /// Whether the tail is never evaluated: the `&str` and integer-guard
    /// readings only credit a changed guard return and never refuse.
    fn opaque(&self) -> bool {
        self.strings || self.int_guards
    }

    /// The call's arguments in this reading: integers for an integer owner,
    /// string-literal lengths for a `&str` owner. A call of the other kind is
    /// not read.
    fn call_arguments(&self, call: &str, name: &str) -> Option<Vec<i128>> {
        if self.strings {
            call_string_arguments(call, name)
        } else {
            call_arguments(call, name).or_else(|| integer_call_arguments_at_name(call, name))
        }
    }

    fn literal_outcome(&self, expected: &str) -> Option<Outcome> {
        if self.opaque() {
            literal_outcome_str(expected)
        } else {
            literal_outcome(expected)
        }
    }

    /// Whether the owner, called as `call` (`name(17, 5)`), provably returns
    /// something other than the pinned `expected` (`Ok(4)`). `false` is "no
    /// evidence": the call or the expected value is outside the subset, or
    /// they agree. The `&str` reading never refuses: it only credits.
    pub(super) fn provably_differs(&self, name: &str, call: &str, expected: &str) -> bool {
        if self.opaque() {
            return false;
        }
        let Some(arguments) =
            call_arguments(call, name).or_else(|| integer_call_arguments_at_name(call, name))
        else {
            return false;
        };
        let (Some(returned), Some(pinned)) = (self.run(&arguments), literal_outcome(expected))
        else {
            return false;
        };
        outcome_differs(returned, pinned)
    }
}

/// Whether `returned` is provably not the pinned outcome. `false` is "no
/// evidence", or they agree.
fn outcome_differs(returned: Outcome, pinned: Outcome) -> bool {
    match (returned, pinned) {
        // A float, bool or string literal is only ever credited, never refused.
        (Outcome::Lit(_), _) | (_, Outcome::Lit(_)) => false,
        // A pin names no payload value, so a selected payload is no evidence.
        (Outcome::SelectedErr(_), _) | (_, Outcome::SelectedErr(_)) => false,
        (Outcome::Ok(a), Outcome::Ok(b))
        | (Outcome::Some(a), Outcome::Some(b))
        | (Outcome::Plain(a), Outcome::Plain(b)) => a != b,
        // The owner's own exit is the other variant of the pinned one.
        (Outcome::Err | Outcome::None, Outcome::Ok(_) | Outcome::Some(_)) => true,
        (Outcome::Ok(_), Outcome::Some(_))
        | (Outcome::Some(_), Outcome::Ok(_))
        | (Outcome::Plain(_), _)
        | (_, Outcome::Plain(_)) => false,
        // #19590: the owner returned the value-carrying variant and the
        // pin names the other one of the same enum.
        (Outcome::Ok(_), Outcome::Err) | (Outcome::Some(_), Outcome::None) => true,
        // The payload of an `Err(..)` is not evaluated, and a variant the
        // owner returns matches a pin on that variant. A pin on the other
        // enum (`None` against `Ok(..)`) does not compile.
        (Outcome::Err | Outcome::None, Outcome::Err | Outcome::None)
        | (Outcome::Ok(_), Outcome::None)
        | (Outcome::Some(_), Outcome::Err) => false,
    }
}

/// The owner before and after the diff's changed line.
#[derive(Clone, Debug)]
pub(in crate::analysis) struct ClosedChange {
    after: ClosedOwner,
    before: ClosedOwner,
    changed_line: Option<usize>,
    definition: Option<String>,
}

impl ClosedChange {
    /// Both versions of `definition`, the second with line `changed_line`
    /// (0-based within the definition) replaced by the diff's old text.
    pub(super) fn read(
        definition: &str,
        name: &str,
        changed_line: usize,
        before: &str,
    ) -> Option<Self> {
        // One old line replaces one physical line; a multi-line old text could
        // build an owner unrelated to the real one.
        if before.trim().is_empty() || before.contains('\n') {
            return None;
        }
        let mut lines: Vec<&str> = definition.lines().collect();
        *lines.get_mut(changed_line)? = before.trim_end();
        let (after, before) = (
            ClosedOwner::read_current(definition, name)?,
            ClosedOwner::read(&lines.join("\n"), name)?,
        );
        // Both versions are one reading: integers, `&str` or integer guards.
        if (
            after.strings,
            after.int_guards,
            after.param_eq,
            &after.rebuilt,
        ) != (
            before.strings,
            before.int_guards,
            before.param_eq,
            &before.rebuilt,
        ) {
            return None;
        }
        // The integer-guard reading credits one changed guard `return`; a diff
        // that moves a condition, another exit or the parameters is not one.
        if after.int_guards && !after.differs_in_one_guard_return(&before) {
            return None;
        }
        Some(Self {
            after,
            before,
            changed_line: Some(changed_line),
            definition: Some(definition.to_string()),
        })
    }

    /// Whether this is the `&str` reading (RIPR-SPEC-0197 early-return literal
    /// guards), whose owner-level declaration checks the caller owes.
    pub(super) fn reads_strings(&self) -> bool {
        self.after.strings
    }

    /// Whether this is the rebuilt-parameter-equality part of the `&str`
    /// reading (#19534 residual), whose extra owner-level checks the caller
    /// owes (see `owner_pin::param_eq_owner_established`).
    pub(super) fn reads_param_eq(&self) -> bool {
        self.after.param_eq
    }

    /// Whether this is the rebuilt-parameter length-guard part of the
    /// `&str` reading (#19534), whose guards compare a rebuilt
    /// parameter's `.len()`.
    pub(super) fn reads_len_guards(&self) -> bool {
        self.after.len_guard
    }

    /// Whether any parameter is rebuilt by the admitted `let` shape, so
    /// every guard runs on the rebuilt contents and the caller owes the
    /// `param_eq` owner-level checks even without a `ParamEq` guard.
    pub(super) fn reads_rebuilt(&self) -> bool {
        self.after.rebuilt.iter().any(|rebuilt| *rebuilt)
    }

    /// Whether this is the integer-guard reading (RIPR-SPEC-0197), whose
    /// owner-level declaration checks the caller owes.
    pub(super) fn reads_int_guards(&self) -> bool {
        self.after.int_guards
    }

    /// Read the same authenticated error variant on both sides of a sole
    /// payload edit. Keep both owners' guards and distinguish every other exit.
    pub(super) fn selected_err(
        definition: &str,
        name: &str,
        changed_line: usize,
        before: &str,
        ty: &str,
        variant: &str,
    ) -> Option<Self> {
        if before.is_empty() || before.contains('\n') {
            return None;
        }
        let mut lines: Vec<_> = definition.lines().collect();
        *lines.get_mut(changed_line)? = before;
        let read = |source: &str| {
            ClosedOwner::read_ints_with_selected_err(source, name, Some((ty, variant)))
        };
        let change = Self {
            after: read(definition)?,
            before: read(&lines.join("\n"))?,
            changed_line: Some(changed_line),
            definition: Some(definition.to_string()),
        };
        // The same-variant witness must exist in a reachable branch. An
        // equivalent rewrite, or a guard admitting only the coincident input,
        // supplies none. Bound this search to a unary primitive integer owner.
        if change.after.parameters.len() != 1 {
            return None;
        }
        crate::analysis::test_grip_evidence::SEPARATION_WIDE_GRID
            .iter()
            .any(|value| {
                matches!(
                    (change.before.run(&[*value]), change.after.run(&[*value])),
                    (Some(Outcome::SelectedErr(old)), Some(Outcome::SelectedErr(new))) if old != new
                )
            })
            .then_some(change)
    }

    /// Both owner versions selected this variant at this exact call and
    /// returned the same payload. Unknown tags or argument values are inconclusive.
    pub(super) fn selected_err_agrees_at(&self, name: &str, call: &str) -> bool {
        let Some(arguments) =
            call_arguments(call, name).or_else(|| integer_call_arguments_at_name(call, name))
        else {
            return false;
        };
        matches!((self.before.run(&arguments), self.after.run(&arguments)),
            (Some(Outcome::SelectedErr(old)), Some(Outcome::SelectedErr(new))) if old == new)
    }

    /// The two versions of `name` when the diff shows the whole old owner:
    /// `old_definition` is the old text of `definition`, so neither version
    /// borrows a line from the other.
    pub(super) fn read_versions(
        definition: &str,
        old_definition: &str,
        name: &str,
    ) -> Option<Self> {
        Some(Self {
            after: ClosedOwner::read_current(definition, name)?,
            before: ClosedOwner::read(old_definition, name)?,
            changed_line: None,
            definition: None,
        })
    }

    /// The text type an integer-guard or `&str` owner is declared to return,
    /// `String` or (integer guards only) `str`: a name the owner's file must
    /// leave to the standard library (#20724).
    pub(super) fn returned_text_type(&self) -> Option<&str> {
        self.after
            .returns
            .as_deref()
            .filter(|returned| self.after.opaque() && ["String", "str"].contains(returned))
    }

    /// #12394 item 5: the two versions of one struct field's initializer,
    /// each read as a scalar owner over the same integer parameters, so a
    /// pinned value for `field` that neither version computes for `call` is
    /// provably unpinned. `field_ty` is the field's declared integer type; the
    /// parameters must have the same range, since the subset checks arithmetic
    /// in one type. The initializer is the text after `field:` on the changed
    /// line (`before` for the old version); anything outside the closed subset
    /// answers `None` and keeps today's reading.
    /// Main's (mixed) reading: the old field line `before` reads its earlier
    /// statements from the new `definition`. When the diff also changes a
    /// `let` above the field this mixes versions; #19190 keeps its refusal
    /// and adds [`Self::read_field_from_old_owner`]'s exact reading.
    pub(super) fn read_field(
        definition: &str,
        name: &str,
        changed_line: usize,
        before: &str,
        field: &str,
        field_ty: &str,
    ) -> Option<Self> {
        if before.trim().is_empty() || before.contains('\n') {
            return None;
        }
        Self::read_field_pair(
            definition,
            definition,
            name,
            changed_line,
            (before, false),
            field,
            field_ty,
        )
    }

    /// [`Self::read_field`] with the old version read from `old_definition`,
    /// the owner's old text rebuilt from the diff (#19190). The old field line is the rebuilt owner's own line at
    /// `changed_line`, held like a source line to ending its initializer on
    /// that line: the probe's `before` arrives with its trailing comma
    /// stripped, so the first line of a wrapped old initializer (`minor: k`
    /// over `+ 4,`) would otherwise read as a whole value. The rebuilt line
    /// must also be `before` itself, or the positional pairing and the
    /// probe disagree on which old line the field had.
    pub(super) fn read_field_from_old_owner(
        definition: &str,
        old_definition: &str,
        name: &str,
        changed_line: usize,
        before: &str,
        field: &str,
        field_ty: &str,
    ) -> Option<Self> {
        let old_line = old_definition.lines().nth(changed_line)?;
        if before.contains('\n')
            || !Self::old_field_line_is_whole(old_definition, changed_line, before, field)
            || definition.lines().count() != old_definition.lines().count()
        {
            return None;
        }
        Self::read_field_pair(
            definition,
            old_definition,
            name,
            changed_line,
            (old_line, true),
            field,
            field_ty,
        )
    }

    /// Whether the rebuilt `old_definition`'s line at `changed_line` is the
    /// probe's `before` (modulo surrounding space and a trailing comma) and
    /// holds `field`'s whole initializer, ending on that line. When it is not,
    /// the old value is not on that line at all (a wrapped initializer, or a
    /// pairing that disagrees with the probe), whatever the closed subset
    /// would make of it (#19190 review).
    pub(super) fn old_field_line_is_whole(
        old_definition: &str,
        changed_line: usize,
        before: &str,
        field: &str,
    ) -> bool {
        let bare = |line: &str| line.trim().trim_end_matches(',').trim_end().to_string();
        old_definition
            .lines()
            .nth(changed_line)
            .is_some_and(|old_line| {
                !before.trim().is_empty()
                    && bare(old_line) == bare(before)
                    && field_initializer(old_line, field, false).is_some()
            })
    }

    /// Both versions of the field: the new one from `definition`'s
    /// `changed_line`, the old one from `old_line` read through
    /// `old_definition`'s earlier statements (`old_line.1`: whether that
    /// line is a source line that must end its initializer).
    fn read_field_pair(
        definition: &str,
        old_definition: &str,
        name: &str,
        changed_line: usize,
        old_line: (&str, bool),
        field: &str,
        field_ty: &str,
    ) -> Option<Self> {
        let after_line = definition.lines().nth(changed_line)?;
        Some(Self {
            after: scalar_field_owner(
                definition,
                name,
                changed_line,
                after_line,
                true,
                field,
                field_ty,
            )?,
            before: scalar_field_owner(
                old_definition,
                name,
                changed_line,
                old_line.0,
                old_line.1,
                field,
                field_ty,
            )?,
            changed_line: None,
            definition: None,
        })
    }

    /// #19190: whether the new version of the changed field line reads in the
    /// closed subset, the half of [`Self::read_field`] that needs no old
    /// owner. A field whose new side reads could have had a closed reading,
    /// so a caller that cannot form the old side must not treat the missing
    /// reading as no refusal.
    pub(super) fn field_after_reads(
        definition: &str,
        name: &str,
        changed_line: usize,
        field: &str,
        field_ty: &str,
    ) -> bool {
        definition
            .lines()
            .nth(changed_line)
            .is_some_and(|after_line| {
                scalar_field_owner(
                    definition,
                    name,
                    changed_line,
                    after_line,
                    true,
                    field,
                    field_ty,
                )
                .is_some()
            })
    }

    /// #12808: both versions of a one-field integer tuple struct owner whose
    /// changed tail is `T(e)` / `Self(e)`, lowered to the scalar subset: every
    /// `T`-typed parameter (and `self`) becomes the field's integer, `p.0`
    /// becomes `p`, and the constructor wrapper is dropped. Anything else in
    /// the owner stays outside the subset and answers `None`.
    /// Both full owner texts lowered to the closed tuple subset (#19602).
    pub(super) fn read_tuple_versions(
        after_definition: &str,
        before_definition: &str,
        name: &str,
        tuple: &TupleOwner<'_>,
    ) -> Option<Self> {
        Some(Self {
            after: ClosedOwner::read(&lower_tuple_owner(after_definition, name, tuple)?, name)?,
            before: ClosedOwner::read(&lower_tuple_owner(before_definition, name, tuple)?, name)?,
            changed_line: None,
            definition: None,
        })
    }

    /// Whether the two versions return different values for some small
    /// operand vector, so the change is a real behavior change a test could
    /// notice with other operands, not a rewrite equal on every input
    /// (`a + b` to `b + a`), which the corpus labels credited.
    pub(super) fn versions_differ_somewhere(&self) -> bool {
        const PROBES: [i128; 5] = [1, 2, 3, 5, -2];
        let arity = self.after.parameters.len();
        if arity == 0 || arity > 3 || self.before.parameters.len() != arity {
            return false;
        }
        let total = PROBES.len().pow(arity as u32);
        (0..total).any(|mut code| {
            let arguments: Vec<i128> = (0..arity)
                .map(|_| {
                    let value = PROBES[code % PROBES.len()];
                    code /= PROBES.len();
                    value
                })
                .collect();
            matches!(
                (self.after.run(&arguments), self.before.run(&arguments)),
                (Some(after), Some(before)) if after != before
            )
        })
    }

    /// Whether both versions provably return the same value for `call` (the
    /// lowered `name(0, 0)`): a test cannot tell them apart whatever it pins.
    pub(super) fn versions_agree(&self, name: &str, call: &str) -> bool {
        let Some(arguments) = self.after.call_arguments(call, name) else {
            return false;
        };
        matches!(
            (self.after.run(&arguments), self.before.run(&arguments)),
            (Some(after), Some(before)) if after == before
        ) || self.panic_alike(&arguments)
    }

    /// #19571: both versions provably stop on the same arithmetic panic for
    /// these arguments, so the test's outcome is the same on either version.
    fn panic_alike(&self, arguments: &[i128]) -> bool {
        matches!(
            (
                self.after.arithmetic_panic(arguments),
                self.before.arithmetic_panic(arguments),
            ),
            (Some(after), Some(before)) if after == before
        )
    }

    /// #18826: the plain value the two versions return for `call` (the
    /// lowered `name(1, 2, 3)`), as `(before, after)`. `None` is "no
    /// evidence": an argument outside the subset or a value that is not a
    /// plain integer.
    pub(super) fn plain_values(&self, name: &str, call: &str) -> Option<(i128, i128)> {
        let arguments = call_arguments(call, name)?;
        match (self.before.run(&arguments)?, self.after.run(&arguments)?) {
            (Outcome::Plain(before), Outcome::Plain(after)) => Some((before, after)),
            _ => None,
        }
    }

    /// #18826: an initializer the diff does not change, for a field another
    /// field's rendering is read with: the one line of the owner's body after
    /// its opening brace that initializes `field`, standing in for both
    /// versions. Zero or several such lines (a wrapped signature that names the
    /// parameter, a repeated initializer) leave it unread, and so does a line
    /// that also initializes `changed`, the field the diff edits: that line is
    /// the replaced one, so its current text is not the old initializer.
    pub(super) fn read_unchanged_field(
        definition: &str,
        name: &str,
        field: &str,
        field_ty: &str,
        changed: &str,
    ) -> Option<Self> {
        let lines: Vec<&str> = definition.lines().collect();
        let item = lines
            .iter()
            .position(|line| line.contains(&format!("fn {name}")))?;
        let open = (item..lines.len()).find(|at| lines[*at].contains('{'))?;
        let mut initializers = lines
            .iter()
            .enumerate()
            .skip(open + 1)
            .filter(|(_, line)| field_initializer(line, field, false).is_some());
        let (Some((at, line)), None) = (initializers.next(), initializers.next()) else {
            return None;
        };
        if line_names_field(line, changed) {
            return None;
        }
        Self::read_field(
            definition,
            name,
            at,
            line.trim().trim_end_matches(',').trim_end(),
            field,
            field_ty,
        )
    }

    /// The owner as it stands, standing in for both versions when there is no
    /// diff (the repo-wide audit, #12394 item 3): a literal the current owner
    /// provably does not return is unpinned.
    pub(super) fn current(definition: &str, name: &str) -> Option<Self> {
        // The `&str` reading only credits a diff's changed guard return; the
        // audit's refusal over the current owner never reads it.
        let owner = ClosedOwner::read_current(definition, name).filter(|owner| !owner.opaque())?;
        Some(Self {
            before: owner.clone(),
            after: owner,
            changed_line: None,
            definition: None,
        })
    }

    /// An exact `Err(..)` pin at `call` when both versions agree there but
    /// the changed line sits on another exit (#22209).
    pub(super) fn err_pin_misses_changed_exit(
        &self,
        name: &str,
        call: &str,
        expected: &str,
    ) -> bool {
        if !matches!(literal_outcome(expected), Some(Outcome::Err)) {
            return false;
        }
        let Some(definition) = self.definition.as_deref() else {
            return false;
        };
        let Some(arguments) =
            call_arguments(call, name).or_else(|| integer_call_arguments_at_name(call, name))
        else {
            return false;
        };
        if arguments.len() != self.after.parameters.len() {
            return false;
        }
        let (Some((test_exit, test_after)), Some((_, test_before))) = (
            self.after.run_with_exit(&arguments),
            self.before.run_with_exit(&arguments),
        ) else {
            return false;
        };
        if test_after != test_before || !matches!(test_after, Outcome::Err) {
            return false;
        }
        let Some(changed_args) = self.arguments_for_changed_line(definition) else {
            return false;
        };
        let Some((changed_exit, _)) = self.after.run_with_exit(&changed_args) else {
            return false;
        };
        test_exit != changed_exit
    }

    fn arguments_for_changed_line(&self, definition: &str) -> Option<Vec<i128>> {
        let changed_line = self.changed_line?;
        let arity = self.after.parameters.len();
        const PROBES: [i128; 6] = [1, 2, 3, 5, 98, -2];
        let param = (arity == 1)
            .then(|| self.after.parameters.first().cloned())
            .flatten();
        if let Some(input) =
            literal_guard_input_for_line(definition, changed_line, param.as_deref())
        {
            return Some(vec![input]);
        }
        if arity == 1 {
            if let Some(target_exit) = guard_opening_index_for_line(definition, changed_line) {
                for probe in PROBES {
                    if self.after.run_with_exit(&[probe]).map(|(index, _)| index)
                        == Some(target_exit)
                        && probe_matches_changed_line_kind(
                            &self.after,
                            definition,
                            changed_line,
                            probe,
                        )
                    {
                        return Some(vec![probe]);
                    }
                }
            }
            // Tail changes (for example a final `else { Err(..) }` in an
            // `if` / `else if` chain) are not keyed by a guard opening line.
            let tail_exit = self.after.guards.len();
            for probe in PROBES {
                if self.after.run_with_exit(&[probe]).map(|(index, _)| index) == Some(tail_exit)
                    && probe_matches_changed_line_kind(&self.after, definition, changed_line, probe)
                {
                    return Some(vec![probe]);
                }
            }
        }
        None
    }

    /// #14387: whether an exact pin of `expected` on `call` provably tells the
    /// two versions apart: both run on the call's literal arguments, they
    /// reach the same exit with different values, and `expected` is one, so the pin
    /// passes on one version and fails on the other. `false` is "no
    /// evidence": an argument or the pinned value outside the subset, an
    /// unevaluated `Err(..)` payload, or versions that agree.
    pub(super) fn pin_discriminates(&self, name: &str, call: &str, expected: &str) -> bool {
        // #19534 residual: an owner with any rebuilt parameter runs on the
        // call's literal contents (rebuilt where its `let`s spell), not
        // their lengths, so an emptiness guard also sees rebuilt values.
        let runs = if self.reads_rebuilt() {
            let Some(contents) = call_string_contents(call, name) else {
                return false;
            };
            (
                self.after.run_str(&contents),
                self.before.run_str(&contents),
            )
        } else {
            let Some(arguments) = self.after.call_arguments(call, name) else {
                return false;
            };
            (
                self.after.run_with_exit(&arguments),
                self.before.run_with_exit(&arguments),
            )
        };
        let (Some((after_exit, after)), Some((before_exit, before)), Some(pinned)) =
            (runs.0, runs.1, self.after.literal_outcome(expected))
        else {
            return false;
        };
        // An `Err(..)` payload is not evaluated, so two `Err` exits may still
        // differ, and an `Err` pin cannot be matched to either one.
        if [&after, &before, &pinned].contains(&&Outcome::Err) {
            return false;
        }
        // #20058: a spelled `f64` may really be `f32` (a type alias, a
        // macro-emitted alias or a `use .. as f64`, in any file of the
        // crate), and no alias scan closes every such route. Two float
        // literals therefore count as different only when they also differ
        // after rounding to `f32`; a change that collapses at that width
        // passes the pin on both versions under the alias.
        let floats_separate = match (&after, &before) {
            (Outcome::Lit(Lit::Float(after_bits)), Outcome::Lit(Lit::Float(before_bits))) => {
                // Bit comparison: the literals are finite, so one `f32` bit
                // pattern is one value once zero's sign is folded. A literal
                // below `f32` range rounds to `-0.0`, which equals `0.0`.
                let narrow = |bits: u64| {
                    let value = f64::from_bits(bits) as f32;
                    (if value == 0.0 { 0.0f32 } else { value }).to_bits()
                };
                narrow(*after_bits) != narrow(*before_bits)
            }
            _ => true,
        };
        after_exit == before_exit
            && after != before
            && floats_separate
            && (pinned == after || pinned == before)
    }

    /// RIPR-SPEC-0197 (#19534): the `f64` each version returns for `call`
    /// (before, after) when both run on the call's literal arguments to the
    /// same exit and each exit is a finite float literal; `None` is "no
    /// evidence". Only the `&str` and integer-guard readings answer, and only
    /// for an owner declared `-> f64`, the width their float literals are read
    /// at. The decision a tolerance macro makes over the pair is
    /// `tolerance_macro::fails`'s.
    pub(super) fn guard_float_returns(&self, name: &str, call: &str) -> Option<(f64, f64)> {
        if !self.after.opaque()
            || self.after.returns.as_deref() != Some("f64")
            || self.before.returns.as_deref() != Some("f64")
        {
            return None;
        }
        // #19534 residual: as in `pin_discriminates`.
        let runs = if self.reads_rebuilt() {
            let contents = call_string_contents(call, name)?;
            (
                self.after.run_str(&contents)?,
                self.before.run_str(&contents)?,
            )
        } else {
            let arguments = self.after.call_arguments(call, name)?;
            (
                self.after.run_with_exit(&arguments)?,
                self.before.run_with_exit(&arguments)?,
            )
        };
        let (
            (after_exit, Outcome::Lit(Lit::Float(after))),
            (before_exit, Outcome::Lit(Lit::Float(before))),
        ) = runs
        else {
            return None;
        };
        (after_exit == before_exit)
            .then_some((f64::from_bits(before), f64::from_bits(after)))
            .filter(|(before, after)| before.is_finite() && after.is_finite())
    }

    /// #19142: the one declared return type both versions share, when it is a
    /// bare fixed-width integer name (`u8`..`u64`, `i8`..`i64`).
    pub(super) fn fixed_width_return_type(&self) -> Option<&str> {
        const FIXED_WIDTH: [&str; 8] = ["u8", "u16", "u32", "u64", "i8", "i16", "i32", "i64"];
        let (after, before) = (
            self.after.returns.as_deref()?,
            self.before.returns.as_deref()?,
        );
        (after == before && FIXED_WIDTH.contains(&after)).then_some(after)
    }

    /// #19142: the owner-level value an exact pin of `expected` on
    /// `helper(call)` stands for. Both versions run on the call's literal
    /// arguments to plain integers, the one-parameter `helper` runs on each
    /// to plain integers that differ, and `expected` is one of those two
    /// helper results, so the assertion passes on one version and fails on
    /// the other. The answer is the owner value whose helper result is
    /// `expected`. `None` is "no evidence": anything outside the subset, an
    /// `Ok`/`Some`/`Err` result, or a helper that maps both versions to one
    /// value (`x / 100`, `x % 4`, a constant).
    pub(super) fn through_helper_value(
        &self,
        name: &str,
        call: &str,
        helper: &ClosedOwner,
        expected: &str,
    ) -> Option<String> {
        if self.after.opaque() {
            return None;
        }
        let arguments = call_arguments(call, name)?;
        let Outcome::Plain(after) = self.after.run(&arguments)? else {
            return None;
        };
        let Outcome::Plain(before) = self.before.run(&arguments)? else {
            return None;
        };
        if helper.parameters.len() != 1 {
            return None;
        }
        let Outcome::Plain(helped_after) = helper.run(&[after])? else {
            return None;
        };
        let Outcome::Plain(helped_before) = helper.run(&[before])? else {
            return None;
        };
        let Outcome::Plain(pinned) = literal_outcome(expected)? else {
            return None;
        };
        if helped_after == helped_before {
            return None;
        }
        if pinned == helped_after {
            Some(after.to_string())
        } else if pinned == helped_before {
            Some(before.to_string())
        } else {
            None
        }
    }

    /// Whether `expected` is a value neither version provably returns for
    /// `call`: each returns something else or stops on an arithmetic panic
    /// (#19571), so the pin fails on both. Callers admit only tests without
    /// `should_panic`, where any panic fails the test. `false` is "no
    /// evidence", or a version agrees with the pin.
    pub(super) fn provably_unpinned(&self, name: &str, call: &str, expected: &str) -> bool {
        let misses = |owner: &ClosedOwner| {
            owner.provably_differs(name, call, expected)
                || call_arguments(call, name)
                    .is_some_and(|arguments| owner.arithmetic_panic(&arguments).is_some())
        };
        (misses(&self.after) && misses(&self.before))
            || self.overflow_unpinned(name, call, expected)
    }

    /// #19611: a version whose arithmetic leaves the declared integer range
    /// panics under the default test profile and wraps in a release build.
    /// The pin is refused when it is neither version's release-build result,
    /// which covers every in-range result and every wrapped one, so a pin of
    /// a wrapped value (which tells the versions apart under `--release`)
    /// keeps its credit. A call either version cannot be read for keeps its
    /// current result.
    fn overflow_unpinned(&self, name: &str, call: &str, expected: &str) -> bool {
        let Some(arguments) = call_arguments(call, name) else {
            return false;
        };
        let (Some((after, after_overflowed)), Some((before, before_overflowed))) = (
            self.after.run_wrapped(&arguments),
            self.before.run_wrapped(&arguments),
        ) else {
            return false;
        };
        let Some(pinned) = literal_outcome(expected) else {
            return false;
        };
        (after_overflowed || before_overflowed)
            && outcome_differs(after, pinned.clone())
            && outcome_differs(before, pinned)
    }

    /// See [`shorthand_siblings_match`]: the old owner's other literal fields
    /// are shorthand parameters pinned to the call's arguments.
    #[expect(
        clippy::too_many_arguments,
        reason = "policy:closed-field: whole-old proof context"
    )]
    pub(super) fn old_siblings_are_call_arguments(
        &self,
        new_definition: &str,
        old_definition: &str,
        name: &str,
        changed_line: usize,
        field_ty: &str,
        call: &str,
        siblings: &[(String, String)],
    ) -> bool {
        call_arguments(call, name).is_some_and(|arguments| {
            prefix_lets_all_run(
                old_definition,
                name,
                changed_line,
                field_ty,
                &self.before.parameters,
                &arguments,
            ) && shorthand_siblings_match(
                new_definition,
                old_definition,
                name,
                changed_line,
                &self.before.parameters,
                &arguments,
                siblings,
            )
        })
    }

    /// #19190 review round 6: for an old version read exactly from the
    /// diff's old owner, a call the new version evaluates but the old one
    /// does not (a parameter count the call does not match, so the test
    /// cannot compile against it, or a step that leaves the field's integer
    /// range, so it panics) cannot pass on the old version. A pin the new
    /// version provably misses then fails on both. Only an exact old owner
    /// may say this: a mixed reading's failure to run says nothing about
    /// the real old version.
    ///
    /// `old_definition` is that old owner: any straight-line `let` above the
    /// field that reads in the closed subset and fails for the call (round 7:
    /// `let j = minor - 5;` that the field never names) panics the old
    /// version too, though the field's own reading skips it.
    pub(super) fn exact_old_cannot_pass(
        &self,
        old_definition: &str,
        name: &str,
        changed_line: usize,
        field_ty: &str,
        call: &str,
        expected: &str,
    ) -> bool {
        let Some(arguments) = call_arguments(call, name) else {
            return false;
        };
        self.after.run(&arguments).is_some()
            && (self.before.run(&arguments).is_none()
                || prefix_let_fails(
                    old_definition,
                    name,
                    changed_line,
                    field_ty,
                    &self.before.parameters,
                    &arguments,
                ))
            && self.after.provably_differs(name, call, expected)
    }
}

/// #19572 / #19190 review round 8: whether the struct literal around
/// `changed_line` in `old_definition` holds, besides that line, only
/// shorthand fields (`major,`) naming a parameter of `parameters`, and every
/// sibling the test pins is one of them pinned to the call's argument for
/// that parameter.
fn shorthand_siblings_match(
    new_definition: &str,
    old_definition: &str,
    name: &str,
    changed_line: usize,
    parameters: &[String],
    arguments: &[i128],
    siblings: &[(String, String)],
) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(old_definition);
    let new_masked = crate::analysis::extract::mask_comments_and_strings(new_definition);
    let lines: Vec<&str> = masked.lines().collect();
    let new_lines: Vec<&str> = new_masked.lines().collect();
    let Some(item) = masked.find(&format!("fn {name}")) else {
        return false;
    };
    let signature_line = masked[..item].matches('\n').count();
    let Some(open_line) = (signature_line..lines.len()).find(|at| lines[*at].contains('{')) else {
        return false;
    };
    // Review round 12: a statement on the opening-brace line is not read.
    if !lines[open_line].trim_end().ends_with('{') {
        return false;
    }
    let mut bound: Vec<&str> = Vec::new();
    for at in 0..changed_line {
        let text = lines.get(at).map_or("", |line| line.trim());
        if let Some(binding) = text.strip_prefix("let ") {
            let name = binding
                .split_once('=')
                .map_or(binding, |(name, _)| name)
                .trim();
            bound.push(name.strip_prefix("mut ").unwrap_or(name).trim());
        } else if lines.get(at) != new_lines.get(at) {
            return false;
        }
    }
    if siblings
        .iter()
        .any(|(field, _)| bound.contains(&field.as_str()))
    {
        return false;
    }
    let Some(opener) = (open_line + 1..changed_line).find(|at| {
        let text = lines[*at].trim();
        !text.is_empty() && !text.starts_with("let ")
    }) else {
        return false;
    };
    if !lines[opener].trim_end().ends_with('{') {
        return false;
    }
    let mut shorthand: Vec<&str> = Vec::new();
    let mut closed = false;
    let mut holds_field = false;
    for (at, text) in lines.iter().enumerate().skip(opener + 1) {
        let text = text.trim();
        if at == changed_line {
            if text.contains(['{', '}', ';']) {
                return false;
            }
            holds_field = true;
            continue;
        }
        if text.is_empty() {
            continue;
        }
        if text.starts_with('}') {
            closed = true;
            break;
        }
        let bare = text.strip_suffix(',').unwrap_or(text).trim();
        if !is_identifier(bare) {
            return false;
        }
        shorthand.push(bare);
    }
    closed
        && holds_field
        && shorthand.len() == siblings.len()
        && siblings.iter().all(|(field, pinned)| {
            let Some(position) = parameters.iter().position(|parameter| parameter == field) else {
                return false;
            };
            shorthand.contains(&field.as_str())
                && arguments.get(position).is_some_and(|argument| {
                    pinned
                        .trim()
                        .parse::<i128>()
                        .is_ok_and(|value| value == *argument)
                })
        })
}

/// #19190 review round 7: whether a straight-line `let` above `changed_line`
/// reads in the closed subset and evaluates to nothing for `arguments`.
fn prefix_let_fails(
    definition: &str,
    name: &str,
    changed_line: usize,
    field_ty: &str,
    parameters: &[String],
    arguments: &[i128],
) -> bool {
    prefix_let_runs(
        definition,
        name,
        changed_line,
        field_ty,
        parameters,
        arguments,
    )
    .is_some_and(|runs| runs.contains(&Some(false)))
}

/// #19572: every straight-line `let` above `changed_line` provably runs for
/// `arguments`, or there is no proof.
fn prefix_lets_all_run(
    definition: &str,
    name: &str,
    changed_line: usize,
    field_ty: &str,
    parameters: &[String],
    arguments: &[i128],
) -> bool {
    prefix_let_runs(
        definition,
        name,
        changed_line,
        field_ty,
        parameters,
        arguments,
    )
    .is_some_and(|runs| runs.iter().all(|run| *run == Some(true)))
}

fn prefix_let_runs(
    definition: &str,
    name: &str,
    changed_line: usize,
    field_ty: &str,
    parameters: &[String],
    arguments: &[i128],
) -> Option<Vec<Option<bool>>> {
    let masked = crate::analysis::extract::mask_comments_and_strings(definition);
    let item = masked.find(&format!("fn {name}"))?;
    let signature_end = masked[item..].find(')').map(|at| at + item)?;
    let signature_prefix = masked[item..signature_end].trim_end();
    let lines: Vec<&str> = masked.lines().collect();
    let signature_line = masked[..item].matches('\n').count();
    let open_line = (signature_line..lines.len()).find(|at| lines[*at].contains('{'))?;
    if !lines[open_line].trim_end().ends_with('{') {
        return None;
    }
    let mut bindings: Vec<(String, String)> = Vec::new();
    let mut runs = Vec::new();
    for text in lines.get(open_line + 1..changed_line).unwrap_or_default() {
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let Some((bound, expr)) = text
            .strip_prefix("let ")
            .and_then(|binding| binding.split_once('='))
            .and_then(|(bound, expr)| Some((bound.trim(), expr.trim().strip_suffix(';')?.trim())))
        else {
            break;
        };
        if !is_identifier(bound) || expr.is_empty() || expr.contains(['=', '{', ';']) {
            runs.push(None);
            break;
        }
        let small_literal = expr
            .parse::<i128>()
            .is_ok_and(|value| (0..=i128::from(i32::MAX)).contains(&value));
        let expr = substitute(expr, &bindings);
        let literal_only = !expr.chars().any(|c| c.is_alphabetic() || c == '_');
        let run = prefix_let_contextual_run(
            name,
            signature_prefix,
            field_ty,
            &expr,
            parameters,
            arguments,
        );
        runs.push(if literal_only && !small_literal && run == Some(true) {
            None
        } else {
            run
        });
        bindings.retain(|(known, _)| known != bound);
        bindings.push((bound.to_string(), expr));
    }
    Some(runs)
}

/// The owner `fn name(<its parameters>) -> field_ty { <initializer of field on
/// line> }`: the struct field read as the scalar the subset evaluates. The
/// straight-line `let name = expr;` bindings before the changed line are
/// substituted into the initializer, so `let n = n + 1;` above
/// `retries: n + 1` reads as `(n + 1) + 1`. Any other statement before the
/// changed line (a guard, a mutation, a typed or `mut` binding) leaves the
/// owner unread, since the initializer would then name a value this reader
/// does not know.
fn scalar_field_owner(
    definition: &str,
    name: &str,
    changed_line: usize,
    line: &str,
    source_line: bool,
    field: &str,
    field_ty: &str,
) -> Option<ClosedOwner> {
    let range = range_of(field_ty)?;
    // The diff's removed side arrives as the probe's own text with the trailing
    // comma already stripped (`retries: n + 2`), so only a source line is held
    // to carrying its own terminator. A removed line that was itself wrapped
    // cannot be told from that fragment; the source line still has to be
    // terminated, so a wrapped initializer on the new side is never read.
    let mut initializer = field_initializer(line, field, !source_line)?;
    let masked = crate::analysis::extract::mask_comments_and_strings(definition);
    let item = masked.find(&format!("fn {name}"))?;
    let signature_end = masked[item..].find(')')? + item;
    let lines: Vec<&str> = masked.lines().collect();
    let signature_line = masked[..item].matches('\n').count();
    let open_line = (signature_line..lines.len()).find(|at| lines[*at].contains('{'))?;
    // Statements are scanned from the line after the opening brace, so anything
    // sharing that line (`{ let n = n + 1;`) would be skipped and the field read
    // from the unrebound parameter. Such an owner is not read.
    if !lines[open_line].trim_end().ends_with('{') {
        return None;
    }
    let mut bindings: Vec<(String, String)> = Vec::new();
    let mut in_literal = false;
    for text in lines.get(open_line + 1..changed_line).unwrap_or_default() {
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        if !in_literal && let Some(binding) = text.strip_prefix("let ") {
            let (bound, expr) = binding.split_once('=')?;
            let (bound, expr) = (bound.trim(), expr.trim().strip_suffix(';')?.trim());
            if !is_identifier(bound) || expr.is_empty() || expr.contains(['=', '{', ';']) {
                return None;
            }
            let expr = substitute(expr, &bindings);
            bindings.retain(|(known, _)| known != bound);
            bindings.push((bound.to_string(), expr));
            continue;
        }
        // The first other line must open the literal the changed line is in;
        // the lines after it are field initializers and may bind nothing.
        if !in_literal {
            let keyword = text.split_whitespace().next().unwrap_or("");
            if !text.contains('{')
                || matches!(
                    keyword,
                    "if" | "match" | "while" | "for" | "loop" | "unsafe" | "return" | "fn"
                )
            {
                return None;
            }
            in_literal = true;
        }
        let assigns = text
            .replace("==", "")
            .replace("!=", "")
            .replace("<=", "")
            .replace(">=", "")
            .contains('=');
        if text.contains("let ") || assigns {
            return None;
        }
    }
    initializer = substitute(&initializer, &bindings);
    let source = format!(
        "{} ) -> {field_ty} {{ {initializer} }}",
        masked[item..signature_end].trim_end()
    );
    let owner = ClosedOwner::read_ints(&source, name)?;
    (owner.range == range && owner.guards.is_empty() && matches!(owner.tail, Ret::Plain(_)))
        .then_some(owner)
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_')
        && chars.all(|c| crate::analysis::is_name_letter(c) || c == '_')
}

/// `text` with each identifier a binding names replaced, once and in one pass,
/// by that binding's parenthesized expression.
fn expr_names_parameter(expr: &str, parameters: &[String]) -> bool {
    parameters.iter().any(|parameter| {
        let bytes = expr.as_bytes();
        let mut at = 0;
        while at < bytes.len() {
            if (bytes[at].is_ascii_alphabetic() || !bytes[at].is_ascii()) || bytes[at] == b'_' {
                let start = at;
                while at < bytes.len()
                    && ((bytes[at].is_ascii_alphanumeric() || !bytes[at].is_ascii())
                        || bytes[at] == b'_')
                {
                    at += 1;
                }
                if &expr[start..at] == parameter.as_str() {
                    return true;
                }
            } else {
                at += 1;
            }
        }
        false
    })
}

/// A prefix `let` runs in the owner's parameter type when the initializer
/// names a parameter; otherwise it is typed by context (`i32` literals),
/// so execution is proved in `i32` (#19572 review).
fn prefix_let_contextual_run(
    name: &str,
    signature_prefix: &str,
    field_ty: &str,
    expr: &str,
    parameters: &[String],
    arguments: &[i128],
) -> Option<bool> {
    let (source, read_name, arguments) = if expr_names_parameter(expr, parameters) {
        (
            format!("{signature_prefix} ) -> {field_ty} {{ {expr} }}"),
            name,
            arguments,
        )
    } else {
        // Context-typed literals need a one-parameter shell: the closed
        // reader requires at least one typed parameter to establish range.
        (
            format!("fn ripr_prefix_let_check(_: i32) -> i32 {{ {expr} }}"),
            "ripr_prefix_let_check",
            &[0_i128][..],
        )
    };
    ClosedOwner::read(&source, read_name).map(|owner| owner.run(arguments).is_some())
}

fn substitute(text: &str, bindings: &[(String, String)]) -> String {
    let mut out = String::new();
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if (bytes[at].is_ascii_alphabetic() || !bytes[at].is_ascii()) || bytes[at] == b'_' {
            let start = at;
            while at < bytes.len()
                && ((bytes[at].is_ascii_alphanumeric() || !bytes[at].is_ascii())
                    || bytes[at] == b'_')
            {
                at += 1;
            }
            let word = &text[start..at];
            match bindings.iter().find(|(known, _)| known == word) {
                Some((_, expr)) => {
                    out.push('(');
                    out.push_str(expr);
                    out.push(')');
                }
                None => out.push_str(word),
            }
        } else {
            out.push(bytes[at] as char);
            at += 1;
        }
    }
    out
}

/// Whether `line` spells `field` as a whole word anywhere: the line may
/// initialize it, explicitly or by shorthand. Over-reads a mention inside
/// another initializer, which only refuses.
fn line_names_field(line: &str, field: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    line.match_indices(field).any(|(at, name)| {
        let (before, after) = line.split_at(at);
        let after = after.strip_prefix(name).unwrap_or(after);
        !before.ends_with(word) && !after.starts_with(word)
    })
}

/// The text of `field`'s initializer on `line`: after `field:` up to the
/// top-level `,` or the bracket that closes the literal. A line with a string,
/// a char, a comment or a second mention of the field is not read.
fn field_initializer(line: &str, field: &str, may_end_unterminated: bool) -> Option<String> {
    if line.contains(['"', '\'']) || line.contains("//") || line.contains("/*") {
        return None;
    }
    let bytes = line.as_bytes();
    let mut found = None;
    let mut from = 0;
    while let Some(offset) = line[from..].find(field) {
        let start = from + offset;
        let end = start + field.len();
        from = end;
        let before_ok = start == 0
            || !((bytes[start - 1].is_ascii_alphanumeric() || !bytes[start - 1].is_ascii())
                || bytes[start - 1] == b'_');
        let rest = line[end..].trim_start();
        if before_ok && rest.starts_with(':') && !rest.starts_with("::") {
            if found.is_some() {
                return None;
            }
            found = Some(&rest[1..]);
        }
    }
    // #18826: a shorthand initializer (`minor,`) is `minor: minor`.
    let Some(rest) = found else {
        let shorthand = line.trim().trim_end_matches(',').trim();
        // A bare name with no `,` may continue on the next line (`patch` /
        // `: major,`), so it reads as shorthand only where an unterminated
        // end is allowed.
        let terminated = may_end_unterminated || line.trim_end().ends_with(',');
        return (shorthand == field && is_identifier(field) && terminated)
            .then(|| field.to_string());
    };
    let mut depth = 0usize;
    // The initializer must end on this line. Reaching the end of the line
    // without a top-level `,` or closing bracket means the expression may
    // continue on the next line (rustfmt wraps `retries: n` / `+ 1,`), and a
    // truncated initializer would be judged as the whole one.
    let mut stop = None;
    for (at, byte) in rest.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' if depth == 0 => {
                stop = Some(at);
                break;
            }
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                stop = Some(at);
                break;
            }
            _ => {}
        }
    }
    let text = match stop {
        Some(stop) => &rest[..stop],
        None if may_end_unterminated => rest,
        None => return None,
    }
    .trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn identifier_boundary_before(text: &str, start: usize) -> bool {
    start == 0
        || !matches!(
            text.as_bytes().get(start.wrapping_sub(1)).copied(),
            Some(byte) if byte.is_ascii_alphanumeric() || byte == b'_'
        )
}

/// Start index of the rightmost `name(..)` with an identifier boundary (#22209).
pub(super) fn rightmost_bounded_name_call_start(call: &str, name: &str) -> Option<usize> {
    let needle = format!("{name}(");
    let mut search_end = call.len();
    while let Some(at) = call[..search_end].rfind(&needle) {
        if identifier_boundary_before(call, at) {
            return Some(at);
        }
        search_end = at;
    }
    None
}

/// Integer arguments of the rightmost `name(..)` in `call`, for example
/// `P::default().check(98)` (#22209).
pub(super) fn integer_call_arguments_at_name(call: &str, name: &str) -> Option<Vec<i128>> {
    let at = rightmost_bounded_name_call_start(call, name)?;
    call_arguments(&call[at..], name)
}

/// Whether an exact `Err(..)` pin names a variant both versions already return
/// from another exit at this call (#22209).
pub(in crate::analysis) fn exact_err_pin_skips_changed_return(
    site: &super::owner_pin::SameVariantExactErrPinSite<'_>,
    call: &str,
    expected: &str,
    closed: Option<&ClosedChange>,
) -> bool {
    let super::owner_pin::SameVariantExactErrPinSite {
        owner_body,
        changed_line_in_body,
        changed_exit_expression,
        name,
        sole_integer_parameter,
    } = *site;
    if let Some(change) = closed
        && change.err_pin_misses_changed_exit(name, call, expected)
    {
        return true;
    }
    let Some(parameter) = sole_integer_parameter.map(str::to_string).or_else(|| {
        ClosedOwner::read(owner_body, name)
            .filter(|owner| owner.parameters.len() == 1)
            .and_then(|owner| owner.parameters.first().cloned())
    }) else {
        return false;
    };
    let Some(variant) = err_variant_in_return(expected) else {
        return false;
    };
    let Some(arguments) = integer_call_arguments_at_name(call, name) else {
        return false;
    };
    if arguments.len() != 1 {
        return false;
    }
    let test_input = arguments[0];
    let Some(changed_input) = guard_input_for_changed_exit(
        owner_body,
        changed_line_in_body,
        changed_exit_expression,
        Some(parameter.as_str()),
    ) else {
        return false;
    };
    if test_input == changed_input {
        return false;
    }
    return_err_variant_for_input(owner_body, test_input, Some(parameter.as_str())).as_deref()
        == Some(variant.as_str())
        && return_err_variant_for_input(owner_body, changed_input, Some(parameter.as_str()))
            .as_deref()
            == Some(variant.as_str())
}

fn err_variant_in_return(expected: &str) -> Option<String> {
    let inner = expected
        .trim()
        .strip_prefix("Err(")?
        .trim_end_matches(')')
        .trim();
    (!inner.is_empty()).then(|| inner.to_string())
}

fn changed_line_expects_err(definition: &str, changed_line: usize) -> bool {
    definition
        .lines()
        .nth(changed_line)
        .is_some_and(|line| line.trim().contains("Err("))
}

fn probe_matches_changed_line_kind(
    owner: &ClosedOwner,
    definition: &str,
    changed_line: usize,
    probe: i128,
) -> bool {
    let Some((_, outcome)) = owner.run_with_exit(&[probe]) else {
        return false;
    };
    let expects_err = changed_line_expects_err(definition, changed_line);
    let is_err = matches!(outcome, Outcome::Err | Outcome::SelectedErr(_));
    expects_err == is_err
}

fn guard_opening_index_for_line(definition: &str, changed_line: usize) -> Option<usize> {
    let mut last_guard = None;
    let mut guard_count = 0usize;
    for (index, line) in definition.lines().enumerate() {
        let trimmed = line.trim();
        let opens_guard = trimmed.starts_with("if ")
            || trimmed.starts_with("} else if ")
            || trimmed.starts_with("else if ");
        if opens_guard {
            if index <= changed_line {
                last_guard = Some(guard_count);
            }
            guard_count += 1;
        }
    }
    last_guard
}

fn return_err_variant_for_input(
    body: &str,
    input: i128,
    parameter: Option<&str>,
) -> Option<String> {
    let lines: Vec<_> = body.lines().collect();
    for (index, line) in lines.iter().enumerate() {
        if eq_literal_guard_on_line(line, parameter) != Some(input) {
            continue;
        }
        for next in lines.iter().skip(index + 1).take(5) {
            if let Some(variant) = return_err_variant_on_line(next) {
                return Some(variant);
            }
            if next.contains('}') {
                break;
            }
        }
    }
    None
}

fn return_err_variant_on_line(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if !trimmed.starts_with("return") {
        return None;
    }
    let rest = trimmed.strip_prefix("return")?.trim().trim_end_matches(';');
    err_variant_in_return(rest)
}

fn guard_input_for_changed_exit(
    owner_body: &str,
    changed_line_in_body: usize,
    changed_exit_expression: &str,
    parameter: Option<&str>,
) -> Option<i128> {
    let needle = changed_exit_expression.trim().trim_end_matches(';');
    if needle.is_empty() {
        return literal_guard_input_for_line(owner_body, changed_line_in_body, parameter);
    }
    let mut matches = Vec::new();
    for (index, line) in owner_body.lines().enumerate() {
        let trimmed = line.trim();
        if (trimmed == needle || trimmed.contains(needle))
            && let Some(input) = literal_guard_input_for_line(owner_body, index, parameter)
        {
            matches.push((index, input));
        }
    }
    match matches.as_slice() {
        [] => literal_guard_input_for_line(owner_body, changed_line_in_body, parameter),
        [(_, input)] => Some(*input),
        _ => matches
            .iter()
            .find(|(index, _)| *index == changed_line_in_body)
            .or_else(|| {
                matches
                    .iter()
                    .min_by_key(|(index, _)| index.abs_diff(changed_line_in_body))
            })
            .map(|(_, input)| *input),
    }
}

/// Whether the braced block opened on `guard_index` still encloses `changed_line`.
fn literal_guard_block_encloses_line(
    lines: &[&str],
    guard_index: usize,
    changed_line: usize,
) -> bool {
    if guard_index == changed_line {
        return true;
    }
    if guard_index > changed_line {
        return false;
    }
    let Some(open_at) = lines[guard_index].find('{') else {
        return false;
    };
    let mut depth = 0i64;
    let block = lines.iter().enumerate().skip(guard_index);
    for (line_index, line) in block.take_while(|(index, _)| *index <= changed_line) {
        let segment = if line_index == guard_index {
            &line[open_at..]
        } else {
            line
        };
        for ch in segment.chars() {
            if ch == '{' {
                depth += 1;
            } else if ch == '}' {
                depth -= 1;
            }
        }
        if depth <= 0 && line_index < changed_line {
            return false;
        }
    }
    depth > 0
}

/// The `== N` literal on a guard line that encloses `changed_line`.
fn literal_guard_input_for_line(
    definition: &str,
    changed_line: usize,
    parameter: Option<&str>,
) -> Option<i128> {
    let lines: Vec<&str> = definition.lines().collect();
    if changed_line >= lines.len() {
        return None;
    }
    for index in (0..=changed_line).rev() {
        let line = lines[index];
        let Some(input) = eq_literal_guard_on_line(line, parameter) else {
            continue;
        };
        if literal_guard_block_encloses_line(&lines, index, changed_line) {
            return Some(input);
        }
    }
    None
}

fn eq_literal_guard_on_line(line: &str, parameter: Option<&str>) -> Option<i128> {
    let trimmed = line.trim();
    let without_if = trimmed
        .strip_prefix("if")
        .or_else(|| trimmed.strip_prefix("} else if"))
        .or_else(|| trimmed.strip_prefix("else if"))
        .unwrap_or(trimmed)
        .trim();
    let eq = without_if.find("==")?;
    if let Some(parameter) = parameter {
        let left = without_if[..eq].trim();
        let ident = left.split_whitespace().next()?;
        if ident != parameter {
            return None;
        }
    }
    let right = without_if[eq + 2..].trim().trim_end_matches('{').trim();
    right.parse().ok()
}

fn call_arguments(call: &str, name: &str) -> Option<Vec<i128>> {
    let tokens = lex(call)?;
    let mut tokens = tokens.iter().peekable();
    if tokens.next()? != &Token::Ident(name.to_string()) || tokens.next()? != &Token::Sym("(") {
        return None;
    }
    let mut arguments = Vec::new();
    loop {
        match tokens.next()? {
            Token::Sym(")") => break,
            Token::Sym("-") => match tokens.next()? {
                Token::Int(digits) => arguments.push(-digits.parse::<i128>().ok()?),
                _ => return None,
            },
            Token::Int(digits) => arguments.push(digits.parse().ok()?),
            _ => return None,
        }
        match tokens.next()? {
            Token::Sym(",") => {}
            Token::Sym(")") => break,
            _ => return None,
        }
    }
    tokens.next().is_none().then_some(arguments)
}

/// The pinned value as a literal: `4`, `-4`, `Ok(4)`, `Some(4)`, `Err(..)`
/// or `None`. An `Err(..)` pin is read without its payload.
fn literal_outcome(expected: &str) -> Option<Outcome> {
    let tokens = lex(expected)?;
    let signed = |tokens: &[Token]| -> Option<i128> {
        match tokens {
            [Token::Int(digits)] => digits.parse().ok(),
            [Token::Sym("-"), Token::Int(digits)] => digits.parse::<i128>().ok().map(|n| -n),
            _ => None,
        }
    };
    match tokens.as_slice() {
        [Token::Ident(word)] if word == "None" => Some(Outcome::None),
        [
            Token::Ident(word),
            Token::Sym("("),
            inner @ ..,
            Token::Sym(")"),
        ] => match word.as_str() {
            "Ok" => signed(inner).map(Outcome::Ok),
            "Some" => signed(inner).map(Outcome::Some),
            "Err" => Some(Outcome::Err),
            _ => None,
        },
        other => signed(other).map(Outcome::Plain),
    }
}

/// `name("", "abc")` (optionally with a trailing comma and line breaks) as the
/// byte length of each plain string literal. A raw, byte or C string, an escape
/// and any argument that is not a literal are not read, so a length is only
/// ever compared with zero for the literal the test spelled.
/// The plain string-literal contents of `name("..", ..)` in order; any
/// other argument shape is not read. Used by the `ParamEq` reading, where
/// equality of the rebuilt arguments — not their lengths — decides.
fn call_string_contents(call: &str, name: &str) -> Option<Vec<String>> {
    let tokens = lex_source(call)?;
    let mut tokens = tokens.iter().peekable();
    let Some(Token::Ident(callee)) = tokens.next() else {
        return None;
    };
    if callee != name || tokens.next()? != &Token::Sym("(") {
        return None;
    }
    let mut arguments = Vec::new();
    loop {
        match tokens.next()? {
            Token::Sym(")") => break,
            Token::Str(content) => arguments.push(content.clone()),
            _ => return None,
        }
        match tokens.next()? {
            Token::Sym(",") => {}
            Token::Sym(")") => break,
            _ => return None,
        }
    }
    tokens.next().is_none().then_some(arguments)
}

fn call_string_arguments(call: &str, name: &str) -> Option<Vec<i128>> {
    let tokens = lex_source(call)?;
    let mut tokens = tokens.iter().peekable();
    if tokens.next()? != &Token::Ident(name.to_string()) || tokens.next()? != &Token::Sym("(") {
        return None;
    }
    let mut arguments = Vec::new();
    loop {
        match tokens.next()? {
            Token::Sym(")") => break,
            Token::Str(content) => arguments.push(i128::try_from(content.len()).ok()?),
            _ => return None,
        }
        match tokens.next()? {
            Token::Sym(",") => {}
            Token::Sym(")") => break,
            _ => return None,
        }
    }
    tokens.next().is_none().then_some(arguments)
}

/// The pinned value in the `&str` reading: a signed integer or float, `true`,
/// `false` or a plain string literal, which `"a".to_string()` and its like
/// compare equal to. Anything else is not a literal pin.
fn literal_outcome_str(expected: &str) -> Option<Outcome> {
    let mut tokens = lex_source(expected)?;
    if let [Token::Str(_), rest @ ..] = tokens.as_slice()
        && !rest.is_empty()
    {
        let mut parser = Parser {
            tokens: rest,
            at: 0,
            parameters: &[],
            selected_err: None,
        };
        if !(parser.eat_sym(".") && parser.owning_method() && parser.at == rest.len()) {
            return None;
        }
        tokens.truncate(1);
    }
    let (negative, rest) = match tokens.as_slice() {
        [Token::Sym("-"), rest @ ..] => (true, rest),
        rest => (false, rest),
    };
    match rest {
        [Token::Int(digits)] => {
            let value: i128 = digits.parse().ok()?;
            Some(Outcome::Plain(if negative { -value } else { value }))
        }
        [Token::Float(text)] => {
            float_bits(text, negative).map(|bits| Outcome::Lit(Lit::Float(bits)))
        }
        [Token::Ident(word)] if !negative && (word == "true" || word == "false") => {
            Some(Outcome::Lit(Lit::Bool(word == "true")))
        }
        [Token::Str(content)] if !negative => Some(Outcome::Lit(Lit::Str(content.clone()))),
        _ => None,
    }
}

/// Whether `text` is one value the opaque-tail readings evaluate: a signed
/// integer or float, `true`, `false`, a plain string, or a `String` built from
/// one ([`Parser::str_literal`]).
pub(super) fn is_str_reading_literal(text: &str) -> bool {
    lex_source(text).is_some_and(|tokens| {
        let mut parser = Parser {
            tokens: &tokens,
            at: 0,
            parameters: &[],
            selected_err: None,
        };
        parser.str_literal().is_some() && parser.at == tokens.len()
    })
}

/// The tuple struct an owner is lowered over (#12808).
pub(super) struct TupleOwner<'a> {
    /// The struct's name, as the owner's tail and parameters spell it.
    pub(super) type_name: &'a str,
    /// The field's built-in integer type.
    pub(super) inner: &'a str,
    /// Whether `Self` and a bare `self` receiver name `type_name`.
    pub(super) self_is_type: bool,
}

fn is_word_byte(byte: u8) -> bool {
    (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_'
}

/// `text` with each `word` followed by `suffix` (and not part of a longer
/// path or identifier) replaced by `replacement`.
pub(super) fn replace_word(text: &str, word: &str, suffix: &str, replacement: &str) -> String {
    let needle = format!("{word}{suffix}");
    let bytes = text.as_bytes();
    let mut out = String::new();
    let mut from = 0;
    while let Some(offset) = text[from..].find(&needle) {
        let start = from + offset;
        let end = start + needle.len();
        let before_ok = start == 0
            || !(is_word_byte(bytes[start - 1]) || matches!(bytes[start - 1], b'.' | b':'));
        let after_ok = suffix.ends_with('(') || end >= bytes.len() || !is_word_byte(bytes[end]);
        out.push_str(&text[from..start]);
        out.push_str(if before_ok && after_ok {
            replacement
        } else {
            &needle
        });
        from = end;
    }
    out.push_str(&text[from..]);
    out
}

/// The owner as `fn name(p: int, ..) -> int { <body> }`.
fn lower_tuple_owner(definition: &str, name: &str, tuple: &TupleOwner<'_>) -> Option<String> {
    let masked = crate::analysis::extract::mask_comments_and_strings(definition);
    let item = masked.find(&format!("fn {name}"))?;
    let masked = &masked[item..];
    let open = masked.find('{')?;
    let close = masked.rfind('}')?;
    if close <= open {
        return None;
    }
    let signature = &masked[..open];
    let params_open = signature.find('(')?;
    let params_close = signature.rfind(')')?;
    if params_close < params_open || signature[..params_open].trim() != format!("fn {name}") {
        return None;
    }
    let returned = signature[params_close + 1..]
        .trim()
        .strip_prefix("->")?
        .trim();
    let names_type = |ty: &str| ty == tuple.type_name || (tuple.self_is_type && ty == "Self");
    if !names_type(returned) {
        return None;
    }
    let mut body = masked[open + 1..close].to_string();
    let mut lowered = Vec::new();
    let mut lowered_names: Vec<&str> = Vec::new();
    for parameter in signature[params_open + 1..params_close].split(',') {
        let parameter = parameter.trim();
        if parameter.is_empty() {
            continue;
        }
        let (parameter_name, replacement) = if parameter == "self" {
            if !tuple.self_is_type {
                return None;
            }
            ("self", "self_")
        } else {
            let (parameter_name, ty) = parameter.split_once(':')?;
            let parameter_name = parameter_name.trim();
            if !names_type(ty.trim())
                || parameter_name.is_empty()
                || !parameter_name.bytes().all(is_word_byte)
            {
                return None;
            }
            (parameter_name, parameter_name)
        };
        body = replace_word(&body, parameter_name, ".0", replacement);
        // `self` lowers to `self_`: a parameter already named `self_`, or a
        // repeated name, would alias two operands.
        if parameter_name == "self_" || lowered_names.contains(&replacement) {
            return None;
        }
        lowered_names.push(replacement);
        lowered.push(format!("{replacement}: {}", tuple.inner));
    }
    body = replace_word(&body, "Self", "(", "(");
    body = replace_word(&body, tuple.type_name, "(", "(");
    Some(format!(
        "fn {name}({}) -> {} {{{body}}}",
        lowered.join(", "),
        tuple.inner
    ))
}

fn peel_outer_parens(mut text: &str) -> &str {
    loop {
        let trimmed = text.trim();
        if !(trimmed.starts_with('(') && trimmed.ends_with(')')) {
            return text.trim();
        }
        let masked = crate::analysis::extract::mask_comments_and_strings(trimmed);
        let mut depth = 0i32;
        let mut closes_at = None;
        for (at, byte) in masked.bytes().enumerate() {
            match byte {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        closes_at = Some(at);
                        break;
                    }
                }
                _ => {}
            }
        }
        if closes_at != Some(trimmed.len() - 1) {
            return text.trim();
        }
        text = &trimmed[1..trimmed.len() - 1];
    }
}

fn peel_tuple_field_zero(operand: &str) -> &str {
    peel_outer_parens(
        operand
            .trim()
            .strip_suffix(".0")
            .map(str::trim)
            .unwrap_or(operand),
    )
}

/// Lower `Money(2) + Money(3)` for `add` / `Money` when both sides are literal
/// `type_name(..)` and `token` is the operator (`+`).
fn lower_tuple_binary_operator(
    call: &str,
    name: &str,
    type_name: &str,
    token: &str,
) -> Option<String> {
    let call = peel_tuple_field_zero(call);
    let masked = crate::analysis::extract::mask_comments_and_strings(call);
    let literal = |operand: &str| -> Option<String> {
        let operand = peel_outer_parens(operand.trim());
        let rest = operand.strip_prefix(type_name)?.trim_start();
        let inner = rest.strip_prefix('(')?.strip_suffix(')')?;
        Some(inner.trim().to_string())
    };
    let mut depth = 0i32;
    let mut split_at = None;
    for (at, ch) in masked.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ if depth == 0 && masked[at..].starts_with(token) => {
                split_at = Some(at);
                break;
            }
            _ => {}
        }
    }
    let split_at = split_at?;
    let left = literal(&call[..split_at])?;
    let right = literal(call[split_at + token.len()..].trim())?;
    Some(format!("{name}({left}, {right})"))
}

/// The call `Money(0).add(Money(1))` or `plus(Money(0), Money(1))` of owner
/// `name` as the scalar call `name(0, 1)`, when every operand is a literal
/// `type_name(<literal>)`. Operator syntax (`Money(0) + Money(1)` for
/// `add`) is lowered the same way (#19602).
pub(super) fn peel_balanced_outer_parens(text: &str) -> &str {
    let mut text = text.trim();
    while let Some(rest) = text.strip_prefix('(')
        && let Some(without_close) = rest.strip_suffix(')')
    {
        let masked = crate::analysis::extract::mask_comments_and_strings(text);
        let bytes = masked.as_bytes();
        if bytes.first() != Some(&b'(') {
            break;
        }
        let mut depth = 0usize;
        let mut close_at = None;
        for (offset, byte) in bytes.iter().enumerate() {
            if *byte == b'(' {
                depth += 1;
            } else if *byte == b')' {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    close_at = Some(offset);
                    break;
                }
            }
        }
        if close_at != Some(text.len() - 1) {
            break;
        }
        text = without_close.trim();
    }
    text
}

pub(super) fn lower_tuple_call(call: &str, name: &str, type_name: &str) -> Option<String> {
    let call = peel_balanced_outer_parens(call);
    lower_tuple_call_named(call, name, type_name).or_else(|| {
        let token = super::related_tests::operator_dispatch::binary_std_operator_token(name)?;
        lower_tuple_binary_operator(call, name, type_name, token)
    })
}

fn lower_tuple_call_named(call: &str, name: &str, type_name: &str) -> Option<String> {
    let call = call.trim();
    let masked = crate::analysis::extract::mask_comments_and_strings(call);
    let literal = |operand: &str| -> Option<String> {
        let rest = operand.trim().strip_prefix(type_name)?.trim_start();
        let inner = rest.strip_prefix('(')?.strip_suffix(')')?;
        Some(inner.trim().to_string())
    };
    let split = |text: &str| -> Vec<String> {
        let mut items = Vec::new();
        let (mut depth, mut start) = (0usize, 0usize);
        for (at, byte) in text.bytes().enumerate() {
            match byte {
                b'(' => depth += 1,
                b')' => depth = depth.saturating_sub(1),
                b',' if depth == 0 => {
                    items.push(text[start..at].to_string());
                    start = at + 1;
                }
                _ => {}
            }
        }
        if !text[start..].trim().is_empty() {
            items.push(text[start..].to_string());
        }
        items
    };
    let mut operands = Vec::new();
    let arguments = if let Some(rest) = masked.strip_prefix(&format!("{name}(")) {
        rest.strip_suffix(')')?
    } else {
        let marker = format!(".{name}(");
        let at = masked.find(&marker)?;
        if masked[at + 1..].contains(&marker) {
            return None;
        }
        operands.push(literal(&masked[..at])?);
        masked[at + marker.len()..].strip_suffix(')')?
    };
    for operand in split(arguments) {
        operands.push(literal(&operand)?);
    }
    Some(format!("{name}({})", operands.join(", ")))
}

#[cfg(test)]
thread_local! {
    /// How many owner texts this thread has read as the closed subset.
    static CLOSED_OWNER_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod read_current_tests;

#[cfg(test)]
mod param_eq_tests;

#[cfg(test)]
mod str_guard_tests;

#[cfg(test)]
mod float_guard_tests;

#[cfg(test)]
mod int_guard_tests;
#[cfg(test)]
mod len_guard_tests;

#[cfg(test)]
mod tests;
