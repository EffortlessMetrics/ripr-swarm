//! RIPR-SPEC-0158: an owner-call argument that computes over the test's own
//! literal bindings (`score(base + 1)` after `let base = 9;`).
//!
//! A computed argument is not one of its operands (RIPR-SPEC-0001, #6672), so
//! the row reader gives it no value. When every operand is a decimal literal
//! or a binding the test declares exactly once, with a plain decimal
//! initializer and no later write, the arithmetic is as exact as the literal
//! `10` would have been, and the shared evaluator folds it. Anything else
//! (a call, a method, a cast, a `mut` or shadowed name, a value that
//! over- or underflows) keeps the unreadable reading.

mod parse_helper;

use super::value_transfer::{
    EvalOutcome, ExactInputs, TypedValue, evaluate_initializer, fold_literal_integer,
};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::FunctionSummary;
use crate::analysis::rust_index::{RustIndex, TestSummary};
use crate::analysis::syntax::{parse_clean_source_file, parse_clean_source_file_memoized};
use crate::analysis::value_resolution::{NamedConstant, named_constant};
use ra_ap_syntax::{
    AstNode, SyntaxNode,
    ast::{self, HasName},
};

/// Where a `const` operand or a nullary helper is declared: the source of the
/// file the test lives in. Without it only the test's own bindings fold.
#[derive(Clone, Copy, Default)]
pub(super) struct FoldScope<'a> {
    file_source: Option<&'a str>,
    /// The line the test starts on: a declaration folds only when that
    /// position can see it.
    test_line: usize,
    /// Exact input owned by a current registered property receipt. Ordinary
    /// `String::new()` calls never establish this value on their own.
    property_singleton: Option<(&'a str, &'a str)>,
    pub(super) index: Option<&'a RustIndex>,
}

/// The integer that the constant `name` holds which `owner` reads: one that
/// its own module declares, as any other may be imported from elsewhere.
pub(in crate::analysis) fn constant_of_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    name: &str,
) -> Option<String> {
    let source = &index.files().get(&owner.file)?.data().source;
    if !declared_beside(source, owner, name) {
        return None;
    }
    named_constant(source, name).value().map(str::to_string)
}

/// Whether `source` declares the constant `name` in the module that holds
/// `owner`, or in the `impl` block that does.
pub(super) fn declared_beside(source: &str, owner: &FunctionSummary, name: &str) -> bool {
    let Some(parse) = parse_clean_source_file_memoized(source) else {
        return false;
    };
    let file = parse.tree();
    let line_of = |at: usize| {
        source
            .get(..at)
            .map_or(0, |above| above.matches('\n').count() + 1)
    };
    let function = file
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .find(|function| {
            let line = function
                .fn_token()
                .map_or(0, |token| line_of(usize::from(token.text_range().start())));
            (owner.start_line..=owner.end_line).contains(&line)
                && function
                    .name()
                    .is_some_and(|own| own.text() == owner.name.as_str())
        });
    function.is_some_and(|function| {
        file.syntax()
            .descendants()
            .filter(|node| {
                let own = ast::Const::cast(node.clone())
                    .and_then(|item| item.name())
                    .or_else(|| ast::Static::cast(node.clone())?.name());
                own.is_some_and(|own| own.text() == name)
            })
            .filter_map(|item| item.parent())
            .any(|scope| {
                let around = function.syntax().ancestors().skip(1);
                let holds = |node: &SyntaxNode| {
                    ast::SourceFile::can_cast(node.kind())
                        || ast::ItemList::can_cast(node.kind())
                        || ast::AssocItemList::can_cast(node.kind())
                };
                let mut around = around.filter(holds);
                let first = around.next();
                let of_the_block = first
                    .as_ref()
                    .is_some_and(|node| ast::AssocItemList::can_cast(node.kind()));
                first.as_ref() == Some(&scope)
                    || (of_the_block && around.next().as_ref() == Some(&scope))
            })
    })
}

