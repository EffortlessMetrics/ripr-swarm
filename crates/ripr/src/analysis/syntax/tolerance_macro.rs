//! Same-file float tolerance assertion macros (#19534, RIPR-SPEC-0197).
//!
//! strsim's tests assert through a crate-local macro:
//!
//! ```text
//! macro_rules! assert_delta {
//!     ($x:expr, $y:expr) => { assert_delta!($x, $y, 1e-5); };
//!     ($x:expr, $y:expr, $d:expr) => {
//!         if ($x - $y).abs() > $d { panic!("..", $x, $y, $d); }
//!     };
//! }
//! ```
//!
//! This module is not a macro evaluator. It reads exactly that shape, from the
//! macro's own token tree, and refuses everything else:
//!
//! - the definition is the only macro of its name in the file (a `macro` item
//!   counts), sits at item position carrying no attribute and no gate but an
//!   enclosing `#[cfg(test)]` module, no `use` names it or `panic`, no
//!   `#[macro_use]` appears in the file, and no macro of the file is named
//!   `panic`;
//! - the call is the bare name, follows the definition inside its scope and is
//!   a plain statement of one function's body (`local_macro_calls` rules);
//! - the definition has one three-fragment arm `($a:expr, $b:expr, $d:expr)`
//!   whose whole expansion is `if ($l - $r).abs() > $d { panic!(..) }` and
//!   optionally one two-fragment arm that expands to one recursive call
//!   `name!($a, $b, <float literal>)`; the `panic!` arguments are one string
//!   literal and bare metavariables;
//! - the call has two or three top-level arguments, no trailing comma, and a
//!   delta that is a plain float literal.
//!
//! The expansion mentions `$a` twice (the condition and the `panic!`), but the
//! `panic!` runs only when the check fails, so an argument evaluates once on
//! the passing path and the failing path ends the test either way.
//!
//! What a call means for the pinned value is decided by the classifier, never
//! here: this only names the call and its operands.

use ra_ap_syntax::ast::{self, HasAttrs, HasName};
use ra_ap_syntax::{AstNode, NodeOrToken, SyntaxKind, SyntaxNode, SyntaxToken};
use std::collections::BTreeMap;

use super::local_assertion_macros::is_plain_statement_of;
use super::local_test_macros::{
    code_tokens, in_definition_scope, inner_elements, is_item_position, local_macro_names,
};
use super::owner_pin::supported_item_context;
use super::ra::{LineIndex, slice_macro_call_text};

/// Macro names a test file cannot be read as redefining: the standard
/// library's, and the names a local tolerance macro could shadow one of.
const STANDARD_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "assert_matches",
    "debug_assert_matches",
    "panic",
    "unreachable",
    "unimplemented",
    "todo",
    "matches",
    "format",
    "vec",
    "println",
    "eprintln",
    "print",
    "eprint",
    "write",
    "writeln",
    "dbg",
    "cfg",
    "env",
    "concat",
    "stringify",
];

/// One argument of a tolerance call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ToleranceOperand {
    /// A float literal token, optionally negated: `1.0`, `-0.5`, `1e-5`.
    Float { negative: bool, text: String },
    /// Any other expression, as the source spells it.
    Other(String),
}

/// One verified call of a same-file tolerance macro.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ToleranceCall {
    pub(crate) macro_name: String,
    /// The enclosing function's name.
    pub(crate) function: String,
    /// The assertion key the owner-pin scan files the call under.
    pub(crate) line: usize,
    pub(crate) text: String,
    /// The first and second argument, in call order.
    pub(crate) operands: [ToleranceOperand; 2],
    /// Whether the macro subtracts the second operand from the first
    /// (`($x - $y).abs()`), or the first from the second (`($y - $x).abs()`).
    pub(crate) first_minus_second: bool,
    /// The delta: the call's third argument or the macro's default, one
    /// non-negative float literal token's text.
    pub(crate) delta: String,
}

/// A macro's recognized shape.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Definition {
    /// `($a - $b)` when true, `($b - $a)` when false, over the fragments in
    /// matcher order.
    first_minus_second: bool,
    /// The two-fragment arm's default delta literal, when the macro has one.
    default_delta: Option<String>,
}

