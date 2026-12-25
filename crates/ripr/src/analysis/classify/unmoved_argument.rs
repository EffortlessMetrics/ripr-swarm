//! #20444: a cleaning method added to (or dropped from) an argument the test
//! never passes in need of cleaning.
//!
//! `inner(s)` to `inner(s.trim())` changes nothing for `slug("a b")`: the
//! literal is what `trim` gives back. An assertion that reads the owner only
//! through calls like this one holds on both versions, so it does not notice
//! the change. A call whose literal the method alters keeps its credit, and so
//! does every argument ripr cannot read.

use super::context::ProbeContext;
use super::owner_value_sink::{macro_arguments, parse_expression};
use super::reveal::contains_as_whole_word;
use super::sealed_assertion::initializer;
use crate::analysis::extract::{assertion_oracle_text, mask_comments_and_strings};
use crate::analysis::rust_index::TestSummary;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::ast::{self, HasArgList, HasName};
use ra_ap_syntax::{AstNode, SyntaxNode};

/// Std methods that give a value back unchanged when it is already clean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cleaning {
    Trim,
    TrimStart,
    TrimEnd,
    Lowercase,
    Uppercase,
    AsciiLowercase,
    AsciiUppercase,
    Abs,
}

const CLEANINGS: [(&str, Cleaning); 8] = [
    (".trim()", Cleaning::Trim),
    (".trim_start()", Cleaning::TrimStart),
    (".trim_end()", Cleaning::TrimEnd),
    (".to_lowercase()", Cleaning::Lowercase),
    (".to_uppercase()", Cleaning::Uppercase),
    (".to_ascii_lowercase()", Cleaning::AsciiLowercase),
    (".to_ascii_uppercase()", Cleaning::AsciiUppercase),
    (".abs()", Cleaning::Abs),
];

/// The owner's one change: `cleaning` on its parameter at `position`.
pub(in crate::analysis) struct CleanedArgument {
    owner: String,
    has_receiver: bool,
    position: usize,
    cleaning: Cleaning,
}

/// How many bindings, references and conversions lead from an argument to its
/// literal. `let input = &input;` would otherwise be followed for ever.
const DEPTH: usize = 8;

impl CleanedArgument {
    pub(in crate::analysis) fn of(context: &ProbeContext<'_>) -> Option<Self> {
        let (old, owner) = context.owner_sole_change.as_deref().zip(context.owner_fn)?;
        let at = context.probe.location.line.checked_sub(owner.start_line)?;
        let new = owner.body.lines().nth(at)?;
        // A clean argument may still reach the changed line as another one.
        if calls_itself(&owner.body) {
            return None;
        }
        let (has_receiver, position, cleaning) = cleaned_parameter(&owner.body, old, new)?;
        Some(Self {
            owner: owner.name.trim_start_matches("r#").to_string(),
            has_receiver,
            position,
            cleaning,
        })
    }

    /// Whether every call of the owner behind `assertion` passes a literal the
    /// method gives back unchanged.
    pub(in crate::analysis) fn leaves(&self, test: &TestSummary, assertion: &str) -> bool {
        self.leaves_operands(&test.body, assertion).unwrap_or(false)
    }

    fn leaves_operands(&self, body: &str, assertion: &str) -> Option<bool> {
        let ast::Expr::MacroExpr(call) =
            parse_expression(assertion_oracle_text(assertion)?.trim())?
        else {
            return None;
        };
        let parse = parse_clean_source_file_memoized(body)?;
        let body = parse.tree().syntax().clone();
        let mut calls = 0;
        for operand in macro_arguments(&call.macro_call()?)? {
            let mut value = parse_expression(&operand)?;
            if let Some(bound) = local(&value).and_then(|name| initializer(&body, &name)) {
                value = bound;
            }
            let found = self.clean_calls(&body, &value)?;
            // Any other mention (a name in a macro or a closure) is unread.
            if words(&value.syntax().text().to_string(), &self.owner) != found {
                return None;
            }
            // Another local may hold a call this reading does not follow.
            if found == 0 && !super::sealed_assertion::is_sealed(&body, &value, 0) {
                return None;
            }
            calls += found;
        }
        // An earlier call may have left something in the receiver.
        if self.has_receiver && words(&body.text().to_string(), &self.owner) != calls {
            return None;
        }
        Some(calls > 0)
    }

