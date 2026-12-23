//! #20124: a whole-tail float literal change. When the changed tail is the
//! owner's only exit and is one float literal in both versions, every call
//! returns the old literal before the diff and the new one after it. An exact
//! pin of a float equal to neither fails on both versions, so it cannot
//! notice the change.

use super::super::super::rust_index::FunctionSummary;
use crate::domain::{Probe, ProbeFamily};

/// The two returned floats, read at the owner's declared width.
#[derive(Clone, Debug)]
pub(super) struct FloatTailChange {
    before: f64,
    after: f64,
    width: Width,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Width {
    F32,
    F64,
}

impl FloatTailChange {
    /// `None` unless the probe is a changed return value whose old and new
    /// text are each one float literal (optionally `return <lit>;`), the
    /// owner is declared `-> f64` or `-> f32`, and the diff changes no other
    /// line of the owner, so the old tail is the old owner's only exit too.
    pub(super) fn read(
        probe: &Probe,
        owner: &FunctionSummary,
        declared_return: Option<&str>,
        owner_file_changed_lines: Option<&[usize]>,
    ) -> Option<Self> {
        if probe.family != ProbeFamily::ReturnValue {
            return None;
        }
        let width = match declared_return? {
            "f64" => Width::F64,
            "f32" => Width::F32,
            _ => return None,
        };
        let owner_lines = owner.start_line..=owner.end_line.saturating_add(1);
        let sole_change = owner_file_changed_lines?
            .iter()
            .filter(|line| owner_lines.contains(*line))
            .all(|line| *line == probe.location.line);
        if !sole_change {
            return None;
        }
        let before = float_literal_value(exit_text(probe.before.as_deref()?), width)?;
        let after = float_literal_value(exit_text(&probe.expression), width)?;
        Some(Self {
            before,
            after,
            width,
        })
    }

    /// #20124 review: the owner file's changed lines collapse a removed
    /// line onto the new line beside it, so they cannot show that the old
    /// tail was the old owner's only exit (a removed `return 7.25;` before
    /// it). Keep the reading only when the diff's strict sole change of the
    /// owner, `sole_change`, is this line and its old text spells `before`.
    pub(super) fn holds_for_sole_change(&self, sole_change: Option<&str>) -> bool {
        sole_change
            .is_some_and(|old| float_literal_value(exit_text(old), self.width) == Some(self.before))
    }

