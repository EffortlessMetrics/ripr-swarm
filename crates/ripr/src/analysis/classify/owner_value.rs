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

/// A value the closed subset can compute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Plain(i128),
    Ok(i128),
    Some(i128),
    /// `Err(..)`: the payload is not evaluated.
    Err,
    None,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Ident(String),
    Int(String),
    Sym(&'static str),
}

const SYMBOLS: [&str; 20] = [
    "==", "!=", "<=", ">=", "&&", "||", "(", ")", "{", "}", "<", ">", "+", "-", "*", "/", "%", ",",
    ";", ":",
];

fn lex(text: &str) -> Option<Vec<Token>> {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        if byte.is_ascii_whitespace() {
            at += 1;
        } else if byte.is_ascii_alphabetic() || byte == b'_' {
            let start = at;
            while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
                at += 1;
            }
            tokens.push(Token::Ident(text[start..at].to_string()));
        } else if byte.is_ascii_digit() {
            let start = at;
            while at < bytes.len() && (bytes[at].is_ascii_digit() || bytes[at] == b'_') {
                at += 1;
            }
            // A suffix (`3u8`), a radix prefix (`0x1`) or a float tail
            // changes the type or the value this reader assumes.
            if at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'.') {
                return None;
            }
            let digits = &text[start..at];
            if digits.contains('_') {
                return None;
            }
            tokens.push(Token::Int(digits.to_string()));
        } else {
            let rest = &text[at..];
            // `->` is the one two-byte symbol only the signature uses.
            if rest.starts_with("->") {
                tokens.push(Token::Sym("->"));
                at += 2;
                continue;
            }
            let symbol = SYMBOLS.iter().find(|symbol| rest.starts_with(**symbol))?;
            tokens.push(Token::Sym(symbol));
            at += symbol.len();
        }
    }
    Some(tokens)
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

#[derive(Clone, Debug)]
enum Expr {
    Literal(i128),
    Param(usize),
    Negate(Box<Expr>),
    Binary(Box<Expr>, char, Box<Expr>),
}

#[derive(Clone, Debug)]
enum Cond {
    Compare(Expr, &'static str, Expr),
    And(Box<Cond>, Box<Cond>),
    Or(Box<Cond>, Box<Cond>),
}

#[derive(Clone, Debug)]
enum Ret {
    Plain(Expr),
    Ok(Expr),
    Some(Expr),
    Err,
    None,
}

/// The owner as the closed subset reads it.
#[derive(Clone, Debug)]
pub(super) struct ClosedOwner {
    parameters: Vec<String>,
    range: (i128, i128),
    guards: Vec<(Cond, Ret)>,
    tail: Ret,
    /// The declared return type when the signature ends in exactly
    /// `-> <one type name>` (#19142 reads it to match a helper's parameter).
    returns: Option<String>,
}

struct Parser<'a> {
    tokens: &'a [Token],
    at: usize,
    parameters: &'a [String],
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
            Token::Sym(_) => None,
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

    fn ret(&mut self) -> Option<Ret> {
        if self.eat_ident("Err") {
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
            if parameter_type.as_ref().is_some_and(|seen| seen != ty) || parameter == "self" {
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
            guards,
            tail,
            returns,
        })
    }

    fn eval(&self, expr: &Expr, arguments: &[i128]) -> Option<i128> {
        let (low, high) = self.range;
        let value = match expr {
            Expr::Literal(value) => *value,
            Expr::Param(position) => *arguments.get(*position)?,
            Expr::Negate(inner) => self.eval(inner, arguments)?.checked_neg()?,
            Expr::Binary(left, operator, right) => {
                let (left, right) = (self.eval(left, arguments)?, self.eval(right, arguments)?);
                match operator {
                    '+' => left.checked_add(right)?,
                    '-' => left.checked_sub(right)?,
                    '*' => left.checked_mul(right)?,
                    '/' => left.checked_div(right)?,
                    '%' => left.checked_rem(right)?,
                    _ => return None,
                }
            }
        };
        (low..=high).contains(&value).then_some(value)
    }