    /// How many calls of the owner `value` holds, when each passes a clean
    /// literal and nothing else in `value` can reach the change.
    fn clean_calls(&self, body: &SyntaxNode, value: &ast::Expr) -> Option<usize> {
        let mut calls = 0;
        for node in value.syntax().descendants() {
            if ast::MacroCall::can_cast(node.kind()) || ast::ClosureExpr::can_cast(node.kind()) {
                return None;
            }
            let arguments = if let Some(call) = ast::CallExpr::cast(node.clone()) {
                let ast::Expr::PathExpr(callee) = call.expr()? else {
                    return None;
                };
                if matches!(
                    callee.syntax().text().to_string().as_str(),
                    "Some" | "Ok" | "Err" | "String::from"
                ) {
                    continue;
                }
                let name = callee.path()?.segment()?.name_ref()?;
                if self.has_receiver || name.text().trim_start_matches("r#") != self.owner {
                    return None;
                }
                call.arg_list()?
            } else if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
                if call.name_ref()?.text().trim_start_matches("r#") != self.owner {
                    continue;
                }
                if !self.has_receiver {
                    return None;
                }
                call.arg_list()?
            } else {
                let called = node
                    .parent()
                    .and_then(ast::CallExpr::cast)
                    .and_then(|call| call.expr())
                    .is_some_and(|callee| callee.syntax() == &node);
                // A receiver of the owner may be anything the call before the
                // change could also be made on.
                let owner_receiver = node
                    .parent()
                    .and_then(ast::MethodCallExpr::cast)
                    .and_then(|call| call.name_ref())
                    .is_some_and(|name| name.text().trim_start_matches("r#") == self.owner);
                match ast::PathExpr::cast(node) {
                    Some(path) if !called && !owner_receiver => {
                        let read = ast::Expr::PathExpr(path);
                        if !super::sealed_assertion::is_sealed(body, &read, 0) {
                            return None;
                        }
                    }
                    _ => {}
                }
                continue;
            };
            let argument = arguments.args().nth(self.position)?;
            if !self.is_clean(body, &argument, DEPTH) {
                return None;
            }
            calls += 1;
        }
        Some(calls)
    }

    fn is_clean(&self, body: &SyntaxNode, argument: &ast::Expr, depth: usize) -> bool {
        let Some(depth) = depth.checked_sub(1) else {
            return false;
        };
        match argument {
            ast::Expr::ParenExpr(inner) => inner
                .expr()
                .is_some_and(|inner| self.is_clean(body, &inner, depth)),
            ast::Expr::RefExpr(inner) if inner.mut_token().is_none() => inner
                .expr()
                .is_some_and(|inner| self.is_clean(body, &inner, depth)),
            ast::Expr::PathExpr(_) => local(argument)
                .and_then(|name| initializer(body, &name))
                .is_some_and(|value| {
                    !matches!(value, ast::Expr::PathExpr(_)) && self.is_clean(body, &value, depth)
                }),
            ast::Expr::MethodCallExpr(call) => {
                call.name_ref()
                    .is_some_and(|name| matches!(name.text(), "to_string" | "to_owned" | "into"))
                    && call
                        .arg_list()
                        .is_some_and(|list| list.args().next().is_none())
                    && call
                        .receiver()
                        .is_some_and(|receiver| self.is_clean(body, &receiver, depth))
            }
            ast::Expr::CallExpr(call) => {
                call.expr()
                    .is_some_and(|callee| callee.syntax().text() == "String::from")
                    && call
                        .arg_list()
                        .and_then(|list| list.args().next())
                        .is_some_and(|inner| self.is_clean(body, &inner, depth))
            }
            ast::Expr::Literal(literal) => match literal.kind() {
                ast::LiteralKind::String(text) => text
                    .value()
                    .is_ok_and(|text| gives_back(self.cleaning, &text)),
                ast::LiteralKind::IntNumber(_) => self.cleaning == Cleaning::Abs,
                _ => false,
            },
            _ => false,
        }
    }
}

fn gives_back(cleaning: Cleaning, text: &str) -> bool {
    match cleaning {
        Cleaning::Trim => text.trim() == text,
        Cleaning::TrimStart => text.trim_start() == text,
        Cleaning::TrimEnd => text.trim_end() == text,
        Cleaning::Lowercase => text.to_lowercase() == text,
        Cleaning::Uppercase => text.to_uppercase() == text,
        Cleaning::AsciiLowercase => text.to_ascii_lowercase() == text,
        Cleaning::AsciiUppercase => text.to_ascii_uppercase() == text,
        Cleaning::Abs => false,
    }
}

/// Whether the owner takes `self`, and the call position of the parameter one
/// side cleans and the other does not, when the two lines differ in nothing
/// else.
fn cleaned_parameter(body: &str, old: &str, new: &str) -> Option<(bool, usize, Cleaning)> {
    CLEANINGS.iter().find_map(|(text, cleaning)| {
        [(old, new), (new, old)]
            .into_iter()
            .find_map(|(plain, cleaned)| {
                let receiver = dropped_receiver(plain.trim(), cleaned.trim(), text)?;
                let (has_receiver, position) = parameter_position(body, &receiver, *cleaning)?;
                Some((has_receiver, position, *cleaning))
            })
    })
}