    /// Whether an exact pin of `expected` cannot tell the versions apart:
    /// `expected` is one float literal whose value is neither returned
    /// float. Any other spelling keeps the reading (no evidence).
    pub(super) fn pin_cannot_notice(&self, expected: &str) -> bool {
        float_literal_value(expected.trim(), self.width)
            .is_some_and(|pinned| pinned != self.before && pinned != self.after)
    }
}

/// #20124: a changed match arm whose result is one float literal in both
/// versions, in a match that is the owner's returned tail. A call that takes
/// the arm returns the old literal before the diff and the new one after it;
/// a call that takes another arm returns the same value in both versions. An
/// exact pin of the bare owner call against a float equal to neither literal
/// therefore cannot tell the versions apart, whichever arm the call takes.
#[derive(Clone, Debug)]
pub(in crate::analysis) struct ArmFloatChange {
    owner: String,
    tail: FloatTailChange,
}

impl ArmFloatChange {
    /// `None` unless every condition holds: the probe is a changed match
    /// arm on the owner's only changed line (`old_line` is that line's old
    /// text); the owner is declared `-> f64` or `-> f32`, writes no `return`
    /// and no `?`, and its body's tail is a `match` with exactly one arm on
    /// the changed line; that arm keeps its pattern and guard text and its
    /// result is one float literal on that line in both versions. The body
    /// holds no statement, and the match (scrutinee, patterns, guards and
    /// every arm's result) only literals, paths and negated literals: no
    /// call, method, macro or operator that could reach the owner again and
    /// carry the changed arm's value out through another arm (#20124
    /// review: `T::Next => rate(T::Base) + 1.0`).
    #[cfg(feature = "lang-rust")]
    pub(in crate::analysis) fn read(
        probe: &Probe,
        owner: &FunctionSummary,
        old_line: &str,
    ) -> Option<Self> {
        use ra_ap_syntax::{
            AstNode,
            ast::{self, HasName},
        };
        if probe.family != ProbeFamily::MatchArm || probe.owner.as_ref() != Some(&owner.id) {
            return None;
        }
        let parse = crate::analysis::syntax::parse_clean_source_file(&owner.body)?;
        let tree = parse.tree();
        let mut items = tree.syntax().children().filter_map(ast::Item::cast);
        let Some(ast::Item::Fn(function)) = items.next() else {
            return None;
        };
        if items.next().is_some() || function.name()?.text() != owner.name {
            return None;
        }
        let width = match function
            .ret_type()?
            .ty()?
            .syntax()
            .text()
            .to_string()
            .as_str()
        {
            "f64" => Width::F64,
            "f32" => Width::F32,
            _ => return None,
        };
        let body = function.body()?;
        if body.syntax().descendants().any(|node| {
            ast::ReturnExpr::can_cast(node.kind()) || ast::TryExpr::can_cast(node.kind())
        }) {
            return None;
        }
        // A macro's body is opaque tokens: one that spells `return` or `?`
        // may leave the owner early.
        let masked = crate::analysis::extract::mask_comments_and_strings(&owner.body);
        if masked.contains('?') || super::super::reveal::contains_as_whole_word(&masked, "return") {
            return None;
        }
        if body.stmt_list()?.statements().next().is_some() {
            return None;
        }
        let ast::Expr::MatchExpr(matched) = body.tail_expr()? else {
            return None;
        };
        let closed = matched
            .syntax()
            .descendants()
            .filter_map(ast::Expr::cast)
            .all(|expr| match expr {
                ast::Expr::MatchExpr(_)
                | ast::Expr::Literal(_)
                | ast::Expr::PathExpr(_)
                | ast::Expr::ParenExpr(_) => true,
                ast::Expr::PrefixExpr(prefix) => {
                    prefix.op_kind() == Some(ast::UnaryOp::Neg)
                        && matches!(prefix.expr(), Some(ast::Expr::Literal(_)))
                }
                _ => false,
            });
        if !closed {
            return None;
        }
        let line_at = |offset: ra_ap_syntax::TextSize| {
            owner.start_line
                + owner.body[..usize::from(offset)]
                    .bytes()
                    .filter(|b| *b == b'\n')
                    .count()
        };
        let line = probe.location.line;
        // Exactly one arm of any match in the owner starts on the changed
        // line, and no match header sits there.
        let mut on_line = body
            .syntax()
            .descendants()
            .filter_map(ast::MatchArm::cast)
            .filter(|arm| line_at(arm.syntax().text_range().start()) == line);
        let arm = on_line.next()?;
        if on_line.next().is_some()
            || body
                .syntax()
                .descendants()
                .filter_map(ast::MatchExpr::cast)
                .any(|header| line_at(header.syntax().text_range().start()) == line)
        {
            return None;
        }
        let arms = matched.match_arm_list()?;
        if arm.syntax().parent()? != *arms.syntax() {
            return None;
        }
        let result = arm.expr()?;
        if line_at(result.syntax().text_range().end()) != line {
            return None;
        }
        let new_line = owner
            .body
            .lines()
            .nth(line.checked_sub(owner.start_line)?)?;
        let (new_pattern, new_result) = arm_halves(new_line)?;
        let (old_pattern, old_result) = arm_halves(old_line)?;
        if new_pattern != old_pattern || new_result != result.syntax().text().to_string() {
            return None;
        }
        Some(Self {
            owner: owner.name.clone(),
            tail: FloatTailChange {
                before: float_literal_value(old_result, width)?,
                after: float_literal_value(new_result, width)?,
                width,
            },
        })
    }

    #[cfg(not(feature = "lang-rust"))]
    pub(in crate::analysis) fn read(
        _probe: &Probe,
        _owner: &FunctionSummary,
        _old_line: &str,
    ) -> Option<Self> {
        None
    }

    /// Whether `assertion_text` is exactly `assert_eq!(a, b)` (or
    /// `debug_assert_eq!`, with optional message arguments) where one
    /// operand is a bare call of the owner (`owner(..)`, `path::owner(..)`
    /// or `receiver.owner(..)`) and the other is one float literal equal to
    /// neither arm literal. Any other shape keeps the reading.
    pub(in crate::analysis) fn pin_cannot_notice(&self, assertion_text: &str) -> bool {
        let text = assertion_text.trim();
        let text = text.strip_suffix(';').unwrap_or(text).trim_end();
        let Some(rest) = text
            .strip_prefix("assert_eq!")
            .or_else(|| text.strip_prefix("debug_assert_eq!"))
        else {
            return false;
        };
        let Some(inner) = rest
            .trim_start()
            .strip_prefix('(')
            .and_then(|inner| inner.strip_suffix(')'))
        else {
            return false;
        };
        let Some(arguments) = super::super::reveal::split_top_level_arguments(inner) else {
            return false;
        };
        let [left, right, ..] = arguments.as_slice() else {
            return false;
        };
        let pins = |call: &str, expected: &str| {
            self.is_owner_call(call) && self.tail.pin_cannot_notice(expected)
        };
        pins(left, right) || pins(right, left)
    }