impl<'a> FoldScope<'a> {
    /// The scope of `test`'s own file in `index`. A doc example is its own
    /// crate, so its declarations come from its synthetic source, never from
    /// the file that holds the comment (#19478).
    pub(super) fn of_test(test: &TestSummary, index: &'a RustIndex) -> Self {
        Self {
            file_source: index.doctest_source(test).or_else(|| {
                index
                    .files()
                    .get(&test.file)
                    .map(|facts| facts.data().source.as_ref())
            }),
            test_line: test.start_line,
            property_singleton: index.proptest_singleton_value(test),
            index: Some(index),
        }
    }

    #[cfg(test)]
    pub(super) fn of_source(file_source: &'a str, test_line: usize) -> Self {
        Self {
            file_source: Some(file_source),
            test_line,
            property_singleton: None,
            index: None,
        }
    }

    /// The integer that the constant `name` of the file `owner` lives in holds
    /// (#21321).
    pub(super) fn owner_constant(self, owner: &FunctionSummary, name: &str) -> Option<String> {
        constant_of_owner(self.index?, owner, name)
    }

    /// The closed empty-string profile passes its typed singleton by shared
    /// borrow. No constructor, cast, dereference, or other expression folds.
    pub(super) fn property_argument(self, argument: &str) -> Option<String> {
        let (name, value) = self.property_singleton?;
        (argument.trim().strip_prefix('&').map(str::trim) == Some(name)).then(|| value.to_owned())
    }

    /// The decimal value of the one `const`/`static` the file declares as
    /// `name`, when its initializer is a plain decimal literal.
    fn const_value(self, name: &str) -> Option<String> {
        let source = self.file_source?;
        if !is_const_like(name) || file_imports(source, name) {
            return None;
        }
        let value = match named_constant(source, name) {
            NamedConstant::Value(value) if is_decimal(&value) => value,
            _ => return None,
        };
        let masked = mask_comments_and_strings(source);
        let [at] = [
            declaration_offsets(&masked, "const", name),
            declaration_offsets(&masked, "static", name),
        ]
        .concat()[..] else {
            return None;
        };
        self.sees_declaration(&masked, at).then_some(value)
    }

    /// The test's file source, when the scope knows it.
    pub(super) fn file_source(self) -> Option<&'a str> {
        self.file_source
    }

    /// Whether the one `const` of the file named `name` has the literal
    /// initializer zero (#19595).
    pub(super) fn zero_const(self, name: &str) -> bool {
        self.const_value(name)
            .is_some_and(|value| value.trim_start_matches('0').is_empty())
    }

    /// Whether the one `const`/`static` of the file named `name` has a
    /// closed literal fold to zero (`= 1 - 1;`, #19988), under the same
    /// single-declaration and visibility guards as [`Self::const_value`].
    pub(super) fn folded_const_is_zero(self, name: &str) -> bool {
        let Some(source) = self.file_source else {
            return false;
        };
        if !is_const_like(name) || file_imports(source, name) {
            return false;
        }
        let masked = mask_comments_and_strings(source);
        let [at] = [
            declaration_offsets(&masked, "const", name),
            declaration_offsets(&masked, "static", name),
        ]
        .concat()[..] else {
            return false;
        };
        if !self.sees_declaration(&masked, at) {
            return false;
        }
        let Some(initializer) = masked[at..]
            .split_once('=')
            .map(|(_, rest)| rest.split(';').next().unwrap_or(rest))
        else {
            return false;
        };
        fold_literal_integer(initializer).as_deref() == Some("0")
    }

    /// The decimal value the one nullary free function `fn name() -> u64 { 1000 }`
    /// of the file returns, when its body is nothing but that literal. A
    /// second `fn name` anywhere in the file, an `impl` or `trait` method,
    /// and an import of the name all leave the call unread: the call may
    /// reach a different function than the one the scan found.
    fn helper_value(self, name: &str) -> Option<String> {
        let source = self.file_source?;
        if !source.contains(&format!("fn {name}")) || file_imports(source, name) {
            return None;
        }
        let masked = mask_comments_and_strings(source);
        let [at] = declaration_offsets(&masked, "fn", name)[..] else {
            return None;
        };
        if declared_in_associated_block(&masked, at) || !self.sees_declaration(&masked, at) {
            return None;
        }
        let rest = masked[at..].strip_prefix("fn")?.trim_start();
        let rest = rest.strip_prefix(name)?.trim_start();
        let rest = rest.strip_prefix('(')?.trim_start().strip_prefix(')')?;
        let rest = rest.trim_start();
        let rest = match rest.strip_prefix("->") {
            Some(typed) => {
                let (ty, body) = typed.split_once('{')?;
                is_integer_type(ty.trim()).then_some(())?;
                body
            }
            None => rest.strip_prefix('{')?,
        };
        let literal = rest.split_once('}')?.0.trim();
        is_decimal(literal).then(|| literal.to_string())
    }
}