/// `s` when `cleaned` is `plain` with `s` written `s.trim()` or `&s.trim()`
/// once.
fn dropped_receiver(plain: &str, cleaned: &str, method: &str) -> Option<String> {
    let masked = mask_comments_and_strings(cleaned);
    masked.match_indices(method).find_map(|(at, _)| {
        let (before, after) = (cleaned.get(..at)?, cleaned.get(at + method.len()..)?);
        let start = before
            .char_indices()
            .rev()
            .take_while(|(_, ch)| ch.is_alphanumeric() || matches!(ch, '_' | '.' | '(' | ')'))
            .last()
            .map_or(at, |(start, _)| start);
        // The receiver starts after the `(` of the call it is handed to.
        let start = (start..at)
            .filter(|from| before.is_char_boundary(*from))
            .find(|from| receiver_name(&before[*from..]).is_some())
            // `x.s.trim()` cleans a field, not a parameter.
            .filter(|from| !before[..*from].ends_with('.'))?;
        let head = before[..start]
            .strip_suffix('&')
            .unwrap_or(&before[..start]);
        [&before[..start], head]
            .iter()
            .any(|head| format!("{head}{}{after}", &before[start..]) == plain)
            .then(|| receiver_name(&before[start..]))
            .flatten()
    })
}

/// `s` in `s`, `s.as_ref()` or `s.as_str()`.
fn receiver_name(text: &str) -> Option<String> {
    let name = text
        .strip_suffix(".as_ref()")
        .or_else(|| text.strip_suffix(".as_str()"))
        .unwrap_or(text);
    let mut letters = name.chars();
    letters
        .next()
        .is_some_and(|first| first.is_lowercase() || first == '_')
        .then_some(())?;
    letters
        .all(|ch| ch.is_alphanumeric() || ch == '_')
        .then(|| name.to_string())
}

/// Whether the function in `body` holds a call of its own name.
fn calls_itself(body: &str) -> bool {
    let read = || {
        let parse = parse_clean_source_file_memoized(body)?;
        let function = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        let own = function.name()?;
        let is_own = |name: ast::NameRef| {
            name.text().trim_start_matches("r#") == own.text().trim_start_matches("r#")
        };
        Some(function.syntax().descendants().any(|node| {
            if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
                return call.name_ref().is_some_and(is_own);
            }
            ast::CallExpr::cast(node)
                .and_then(|call| match call.expr()? {
                    ast::Expr::PathExpr(callee) => callee.path()?.segment()?.name_ref(),
                    _ => None,
                })
                .is_some_and(is_own)
        }))
    };
    read().unwrap_or(true)
}

/// Where a call passes the parameter `name`, when nothing else in the function
/// binds the name and its type is one std cleans.
fn parameter_position(body: &str, name: &str, cleaning: Cleaning) -> Option<(bool, usize)> {
    let function = parse_clean_source_file_memoized(body)?
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let bound = function
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter(|pattern| pattern.name().is_some_and(|bound| bound.text() == name))
        .count();
    if bound != 1 {
        return None;
    }
    let (position, parameter) =
        function
            .param_list()?
            .params()
            .enumerate()
            .find(|(_, parameter)| {
                matches!(parameter.pat(), Some(ast::Pat::IdentPat(pattern))
                if pattern.mut_token().is_none()
                    && pattern.name().is_some_and(|bound| bound.text() == name))
            })?;
    let ty = parameter.ty()?.syntax().text().to_string();
    let header = function.syntax().text().to_string();
    let known = if cleaning == Cleaning::Abs {
        matches!(ty.as_str(), "i8" | "i16" | "i32" | "i64" | "i128" | "isize")
    } else {
        let plain = ty.trim_start_matches('&').trim();
        let plain = plain
            .strip_prefix('\'')
            .and_then(|rest| rest.split_once(char::is_whitespace))
            .map_or(plain, |(_, rest)| rest.trim());
        matches!(plain, "str" | "String" | "impl AsRef<str>")
            || contains_as_whole_word(&header, &format!("{plain}: AsRef<str>"))
    };
    known.then(|| {
        let has_receiver = function
            .param_list()
            .is_some_and(|list| list.self_param().is_some());
        (has_receiver, position)
    })
}

fn local(value: &ast::Expr) -> Option<String> {
    match value {
        ast::Expr::PathExpr(path) => super::sealed_assertion::plain_name(path),
        ast::Expr::RefExpr(inner) if inner.mut_token().is_none() => local(&inner.expr()?),
        _ => None,
    }
}

/// Whole-word mentions of `name` in the code of `text`.
fn words(text: &str, name: &str) -> usize {
    mask_comments_and_strings(text)
        .split(|ch: char| !ch.is_alphanumeric() && ch != '_')
        .filter(|word| *word == name)
        .count()
}

#[cfg(test)]
mod tests;