    fn holds(&self, cond: &Cond, arguments: &[i128]) -> Option<bool> {
        Some(match cond {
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
            Ret::Plain(expr) => Outcome::Plain(self.eval(expr, arguments)?),
            Ret::Ok(expr) => Outcome::Ok(self.eval(expr, arguments)?),
            Ret::Some(expr) => Outcome::Some(self.eval(expr, arguments)?),
            Ret::Err => Outcome::Err,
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

    /// Whether the owner, called as `call` (`name(17, 5)`), provably returns
    /// something other than the pinned `expected` (`Ok(4)`). `false` is "no
    /// evidence": the call or the expected value is outside the subset, or
    /// they agree.
    pub(super) fn provably_differs(&self, name: &str, call: &str, expected: &str) -> bool {
        let Some(arguments) = call_arguments(call, name) else {
            return false;
        };
        let (Some(returned), Some(pinned)) = (self.run(&arguments), literal_outcome(expected))
        else {
            return false;
        };
        match (returned, pinned) {
            (Outcome::Ok(a), Outcome::Ok(b))
            | (Outcome::Some(a), Outcome::Some(b))
            | (Outcome::Plain(a), Outcome::Plain(b)) => a != b,
            // The owner's own exit is the other variant of the pinned one.
            (Outcome::Err | Outcome::None, Outcome::Ok(_) | Outcome::Some(_)) => true,
            (Outcome::Ok(_), Outcome::Some(_))
            | (Outcome::Some(_), Outcome::Ok(_))
            | (Outcome::Plain(_), _)
            | (_, Outcome::Plain(_)) => false,
            // The payload of an `Err(..)` is not evaluated, and a variant the
            // owner returns matches a pin on that variant.
            (Outcome::Err | Outcome::None, Outcome::Err | Outcome::None)
            | (Outcome::Ok(_) | Outcome::Some(_), Outcome::Err | Outcome::None) => false,
        }
    }
}

/// The owner before and after the diff's changed line.
#[derive(Clone, Debug)]
pub(super) struct ClosedChange {
    after: ClosedOwner,
    before: ClosedOwner,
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
        Some(Self {
            after: ClosedOwner::read_current(definition, name)?,
            before: ClosedOwner::read(&lines.join("\n"), name)?,
        })
    }

    /// #12394 item 5: the two versions of one struct field's initializer,
    /// each read as a scalar owner over the same integer parameters, so a
    /// pinned value for `field` that neither version computes for `call` is
    /// provably unpinned. `field_ty` is the field's declared integer type; the
    /// parameters must have the same range, since the subset checks arithmetic
    /// in one type. The initializer is the text after `field:` on the changed
    /// line (`before` for the old version); anything outside the closed subset
    /// answers `None` and keeps today's reading.
    #[cfg(test)]
    pub(super) fn read_field(
        definition: &str,
        name: &str,
        changed_line: usize,
        before: &str,
        field: &str,
        field_ty: &str,
    ) -> Option<Self> {
        Self::read_field_over(
            definition,
            definition,
            name,
            changed_line,
            before,
            field,
            field_ty,
        )
    }

    /// [`Self::read_field`] where the old version's earlier statements come
    /// from `old_definition`, the owner with every changed line up to the
    /// field line restored to its old text (#19190; nothing after that line
    /// is read). Taking them from the new `definition` mixes
    /// versions when the diff also changes a `let` above the field: the old
    /// field line would read through the new binding. The two definitions
    /// must have the same line count, so `changed_line` names one line in both.
    pub(super) fn read_field_over(
        definition: &str,
        old_definition: &str,
        name: &str,
        changed_line: usize,
        before: &str,
        field: &str,
        field_ty: &str,
    ) -> Option<Self> {
        if before.trim().is_empty()
            || before.contains('\n')
            || definition.lines().count() != old_definition.lines().count()
        {
            return None;
        }
        Self::read_field_pair(
            definition,
            old_definition,
            name,
            changed_line,
            (before, false),
            field,
            field_ty,
        )
    }

    /// [`Self::read_field_over`] for an `old_definition` rebuilt from the
    /// diff (#19190). The old field line is the rebuilt owner's own line at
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
        })
    }

    /// #19190: whether the new version of the changed field line reads in the
    /// closed subset, the half of [`Self::read_field_over`] that needs no old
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
    pub(super) fn read_tuple(
        definition: &str,
        name: &str,
        changed_line: usize,
        before: &str,
        tuple: &TupleOwner<'_>,
    ) -> Option<Self> {
        if before.trim().is_empty() || before.contains('\n') {
            return None;
        }
        let mut lines: Vec<&str> = definition.lines().collect();
        *lines.get_mut(changed_line)? = before.trim_end();
        Some(Self {
            after: ClosedOwner::read(&lower_tuple_owner(definition, name, tuple)?, name)?,
            before: ClosedOwner::read(&lower_tuple_owner(&lines.join("\n"), name, tuple)?, name)?,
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
        let Some(arguments) = call_arguments(call, name) else {
            return false;
        };
        matches!(
            (self.after.run(&arguments), self.before.run(&arguments)),
            (Some(after), Some(before)) if after == before
        )
    }

    /// The owner as it stands, standing in for both versions when there is no
    /// diff (the repo-wide audit, #12394 item 3): a literal the current owner
    /// provably does not return is unpinned.
    pub(super) fn current(definition: &str, name: &str) -> Option<Self> {
        let owner = ClosedOwner::read_current(definition, name)?;
        Some(Self {
            before: owner.clone(),
            after: owner,
        })
    }

    /// #14387: whether an exact pin of `expected` on `call` provably tells the
    /// two versions apart: both run on the call's literal arguments, they
    /// reach the same exit with different values, and `expected` is one, so the pin
    /// passes on one version and fails on the other. `false` is "no
    /// evidence": an argument or the pinned value outside the subset, an
    /// unevaluated `Err(..)` payload, or versions that agree.
    pub(super) fn pin_discriminates(&self, name: &str, call: &str, expected: &str) -> bool {
        let Some(arguments) = call_arguments(call, name) else {
            return false;
        };
        let (Some((after_exit, after)), Some((before_exit, before)), Some(pinned)) = (
            self.after.run_with_exit(&arguments),
            self.before.run_with_exit(&arguments),
            literal_outcome(expected),
        ) else {
            return false;
        };
        // An `Err(..)` payload is not evaluated, so two `Err` exits may still
        // differ, and an `Err` pin cannot be matched to either one.
        if [after, before, pinned].contains(&Outcome::Err) {
            return false;
        }
        after_exit == before_exit && after != before && (pinned == after || pinned == before)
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
    /// `call`. `false` is "no evidence", or a version agrees with the pin.
    pub(super) fn provably_unpinned(&self, name: &str, call: &str, expected: &str) -> bool {
        self.after.provably_differs(name, call, expected)
            && self.before.provably_differs(name, call, expected)
    }

    /// See [`shorthand_siblings_match`]: the old owner's other literal fields
    /// are shorthand parameters pinned to the call's arguments.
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
            prefix_lets_all_run(old_definition, name, changed_line, field_ty, &arguments)
                && shorthand_siblings_match(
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
                || prefix_let_fails(old_definition, name, changed_line, field_ty, &arguments))
            && self.after.provably_differs(name, call, expected)
    }
}

/// #19190 review round 8: whether the struct literal around `changed_line` in
/// `old_definition` holds, besides that line, only shorthand fields (`major,`)
/// naming a parameter of `parameters`, and every sibling the test pins is one
/// of them pinned to the call's argument for that parameter. Anything else
/// (a computed sibling, an unknown or non-literal pin, a missing field) is
/// no proof.
///
/// Review round 9: the old owner's prefix may differ from the new one only in
/// its `let` lines (every other line, signature and literal opener included,
/// is the new line at the same index, so the old literal is the one the test
/// observes), and no old `let` may bind a sibling's name (a shorthand
/// `major,` then reads the binding, not the parameter).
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
    // The literal opens on the first line after the `let`s.
    let Some(opener) = (open_line + 1..changed_line).find(|at| {
        let text = lines[*at].trim();
        !text.is_empty() && !text.starts_with("let ")
    }) else {
        return false;
    };
    if !lines[opener].trim_end().ends_with('{') {
        return false;
    }
    // Review round 10: the literal checked must be the one holding the
    // field: the changed line lies between the opener and its closing line,
    // with no other brace, so a statement literal before the returned one
    // (`touch(Pair {` .. `});`) is not mistaken for it. With every non-`let`
    // prefix line equal to the new owner's and no line after the field
    // changed, that literal is the new owner's returned one.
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
/// in `definition` reads in the closed subset (as the field type, with the
/// earlier `let`s substituted) and evaluates to nothing for `arguments`: the
/// owner then panics (overflow, division by zero) before the field is built.
/// A `let` outside the subset makes no claim here.
fn prefix_let_fails(
    definition: &str,
    name: &str,
    changed_line: usize,
    field_ty: &str,
    arguments: &[i128],
) -> bool {
    prefix_let_runs(definition, name, changed_line, field_ty, arguments)
        .is_some_and(|runs| runs.contains(&Some(false)))
}

/// #19190 review round 11: whether every straight-line `let` above
/// `changed_line` provably runs for `arguments`: it reads in the closed
/// subset and evaluates. A `let` outside the subset (`major.checked_sub(5)
/// .unwrap()`, `check(major)?`) could panic or return early, so it is no
/// proof; nor is a literal-only `let` other than one small integer, which
/// Rust types as `i32` rather than the field's type.
fn prefix_lets_all_run(
    definition: &str,
    name: &str,
    changed_line: usize,
    field_ty: &str,
    arguments: &[i128],
) -> bool {
    prefix_let_runs(definition, name, changed_line, field_ty, arguments)
        .is_some_and(|runs| runs.iter().all(|run| *run == Some(true)))
}

/// For each straight-line `let` above `changed_line` (up to the first other
/// statement), `Some(runs)` when it reads in the closed subset and
/// `None` when it does not; `None` overall when the owner is not read.
fn prefix_let_runs(
    definition: &str,
    name: &str,
    changed_line: usize,
    field_ty: &str,
    arguments: &[i128],
) -> Option<Vec<Option<bool>>> {
    let masked = crate::analysis::extract::mask_comments_and_strings(definition);
    let item = masked.find(&format!("fn {name}"))?;
    let signature_end = masked[item..].find(')').map(|at| at + item)?;
    let lines: Vec<&str> = masked.lines().collect();
    let signature_line = masked[..item].matches('\n').count();
    let open_line = (signature_line..lines.len()).find(|at| lines[*at].contains('{'))?;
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
        let literal_only = !expr.chars().any(|c| c.is_ascii_alphabetic() || c == '_');
        let small_literal = expr
            .parse::<i128>()
            .is_ok_and(|value| (0..=i128::from(i32::MAX)).contains(&value));
        let expr = substitute(expr, &bindings);
        let source = format!(
            "{} ) -> {field_ty} {{ {expr} }}",
            masked[item..signature_end].trim_end()
        );
        let run = ClosedOwner::read(&source, name).map(|owner| owner.run(arguments).is_some());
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
    let owner = ClosedOwner::read(&source, name)?;
    (owner.range == range && owner.guards.is_empty() && matches!(owner.tail, Ret::Plain(_)))
        .then_some(owner)
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// `text` with each identifier a binding names replaced, once and in one pass,
/// by that binding's parenthesized expression.
fn substitute(text: &str, bindings: &[(String, String)]) -> String {
    let mut out = String::new();
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at].is_ascii_alphabetic() || bytes[at] == b'_' {
            let start = at;
            while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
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
        let before_ok =
            start == 0 || !(bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_');
        let rest = line[end..].trim_start();
        if before_ok && rest.starts_with(':') && !rest.starts_with("::") {
            if found.is_some() {
                return None;
            }
            found = Some(&rest[1..]);
        }
    }
    let rest = found?;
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

/// `name(17, 5)` (optionally with a trailing comma and line breaks) as
/// integer arguments. Anything else, a method receiver, a path, a name or an
/// expression argument included, is not read.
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
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// `text` with each `word` followed by `suffix` (and not part of a longer
/// path or identifier) replaced by `replacement`.
fn replace_word(text: &str, word: &str, suffix: &str, replacement: &str) -> String {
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

/// The call `Money(0).add(Money(1))` or `plus(Money(0), Money(1))` of owner
/// `name` as the scalar call `name(0, 1)`, when every operand is a literal
/// `type_name(<literal>)`.
pub(super) fn lower_tuple_call(call: &str, name: &str, type_name: &str) -> Option<String> {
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
mod tests;