impl FoldScope<'_> {
    /// Whether a declaration at byte `at` of the masked file is the item the
    /// test's bare name reaches: declared in the test's own module, or in its
    /// parent module with `use super::*` as the only glob import. A sibling
    /// module's item, an item inside another function, and a name a different
    /// glob import may bind all decline.
    fn sees_declaration(self, masked: &str, at: usize) -> bool {
        let Some(test_at) = line_start(masked, self.test_line) else {
            return false;
        };
        let declared = block_chain(masked, at);
        let tested = block_chain(masked, test_at);
        if !tested.starts_with(&declared) {
            return false;
        }
        let modules = |chain: &[(usize, bool)]| chain.iter().filter(|(_, module)| *module).count();
        match modules(&tested) - modules(&declared) {
            0 => true,
            1 => only_super_glob(masked),
            _ => false,
        }
    }
}

/// Byte offset where 1-based `line` starts.
fn line_start(masked: &str, line: usize) -> Option<usize> {
    let mut start = 0;
    for _ in 1..line {
        start += masked[start..].find('\n')? + 1;
    }
    (line >= 1).then_some(start)
}

/// The braces open at byte `at`, outermost first, each flagged when its header
/// declares a `mod`.
fn block_chain(masked: &str, at: usize) -> Vec<(usize, bool)> {
    let mut open = Vec::new();
    let mut header_start = 0;
    for (offset, ch) in masked[..at].char_indices() {
        match ch {
            '{' => {
                let module = masked[header_start..offset]
                    .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
                    .any(|word| word == "mod");
                open.push((offset, module));
                header_start = offset + 1;
            }
            '}' => {
                open.pop();
                header_start = offset + 1;
            }
            ';' => header_start = offset + 1,
            _ => {}
        }
    }
    open
}

/// Whether the file has `use super::*` and no other glob import.
fn only_super_glob(masked: &str) -> bool {
    let mut super_glob = false;
    for line in masked.lines().map(str::trim_start) {
        if !(line.starts_with("use ") || line.starts_with("pub use ")) || !line.contains('*') {
            continue;
        }
        if line.replace(' ', "") == "usesuper::*;" {
            super_glob = true;
        } else {
            return false;
        }
    }
    super_glob
}

/// The decimal value a whole `helper("DIGITS")` argument parses to; see
/// [`parse_helper`].
pub(super) fn folded_parse_argument(
    test_body: &str,
    argument: &str,
    scope: FoldScope<'_>,
) -> Option<String> {
    parse_helper::folded_parse_call(test_body, argument, scope)
}