/// Every verified call of a tolerance macro in `root`, with its node.
pub(super) fn tolerance_calls_in(
    root: &SyntaxNode,
    source: &str,
    lines: &LineIndex,
) -> Vec<(ToleranceCall, SyntaxNode)> {
    // A cheap refusal: no `macro_rules` keyword, no local macro.
    if !source.contains("macro_rules") {
        return Vec::new();
    }
    // What this file cannot show fails closed. A raw identifier (`r#panic`)
    // names the same macro under another spelling, `macro_use` in any
    // attribute (also behind `cfg_attr`) pulls macros in by name, and an
    // out-of-line `mod child;` can hand its macros back up through an inner
    // `#![macro_use]` this file never spells.
    if has_raw_identifier(source)
        || source.contains("macro_use")
        || root
            .descendants()
            .filter_map(ast::Module::cast)
            .any(|module| module.item_list().is_none())
    {
        return Vec::new();
    }
    let (counts, imported) = local_macro_names(root);
    // `panic!` is spelled inside every accepted expansion: a file that
    // defines or imports another `panic` reads nothing.
    if counts.contains_key("panic")
        || imported.contains("panic")
        || root.descendants().filter_map(ast::Attr::cast).any(|attr| {
            attr.path()
                .is_some_and(|path| path.syntax().text() == "macro_use")
        })
    {
        return Vec::new();
    }
    // An `include!` pastes tokens this file does not show: they could define
    // `panic` or a later macro of an accepted name. The word alone refuses,
    // whatever spacing, comment or `use .. as` rename carries it.
    // The reading is `f64` arithmetic, so the file must not be able to give
    // `f64` or `f32` another meaning: no alias or rename of those names, and
    // no `type` keyword inside any macro token tree, which could emit one.
    if code_words_rebind_floats(root) {
        return Vec::new();
    }
    let mut definitions = BTreeMap::new();
    for rule in root.descendants().filter_map(ast::MacroRules::cast) {
        let Some(name) = rule.name().map(|name| name.text().to_string()) else {
            continue;
        };
        if counts.get(&name) != Some(&1)
            || imported.contains(&name)
            || name.starts_with("r#")
            || STANDARD_MACROS.contains(&name.as_str())
            || !is_item_position(rule.syntax())
            || !supported_item_context(rule.syntax())
            || rule.attrs().next().is_some()
        {
            continue;
        }
        if let Some(definition) = definition(&rule, &name) {
            definitions.insert(name, (rule, definition));
        }
    }
    if definitions.is_empty() {
        return Vec::new();
    }
    let mut calls = Vec::new();
    for call in root.descendants().filter_map(ast::MacroCall::cast) {
        let Some(name) = call.path().map(|path| path.syntax().text().to_string()) else {
            continue;
        };
        let Some((rule, definition)) = definitions.get(&name) else {
            continue;
        };
        if !in_definition_scope(&call, rule) || call.attrs().next().is_some() {
            continue;
        }
        let Some(function) = call.syntax().ancestors().find_map(ast::Fn::cast) else {
            continue;
        };
        let Some(function_name) = function.name() else {
            continue;
        };
        if !is_plain_statement_of(call.syntax(), &function) {
            continue;
        }
        let Some(tree) = call.token_tree() else {
            continue;
        };
        let Some((operands, delta)) = call_operands(&tree, definition, source) else {
            continue;
        };
        let range = call.syntax().text_range();
        calls.push((
            ToleranceCall {
                macro_name: name,
                function: function_name.text().to_string(),
                line: lines.line(range.start()),
                text: slice_macro_call_text(source, range.start(), range.end()),
                operands,
                first_minus_second: definition.first_minus_second,
                delta,
            },
            call.syntax().clone(),
        ));
    }
    calls
}

/// Whether `source` spells `r#` before an identifier character anywhere
/// (a raw string opens with `r#"` or `r##`, which this does not match).
/// Whether the file spells `include`, aliases or renames a float primitive's
/// name, or holds a `type` keyword inside a macro token tree.
fn code_words_rebind_floats(root: &SyntaxNode) -> bool {
    let float_name = |text: &str| text == "f64" || text == "f32";
    root.descendants_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .any(|token| match token.kind() {
            SyntaxKind::IDENT if token.text() == "include" => true,
            SyntaxKind::TYPE_KW => token
                .parent_ancestors()
                .any(|node| node.kind() == SyntaxKind::TOKEN_TREE),
            _ => false,
        })
        || root
            .descendants()
            .filter_map(ast::TypeAlias::cast)
            .filter_map(|alias| alias.name())
            .any(|name| float_name(&name.text()))
        || root
            .descendants()
            .filter_map(ast::Rename::cast)
            .filter_map(|rename| rename.name())
            .any(|name| float_name(&name.text()))
}

fn has_raw_identifier(source: &str) -> bool {
    source.match_indices("r#").any(|(at, _)| {
        source
            .get(at + 2..)
            .and_then(|rest| rest.chars().next())
            .is_some_and(|next| next.is_alphabetic() || next == '_')
    })
}