    /// A bare call `owner(..)`: a path or receiver may name another
    /// function of the same name (#20124 review: `dbl::rate(..)`,
    /// `wrapper.rate(..)`). The caller also refuses a test that shadows or
    /// imports the owner's name.
    fn is_owner_call(&self, operand: &str) -> bool {
        let Some(open) = operand.find('(') else {
            return false;
        };
        operand[..open].trim_end() == self.owner
            && super::super::reveal::matching_parenthesis(operand, open) == Some(operand.len() - 1)
    }
}

/// #20124 review: an attribute macro may rewrite the owner's body or
/// result (`#[scale::double]` on the owner, its `impl` block or an enclosing
/// inline module), so its text no longer is what a call returns. Whether
/// every attribute in `text` (an owner file's source, or a line the diff
/// removes from it) is one that rewrites no function body. A proc-macro
/// attribute on a non-inline `mod m;` or a crate-level custom inner
/// attribute is unstable, so the owner file holds every attribute that can
/// reach the owner.
pub(in crate::analysis) fn attributes_inert(text: &str) -> bool {
    const INERT: [&str; 19] = [
        "inline",
        "must_use",
        "doc",
        "allow",
        "warn",
        "deny",
        "forbid",
        "expect",
        "cold",
        "track_caller",
        "derive",
        "test",
        "cfg",
        "should_panic",
        "ignore",
        "repr",
        "non_exhaustive",
        "deprecated",
        "automatically_derived",
    ];
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let mut rest = masked.as_str();
    while let Some(at) = rest.find('#') {
        let after = rest[at + 1..].trim_start();
        let after = after.strip_prefix('!').map_or(after, str::trim_start);
        rest = &rest[at + 1..];
        let Some(inner) = after.strip_prefix('[') else {
            continue;
        };
        let inner = inner.trim_start();
        let name_end = inner
            .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
            .unwrap_or(inner.len());
        let follows = inner[name_end..].trim_start();
        let path = follows.starts_with("::");
        if path || !INERT.contains(&&inner[..name_end]) {
            return false;
        }
    }
    true
}

/// The pattern (with any guard) and result text of a one-line arm
/// `PATTERN => RESULT,`.
fn arm_halves(line: &str) -> Option<(&str, &str)> {
    let arrow = super::super::reveal::find_fat_arrow(line)?;
    let result = line[arrow + 2..].trim();
    let result = result.strip_suffix(',').unwrap_or(result).trim_end();
    Some((line[..arrow].trim(), result))
}

/// The value text of a changed exit: the tail itself, or `return <lit>;`.
fn exit_text(line: &str) -> &str {
    let line = line.trim();
    let line = line.strip_suffix(';').unwrap_or(line).trim_end();
    line.strip_prefix("return ").map_or(line, str::trim_start)
}

/// The value of `text` when it is exactly one (optionally negated) float
/// literal: digits with a fraction, an exponent or an `f32`/`f64` suffix,
/// with `_` separators. Read at the literal's suffix width, else at `width`,
/// the type an unsuffixed literal takes in a `-> f32`/`-> f64` owner and in a
/// pin compared with it. `None` for anything else, including an integer
/// literal and a suffix that disagrees with `width`.
fn float_literal_value(text: &str, width: Width) -> Option<f64> {
    let (negative, body) = match text.strip_prefix('-') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, text),
    };
    let (body, suffix) = if let Some(rest) = body.strip_suffix("f32") {
        (rest, Some(Width::F32))
    } else if let Some(rest) = body.strip_suffix("f64") {
        (rest, Some(Width::F64))
    } else {
        (body, None)
    };
    if suffix.is_some_and(|suffix| suffix != width) {
        return None;
    }
    let body = body.strip_suffix('_').unwrap_or(body);
    let digits: String = body.chars().filter(|ch| *ch != '_').collect();
    if !float_shape(&digits, suffix.is_some()) {
        return None;
    }
    let value = match width {
        Width::F64 => digits.parse::<f64>().ok()?,
        Width::F32 => f64::from(digits.parse::<f32>().ok()?),
    };
    if !value.is_finite() {
        return None;
    }
    Some(if negative { -value } else { value })
}