/// The decimal value `argument` computes in a test whose body is
/// `test_body`, when every operand is exact; `None` otherwise.
pub(super) fn folded_argument(
    test_body: &str,
    argument: &str,
    scope: FoldScope<'_>,
) -> Option<String> {
    // RIPR-SPEC-0158: `level("12")` through the file's one closed parse helper.
    if let Some(value) = folded_parse_argument(test_body, argument, scope) {
        return Some(value);
    }
    let text = argument.trim();
    if text.is_empty()
        || !text.chars().all(|ch| {
            crate::analysis::name_letter::is_settled_name_letter(ch)
                || ch == '_'
                || ch.is_whitespace()
                || matches!(ch, '+' | '-' | '*' | '/' | '%' | '(' | ')')
        })
    {
        return None;
    }
    let mut inputs = ExactInputs::new();
    let mut expression = String::new();
    let mut resolved = false;
    let mut rest = text;
    while let Some(ch) = rest.chars().next() {
        if !(crate::analysis::is_name_letter(ch) || ch == '_') {
            expression.push(ch);
            rest = &rest[ch.len_utf8()..];
            continue;
        }
        let end = rest
            .find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
            .unwrap_or(rest.len());
        let (token, after) = rest.split_at(end);
        rest = after;
        if token.starts_with(|ch: char| ch.is_ascii_digit()) {
            // A suffixed or separated literal (`1u32`, `1_000`) is not read.
            if !is_decimal(token) {
                return None;
            }
            expression.push_str(token);
        } else if let Some(arguments) = rest.trim_start().strip_prefix('(') {
            // `big_order()`: a call reads only as a nullary helper whose body
            // is one literal, and only when the test binds no such name.
            let closed = arguments.trim_start().strip_prefix(')')?;
            if binding_pattern_ends(test_body, token)?.0 != 0 {
                return None;
            }
            expression.push_str(&scope.helper_value(token)?);
            rest = closed;
            resolved = true;
        } else if is_const_like(token) {
            if binding_pattern_ends(test_body, token)?.0 != 0 {
                return None;
            }
            inputs.insert(token.to_string(), scope.const_value(token)?);
            expression.push_str(token);
            resolved = true;
        } else {
            if !inputs.contains_key(token) {
                let value =
                    crate::analysis::value_resolution::test_let_bound_literal(test_body, token)?;
                if !is_decimal(&value) || !bound_once_before_use(test_body, token, text) {
                    return None;
                }
                inputs.insert(token.to_string(), value);
            }
            expression.push_str(token);
            resolved = true;
        }
    }
    // Arithmetic over literals alone (`10 * 2`) names no binding; activation
    // keeps reading it as before.
    if !resolved {
        return None;
    }
    match evaluate_initializer(&expression, &inputs) {
        EvalOutcome::Exact {
            value: TypedValue::Index(value),
            ..
        } => Some(value.to_string()),
        _ => None,
    }
}

/// The decimal value a chain-edge argument computes over the hop caller's own
/// parameters (`add_fee(items * 10)`), when `read` answers each parameter the
/// expression names with a decimal row value the caller keeps intact.
///
/// Only decimal literals, such parameter names, `+ - * / %` and parentheses
/// are read; a call, method, field, cast, suffixed literal, constant, unary
/// sign, or any name `read` refuses leaves the argument unread. The shared
/// evaluator folds it, so an overflow, an underflow, a division by zero or a
/// result at its bound also leaves it unread. An expression naming no
/// parameter is not this reading.
pub(super) fn folded_hop_argument(
    argument: &str,
    mut read: impl FnMut(&str) -> Option<String>,
) -> Option<String> {
    let text = argument.trim();
    if text.is_empty()
        || !text.chars().all(|ch| {
            crate::analysis::name_letter::is_settled_name_letter(ch)
                || ch == '_'
                || ch.is_whitespace()
                || matches!(ch, '+' | '-' | '*' | '/' | '%' | '(' | ')')
        })
    {
        return None;
    }
    let mut inputs = ExactInputs::new();
    let mut expression = String::new();
    let mut named = false;
    let mut rest = text;
    while let Some(ch) = rest.chars().next() {
        if !(crate::analysis::is_name_letter(ch) || ch == '_') {
            expression.push(ch);
            rest = &rest[ch.len_utf8()..];
            continue;
        }
        let end = rest
            .find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
            .unwrap_or(rest.len());
        let (token, after) = rest.split_at(end);
        rest = after;
        if token.starts_with(|ch: char| ch.is_ascii_digit()) {
            if !is_decimal(token) {
                return None;
            }
        } else {
            // `f(items)` applies a name; it is no operand.
            if rest.trim_start().starts_with('(') {
                return None;
            }
            if !inputs.contains_key(token) {
                let value = read(token)?;
                if !is_decimal(&value) {
                    return None;
                }
                inputs.insert(token.to_string(), value);
            }
            named = true;
        }
        expression.push_str(token);
    }
    if !named {
        return None;
    }
    match evaluate_initializer(&expression, &inputs) {
        EvalOutcome::Exact {
            value: TypedValue::Index(value),
            ..
        } => Some(value.to_string()),
        _ => None,
    }
}

fn is_decimal(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|ch| ch.is_ascii_digit())
}