/// The top-level arguments of `tree`, as source slices: `None` for an empty
/// argument, a trailing comma, or a count other than the macro's arms take.
fn call_operands(
    tree: &ast::TokenTree,
    definition: &Definition,
    source: &str,
) -> Option<([ToleranceOperand; 2], String)> {
    let elements = inner_elements(tree.syntax());
    let mut arguments: Vec<Vec<NodeOrToken<SyntaxNode, SyntaxToken>>> = vec![Vec::new()];
    for element in elements {
        if element.kind() == SyntaxKind::COMMA {
            arguments.push(Vec::new());
        } else {
            arguments.last_mut()?.push(element);
        }
    }
    if arguments.iter().any(Vec::is_empty) {
        return None;
    }
    let operand =
        |element: &Vec<NodeOrToken<SyntaxNode, SyntaxToken>>| -> Option<ToleranceOperand> {
            let kinds: Vec<SyntaxKind> = element
                .iter()
                .map(|part: &NodeOrToken<SyntaxNode, SyntaxToken>| part.kind())
                .collect();
            let literal = |at: usize| -> Option<String> {
                element
                    .get(at)?
                    .as_token()
                    .map(|token| token.text().to_string())
            };
            Some(match kinds.as_slice() {
                [SyntaxKind::FLOAT_NUMBER] => ToleranceOperand::Float {
                    negative: false,
                    text: literal(0)?,
                },
                [SyntaxKind::MINUS, SyntaxKind::FLOAT_NUMBER] => ToleranceOperand::Float {
                    negative: true,
                    text: literal(1)?,
                },
                _ => {
                    let start = element.first()?.text_range().start();
                    let end = element.last()?.text_range().end();
                    let start = usize::try_from(u32::from(start)).ok()?;
                    let end = usize::try_from(u32::from(end)).ok()?;
                    ToleranceOperand::Other(source.get(start..end)?.trim().to_string())
                }
            })
        };
    let (first, second, delta) = match arguments.as_slice() {
        [first, second] => (first, second, definition.default_delta.clone()?),
        [first, second, delta] => {
            let delta = match delta.as_slice() {
                [NodeOrToken::Token(token)] if token.kind() == SyntaxKind::FLOAT_NUMBER => {
                    token.text().to_string()
                }
                _ => return None,
            };
            // The two-argument arm is the only one that may be absent; the
            // three-argument arm always exists in a recognized definition.
            (first, second, delta)
        }
        _ => return None,
    };
    Some(([operand(first)?, operand(second)?], delta))
}

/// The recognized shape of `rule`, or `None` for anything else.
fn definition(rule: &ast::MacroRules, name: &str) -> Option<Definition> {
    let body = rule.token_tree()?;
    let elements = inner_elements(body.syntax());
    let mut arms: Vec<(Vec<String>, SyntaxNode)> = Vec::new();
    let mut index = 0;
    while index < elements.len() {
        let matcher = elements.get(index)?.as_node()?;
        if elements.get(index + 1)?.kind() != SyntaxKind::EQ
            || elements.get(index + 2)?.kind() != SyntaxKind::R_ANGLE
        {
            return None;
        }
        let transcriber = elements.get(index + 3)?.as_node()?;
        arms.push((fragments(matcher)?, transcriber.clone()));
        index += 4;
        if elements
            .get(index)
            .is_some_and(|separator| separator.kind() == SyntaxKind::SEMICOLON)
        {
            index += 1;
        }
    }
    let mut first_minus_second = None;
    let mut default_delta = None;
    for (names, transcriber) in &arms {
        let tokens = code_tokens(transcriber);
        let inner = strip_delimiters(&tokens)?;
        match names.as_slice() {
            [_, _, _] if first_minus_second.is_none() => {
                first_minus_second = Some(checked_expansion(inner, names)?);
            }
            [first, second] if default_delta.is_none() => {
                default_delta = Some(recursive_call(inner, name, first, second)?);
            }
            _ => return None,
        }
    }
    Some(Definition {
        first_minus_second: first_minus_second?,
        default_delta,
    })
}

/// The metavariable names of a matcher `($a:expr, $b:expr[, $d:expr])`, all
/// distinct `expr` fragments with no repetition or other token.
fn fragments(matcher: &SyntaxNode) -> Option<Vec<String>> {
    let tokens = code_tokens(matcher);
    let inner = strip_delimiters(&tokens)?;
    let mut names: Vec<String> = Vec::new();
    for chunk in inner.split(|token| token.kind() == SyntaxKind::COMMA) {
        let [dollar, name, colon, fragment] = chunk else {
            return None;
        };
        if dollar.text() != "$"
            || name.kind() != SyntaxKind::IDENT
            || colon.kind() != SyntaxKind::COLON
            || fragment.text() != "expr"
            || names.iter().any(|seen| seen == name.text())
        {
            return None;
        }
        names.push(name.text().to_string());
    }
    Some(names)
}