/// `D+ ( . D+ )? ( [eE] [+-]? D+ )?` with a fraction or an exponent, or with
/// neither when a type suffix makes it a float (`100f64`).
fn float_shape(text: &str, suffixed: bool) -> bool {
    let bytes = text.as_bytes();
    let digits_from = |mut at: usize| {
        let start = at;
        while bytes.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        (at > start).then_some(at)
    };
    let Some(mut at) = digits_from(0) else {
        return false;
    };
    let mut fraction = false;
    if bytes.get(at) == Some(&b'.') {
        let Some(end) = digits_from(at + 1) else {
            return false;
        };
        at = end;
        fraction = true;
    }
    let mut exponent = false;
    if matches!(bytes.get(at), Some(b'e' | b'E')) {
        at += 1;
        if matches!(bytes.get(at), Some(b'+' | b'-')) {
            at += 1;
        }
        let Some(end) = digits_from(at) else {
            return false;
        };
        at = end;
        exponent = true;
    }
    at == bytes.len() && (fraction || exponent || suffixed)
}

#[cfg(test)]
mod tests {
    use super::{ArmFloatChange, FloatTailChange, Width, exit_text, float_literal_value};

    #[test]
    fn reads_float_literal_spellings_by_value() {
        let at64 = |text| float_literal_value(text, Width::F64);
        assert_eq!(at64("100.5"), Some(100.5));
        assert_eq!(at64("100.50"), Some(100.5));
        assert_eq!(at64("1_00.5_f64"), Some(100.5));
        assert_eq!(at64("1.005e2"), Some(100.5));
        assert_eq!(at64("100f64"), Some(100.0));
        assert_eq!(at64("-7.25"), Some(-7.25));
        assert_eq!(at64("100"), None);
        assert_eq!(at64("100.5f32"), None);
        assert_eq!(at64("x.5"), None);
        assert_eq!(at64("1.5 + 1.0"), None);
        assert_eq!(at64("100."), None);
        assert_eq!(at64("1e999"), None);
        let at32 = |text| float_literal_value(text, Width::F32);
        assert_eq!(at32("100.1"), Some(f64::from(100.1_f32)));
        assert_eq!(at32("100.1f32"), at32("100.1"));
        assert_eq!(at32("100.1f64"), None);
    }

    #[test]
    fn reads_the_exit_value_text() {
        assert_eq!(exit_text("    100.5"), "100.5");
        assert_eq!(exit_text("    return 100.5;"), "100.5");
        assert_eq!(exit_text("return -7.0 ;"), "-7.0");
    }

    #[test]
    fn an_arm_pin_is_blind_only_for_a_bare_owner_call_against_neither_float() {
        let change = ArmFloatChange {
            owner: "rate".to_string(),
            tail: FloatTailChange {
                before: 100.0,
                after: 100.5,
                width: Width::F64,
            },
        };
        for blind in [
            "assert_eq!(rate(0), 7.25);",
            "assert_eq!(7.25, rate(0))",
            "debug_assert_eq!(rate(0), 7.25);",
            "assert_eq!(rate(0), 7.25, \"rate {}\", 1);",
        ] {
            assert!(change.pin_cannot_notice(blind), "{blind}");
        }
        for kept in [
            // A pin of either version's value notices the change.
            "assert_eq!(rate(0), 100.5);",
            "assert_eq!(rate(0), 100.0);",
            "assert_eq!(rate(0), 1.005e2);",
            // The owner's result is transformed, or another function is called.
            "assert_eq!(rate(0) * 2.0, 7.25);",
            "assert_eq!(scale(rate(0)), 7.25);",
            "assert_eq!(other_rate(0), 7.25);",
            "assert_eq!(x * y.rate(0), 7.25);",
            // A path or receiver may name another function of that name.
            "assert_eq!(dbl::rate(0), 7.25);",
            "assert_eq!(table.rate(0), 7.25);",
            // Not an equality pin, or not a float literal.
            "assert_ne!(rate(0), 7.25);",
            "assert!(rate(0) > 7.25);",
            "assert_eq!(rate(0), EXPECTED);",
            "assert_eq!(rate(0), 7);",
        ] {
            assert!(!change.pin_cannot_notice(kept), "{kept}");
        }
    }

    #[test]
    fn reads_only_attributes_that_rewrite_no_body_as_inert() {
        use super::attributes_inert;
        assert!(attributes_inert(
            "#[inline]\n#[must_use = \"x\"]\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {}\n}\n#![allow(dead_code)]\n#[derive(Clone)]\nstruct S;"
        ));
        // A comment or string that spells an attribute is not one.
        assert!(attributes_inert(
            "// #[scale::double]\nlet s = \"#[double]\";"
        ));
        for rewriting in [
            "#[scale::double]\npub mod m {}",
            "#[double]\nfn rate() -> f64 { 1.0 }",
            "#[cfg_attr(test, double)]\nfn rate() -> f64 { 1.0 }",
            "#[ inline ] #[tokio::main]",
            "# [double]",
            "#![double]",
            "#[allow(unused)] #[double]",
        ] {
            assert!(!attributes_inert(rewriting), "{rewriting}");
        }
    }
}