/// `LIMIT`, `MAX_ORDER`: an upper-case constant name.
pub(super) fn is_const_like(name: &str) -> bool {
    name.starts_with(|ch: char| ch.is_ascii_uppercase())
        && name
            .chars()
            .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
}

fn is_integer_type(ty: &str) -> bool {
    matches!(
        ty,
        "u8" | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
    )
}

/// Whether some `use` line of the file mentions `name`: the call or constant
/// may then be another item than the file's own declaration.
fn file_imports(source: &str, name: &str) -> bool {
    mask_comments_and_strings(source).lines().any(|line| {
        let line = line.trim_start();
        (line.starts_with("use ") || line.starts_with("pub use "))
            && line
                .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
                .any(|word| word == name)
    })
}

/// Byte offsets of every `<keyword> name` declaration in masked source.
fn declaration_offsets(masked: &str, keyword: &str, name: &str) -> Vec<usize> {
    let width = keyword.len() + 1 + name.len();
    masked
        .match_indices(format!("{keyword} {name}").as_str())
        .filter_map(|(at, _)| {
            let word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
            let before = masked[..at].chars().next_back();
            let after = masked[at + width..].chars().next();
            (before.is_none_or(|ch| !word(ch)) && after.is_none_or(|ch| !word(ch))).then_some(at)
        })
        .collect()
}

/// Whether the byte `at` sits inside an `impl` or `trait` block, where a
/// bare call would not reach the function.
fn declared_in_associated_block(masked: &str, at: usize) -> bool {
    let mut open: Vec<bool> = Vec::new();
    let mut header_start = 0;
    for (offset, ch) in masked[..at].char_indices() {
        match ch {
            '{' => {
                let header = &masked[header_start..offset];
                open.push(
                    header
                        .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
                        .any(|word| matches!(word, "impl" | "trait")),
                );
                header_start = offset + 1;
            }
            '}' => {
                open.pop();
                header_start = offset + 1;
            }
            ';' => header_start = offset + 1,
            _ => {}
        }
    }
    open.contains(&true)
}

/// How many patterns of the parsed test body bind `name`, and the end offset
/// of each; `None` when the body does not parse or `name` is assigned.
fn binding_pattern_ends(test_body: &str, name: &str) -> Option<(usize, Vec<usize>)> {
    let wrapped;
    let source =
        if test_body.trim_start().starts_with("fn ") || test_body.trim_start().starts_with("#[") {
            test_body
        } else {
            wrapped = format!("fn __test() {{\n{test_body}\n}}");
            &wrapped
        };
    let parse = parse_clean_source_file(source)?;
    let mut ends = Vec::new();
    for node in parse.tree().syntax().descendants() {
        if ast::IdentPat::cast(node.clone())
            .and_then(|pattern| pattern.name())
            .is_some_and(|bound| bound.text() == name)
        {
            ends.push(usize::from(node.text_range().end()));
        }
        if ast::BinExpr::cast(node).is_some_and(|expr| {
            matches!(expr.op_kind(), Some(ast::BinaryOp::Assignment { .. }))
                && expr
                    .lhs()
                    .is_some_and(|lhs| lhs.syntax().text().to_string().trim() == name)
        }) {
            return None;
        }
    }
    Some((ends.len(), ends))
}

/// Whether `name` is bound by exactly one pattern in the test body, never
/// assigned, and that binding ends before the first place `argument` is
/// written: the `let` itself. A `for` pattern, a closure parameter, an
/// `if let` or a match arm that reuses the name is a second binding that may
/// shadow the `let` at the call, and a `let` that follows the call cannot be
/// the value the call saw (a same-named item may). A body that does not parse
/// counts as rebinding.
fn bound_once_before_use(test_body: &str, name: &str, argument: &str) -> bool {
    let Some((_, ends)) = binding_pattern_ends(test_body, name) else {
        return false;
    };
    let [declared_end] = ends[..] else {
        return false;
    };
    let source =
        if test_body.trim_start().starts_with("fn ") || test_body.trim_start().starts_with("#[") {
            test_body.to_string()
        } else {
            format!("fn __test() {{\n{test_body}\n}}")
        };
    source
        .match_indices(argument)
        .next()
        .is_some_and(|(at, _)| at >= declared_end)
}

#[cfg(test)]
mod tests;