/// `tokens` without their outer delimiter pair.
fn strip_delimiters(tokens: &[SyntaxToken]) -> Option<&[SyntaxToken]> {
    let (open, rest) = tokens.split_first()?;
    let (close, inner) = rest.split_last()?;
    matches!(
        (open.text(), close.text()),
        ("{", "}") | ("(", ")") | ("[", "]")
    )
    .then_some(inner)
}

/// A cursor over the transcriber's tokens.
struct Cursor<'a> {
    tokens: &'a [SyntaxToken],
    at: usize,
}

impl Cursor<'_> {
    fn eat(&mut self, text: &str) -> bool {
        let found = self.tokens.get(self.at).is_some_and(|t| t.text() == text);
        self.at += usize::from(found);
        found
    }

    fn eat_kind(&mut self, kind: SyntaxKind) -> Option<&SyntaxToken> {
        let token = self.tokens.get(self.at).filter(|t| t.kind() == kind)?;
        self.at += 1;
        Some(token)
    }

    /// `$name` where `name` is one of `names`; the name.
    fn metavariable(&mut self, names: &[String]) -> Option<String> {
        if !self.eat("$") {
            return None;
        }
        let name = self.eat_kind(SyntaxKind::IDENT)?.text().to_string();
        names.contains(&name).then_some(name)
    }

    fn done(&self) -> bool {
        self.at == self.tokens.len()
    }
}

/// `if ($l - $r).abs() > $d { panic!(..) }` with optional trailing `;`: whether
/// `$l` is the first fragment. `$l`, `$r` and `$d` are the three fragments.
fn checked_expansion(tokens: &[SyntaxToken], names: &[String]) -> Option<bool> {
    let mut cursor = Cursor { tokens, at: 0 };
    if !(cursor.eat("if") && cursor.eat("(")) {
        return None;
    }
    let left = cursor.metavariable(names)?;
    if !cursor.eat("-") {
        return None;
    }
    let right = cursor.metavariable(names)?;
    if !(cursor.eat(")") && cursor.eat(".") && cursor.eat("abs") && cursor.eat("(")) {
        return None;
    }
    if !(cursor.eat(")") && cursor.eat(">")) {
        return None;
    }
    let delta = cursor.metavariable(names)?;
    // The three fragments take three roles, each once.
    let [first, second, third] = names else {
        return None;
    };
    let roles = [&left, &right, &delta];
    if !(roles.contains(&first) && roles.contains(&second) && roles.contains(&third))
        || delta != *third
    {
        return None;
    }
    if !(cursor.eat("{") && cursor.eat("panic") && cursor.eat("!") && cursor.eat("(")) {
        return None;
    }
    // One string literal, then `, $metavariable` pairs and an optional comma.
    cursor.eat_kind(SyntaxKind::STRING)?;
    while cursor.eat(",") {
        if cursor
            .tokens
            .get(cursor.at)
            .is_some_and(|t| t.text() == ")")
        {
            break;
        }
        cursor.metavariable(names)?;
    }
    if !cursor.eat(")") {
        return None;
    }
    // The `panic!` statement's own `;` is optional.
    cursor.eat(";");
    if !cursor.eat("}") {
        return None;
    }
    cursor.eat(";");
    cursor.done().then_some(left == *first && right == *second)
}

/// `name!($a, $b, LITERAL)` with an optional trailing `;`: the literal.
fn recursive_call(tokens: &[SyntaxToken], name: &str, a: &str, b: &str) -> Option<String> {
    let mut cursor = Cursor { tokens, at: 0 };
    if cursor.eat_kind(SyntaxKind::IDENT)?.text() != name {
        return None;
    }
    let names = [a.to_string(), b.to_string()];
    if !(cursor.eat("!") && cursor.eat("(")) {
        return None;
    }
    let first = cursor.metavariable(&names)?;
    cursor.eat(",").then_some(())?;
    let second = cursor.metavariable(&names)?;
    cursor.eat(",").then_some(())?;
    let literal = cursor
        .eat_kind(SyntaxKind::FLOAT_NUMBER)?
        .text()
        .to_string();
    if !cursor.eat(")") {
        return None;
    }
    cursor.eat(";");
    (cursor.done() && first == a && second == b).then_some(literal)
}

#[cfg(test)]
mod tests;
