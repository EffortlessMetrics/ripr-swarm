//! RIPR-SPEC-0262: a custom matcher the test file registers with
//! `expect.extend`, whose result passes only when `received === expected`,
//! compares as strictly as `toBe`.
//!
//! The matcher is read only in the shapes below; any other registration in
//! the file, or any other body, leaves every custom matcher `unknown`.

use super::*;
use oxc_ast::ast::{BinaryOperator, ImportDeclarationSpecifier, LogicalOperator, PropertyKind};

/// Names of the matchers the file's `expect.extend({ ... })` calls register
/// whose `pass` requires strict equality of the received and expected
/// values (rule 1). Empty when any registration cannot be read whole.
pub(crate) fn strict_equality_matchers(
    statements: &oxc_allocator::Vec<'_, Statement<'_>>,
    source: &str,
) -> Vec<String> {
    let mut registered: Vec<(String, bool)> = Vec::new();
    let mut extend_calls = 0;
    for statement in statements {
        let Some(object) = expect_extend_object(statement) else {
            continue;
        };
        extend_calls += 1;
        for property in &object.properties {
            let ObjectPropertyKind::ObjectProperty(property) = property else {
                // A spread registers matchers this reader cannot name.
                return Vec::new();
            };
            let Some(name) = property.key.static_name() else {
                return Vec::new();
            };
            if property.computed || property.kind != PropertyKind::Init {
                return Vec::new();
            }
            let strict = matcher_function(&property.value)
                .is_some_and(|(params, body)| passes_only_on_strict_equality(params, body));
            registered.push((name.to_string(), strict));
        }
    }
    // Every mention of `extend` in the file must be a top-level statement
    // read above; one in a hook, a helper or a nested scope (however spelled:
    // `expect.extend (`, `expect["extend"](`) may register the same name with
    // another body.
    if extend_calls == 0
        || extend_mentions(source) != extend_calls
        || !names_expect_plainly(statements, source)
    {
        return Vec::new();
    }
    registered
        .iter()
        .filter(|(name, strict)| {
            *strict
                && registered.iter().filter(|(other, _)| other == name).count() == 1
                && oracle_for_matcher(name).0 == OracleKind::Unknown
        })
        .map(|(name, _)| name.clone())
        .collect()
}

/// Whether the file may register its own matchers: any `extend` mention
/// (`expect.extend`) or `addMatchers` (Jasmine), comments and strings
/// included, which only over-count and so refuse built-in credit.
pub(crate) fn file_may_register_matchers(source: &str) -> bool {
    extend_mentions(source) > 0 || source.contains("addMatchers")
}

/// The word `extend` anywhere in `source` (not `extends`, `extended`),
/// comments and strings included, which only over-count and so refuse.
fn extend_mentions(source: &str) -> usize {
    source
        .match_indices("extend")
        .filter(|(index, matched)| {
            source.get(index + matched.len()..).is_some_and(|rest| {
                !rest.starts_with(|next: char| {
                    crate::analysis::is_name_letter(next) || next == '_' || next == '$'
                })
            })
        })
        .count()
}

/// `true` when the file reaches `expect` only by name: no escaped name
/// (`ext\u0065nd`), every mention of the word `expect` is `expect(`,
/// `expect.` or a plain `import { expect }`, no computed member access
/// builds a name (`ns["ext" + "end"]`), and no global or module object that
/// holds `expect` under another spelling is named. Comments and strings
/// count too, so a mention only refuses.
fn names_expect_plainly(statements: &oxc_allocator::Vec<'_, Statement<'_>>, source: &str) -> bool {
    if unicode_escape_hides_routing_name(source) || computed_member_access(source) {
        return false;
    }
    let mut imports = 0;
    let mut imported_expect = 0;
    for statement in statements {
        let Statement::ImportDeclaration(import) = statement else {
            continue;
        };
        imports += 1;
        let runner = RUNNER_MODULES.contains(&import.source.value.as_str());
        for specifier in import.specifiers.iter().flatten() {
            match specifier {
                ImportDeclarationSpecifier::ImportSpecifier(specifier) => {
                    // Only a plain `import { expect }`; `expect as e` and
                    // `fake as expect` both refuse.
                    if specifier.local.name == "expect" || specifier.imported.name() == "expect" {
                        let text =
                            source.get(specifier.span.start as usize..specifier.span.end as usize);
                        if text != Some("expect") {
                            return false;
                        }
                        imported_expect += 1;
                    }
                }
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(_) => return false,
                // A runner module's default export may hold `expect`.
                ImportDeclarationSpecifier::ImportDefaultSpecifier(_) => {
                    if runner {
                        return false;
                    }
                }
            }
        }
    }
    let other_mentions = source
        .match_indices("expect")
        .filter(|(index, matched)| {
            word_at(source, *index, matched.len())
                && !expect_mention_reaches_runner(source, index + matched.len())
        })
        .count();
    other_mentions == imported_expect
        && word_mentions(source, "import") == imports
        && word_mentions(source, "global") == word_mentions(source, "declare global")
        && GLOBAL_ROOTS
            .iter()
            .all(|word| word_mentions(source, word) == 0)
}

/// Modules whose default export may hold the runner's `expect`.
const RUNNER_MODULES: &[&str] = &["@jest/globals", "@jest/expect", "vitest", "bun:test"];

/// Names that hold the runner's `expect` (the global object, a module
/// object or a code string) under a spelling the word scan cannot see.
const GLOBAL_ROOTS: &[&str] = &[
    "globalThis",
    "window",
    "self",
    "this",
    "document",
    "constructor",
    "Reflect",
    "Function",
    "eval",
    "require",
    "requireActual",
    "requireMock",
    "importActual",
    "importMock",
    "createMockFromModule",
    "valueOf",
    "getOwnPropertyDescriptor",
    "getOwnPropertyDescriptors",
    "Symbol",
    "chai",
    "getPrototypeOf",
    "__proto__",
];

/// `true` when `source` holds a `[` that may index a value by a name other
/// than a number literal: one after a name, `)`, `]`, `}`, `!`, `?.`, a block
/// comment or a non-ASCII character. A `[` after a reserved word
/// (`return [a]`, `const [a]`) starts an array or a pattern instead; one in
/// a type (`number[]`) is empty. `of`, `keyof` and `readonly` may name a
/// variable, so they index.
fn computed_member_access(source: &str) -> bool {
    const KEYWORDS: &[&str] = &[
        "const",
        "let",
        "var",
        "return",
        "in",
        "typeof",
        "void",
        "await",
        "yield",
        "case",
        "new",
        "delete",
        "instanceof",
        "else",
        "do",
        "throw",
        "extends",
    ];
    let is_identifier = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$';
    source.match_indices('[').any(|(index, _)| {
        let before = source.get(..index).unwrap_or_default().trim_end();
        let Some(last) = before.chars().next_back() else {
            return false;
        };
        if !last.is_ascii() {
            return true;
        }
        if is_identifier(last) {
            let word_start = before
                .char_indices()
                .rev()
                .take_while(|(_, ch)| is_identifier(*ch))
                .last()
                .map_or(0, |(start, _)| start);
            let after_dot = before
                .get(..word_start)
                .is_some_and(|text| text.trim_end().ends_with('.'));
            if !after_dot
                && before
                    .get(word_start..)
                    .is_some_and(|word| KEYWORDS.contains(&word))
            {
                return false;
            }
        } else if !matches!(last, ')' | ']' | '}' | '!' | '.' | '/') {
            return false;
        }
        let key = source
            .get(index + 1..)
            .and_then(|rest| rest.split(']').next())
            .unwrap_or_default()
            .trim();
        !key.chars().all(|ch| ch.is_ascii_digit())
    })
}

/// The object literal of a top-level `expect.extend({ ... })` statement.
/// `names_expect_plainly` refuses an escaped name such as `ext\u0065nd`,
/// which would hide from `extend_mentions`.
fn expect_extend_object<'s, 'a>(
    statement: &'s Statement<'a>,
) -> Option<&'s oxc_ast::ast::ObjectExpression<'a>> {
    let Statement::ExpressionStatement(statement) = statement else {
        return None;
    };
    let Expression::CallExpression(call) = statement.expression.get_inner_expression() else {
        return None;
    };
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return None;
    };
    if member.property.name != "extend"
        || !matches!(&member.object, Expression::Identifier(object) if object.name == "expect")
        || call.arguments.len() != 1
    {
        return None;
    }
    match call
        .arguments
        .first()?
        .as_expression()?
        .get_inner_expression()
    {
        Expression::ObjectExpression(object) => Some(object),
        _ => None,
    }
}

/// The parameter names and body statements of a synchronous, non-generator
/// method, function expression or arrow with exactly two distinct plain
/// identifier parameters (sloppy mode accepts `(r, r)`). An expression-bodied arrow's single expression statement
/// matches no body shape `passes_only_on_strict_equality` reads.
fn matcher_function<'s, 'a>(
    value: &'s Expression<'a>,
) -> Option<([&'s str; 2], &'s oxc_allocator::Vec<'a, Statement<'a>>)> {
    let (params, body) = match value.get_inner_expression() {
        Expression::FunctionExpression(function) if !function.r#async && !function.generator => {
            (&function.params, &function.body.as_ref()?.statements)
        }
        Expression::ArrowFunctionExpression(arrow) if !arrow.r#async => {
            (&arrow.params, &arrow.body.statements)
        }
        _ => return None,
    };
    // A default (`e = r`) runs code and may bind `expected` to `received`.
    if params.rest.is_some()
        || params.items.len() != 2
        || params.items.iter().any(|param| param.initializer.is_some())
    {
        return None;
    }
    let name = |index: usize| match &params.items.get(index)?.pattern {
        BindingPattern::BindingIdentifier(identifier) => Some(identifier.name.as_str()),
        _ => None,
    };
    let (received, expected) = (name(0)?, name(1)?);
    if received == expected {
        return None;
    }
    Some(([received, expected], body))
}

/// `true` when the body is `return { pass: X, ... }` or
/// `const pass = X; return { pass, ... }`, with `X` a `&&` chain one of whose
/// terms is `received === expected` (either order), and no term may write
/// (`may_write`).
fn passes_only_on_strict_equality(
    [received, expected]: [&str; 2],
    body: &oxc_allocator::Vec<'_, Statement<'_>>,
) -> bool {
    let pass = match body.as_slice() {
        [Statement::ReturnStatement(returned)] => returned_pass(returned, None),
        [
            Statement::VariableDeclaration(declaration),
            Statement::ReturnStatement(returned),
        ] => {
            let [declarator] = declaration.declarations.as_slice() else {
                return false;
            };
            if declaration.kind != oxc_ast::ast::VariableDeclarationKind::Const
                || !matches!(&declarator.id, BindingPattern::BindingIdentifier(id) if id.name == "pass")
            {
                return false;
            }
            declarator
                .init
                .as_ref()
                .and_then(|init| returned_pass(returned, Some(init)))
        }
        _ => None,
    };
    let Some(pass) = pass else {
        return false;
    };
    let mut terms = Vec::new();
    conjunction_terms(pass, &mut terms);
    terms
        .iter()
        .any(|term| is_strict_equality(term, received, expected))
        && terms.iter().all(|term| !may_write(term))
}

/// The `pass` expression of `return { pass: X, ... }`, or `declared` when
/// the object holds the shorthand `pass`. `pass` is keyed once, with no
/// spread, method or computed key, and every other value is inert (a
/// function, a name or a literal): JavaScript evaluates the properties in
/// order, so another value (or an earlier `pass`) could write a parameter
/// before the comparison runs.
fn returned_pass<'s, 'a>(
    returned: &'s oxc_ast::ast::ReturnStatement<'a>,
    declared: Option<&'s Expression<'a>>,
) -> Option<&'s Expression<'a>> {
    let Expression::ObjectExpression(object) = returned.argument.as_ref()?.get_inner_expression()
    else {
        return None;
    };
    let mut pass = None;
    for property in &object.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            return None;
        };
        if property.computed || property.kind != PropertyKind::Init {
            return None;
        }
        if property.key.static_name().as_deref() != Some("pass") {
            if !inert_value(&property.value) {
                return None;
            }
            continue;
        }
        if pass.is_some() {
            return None;
        }
        pass = Some(match (property.shorthand, declared) {
            (true, Some(declared)) => declared,
            (false, None) => &property.value,
            _ => return None,
        });
    }
    pass
}

/// A property value whose evaluation runs no code.
fn inert_value(value: &Expression<'_>) -> bool {
    match value.get_inner_expression() {
        Expression::FunctionExpression(_)
        | Expression::ArrowFunctionExpression(_)
        | Expression::Identifier(_)
        | Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_) => true,
        Expression::TemplateLiteral(template) => template.expressions.is_empty(),
        _ => false,
    }
}

/// The word `word` in `source`, not inside a longer identifier.
fn word_mentions(source: &str, word: &str) -> usize {
    source
        .match_indices(word)
        .filter(|(index, matched)| word_at(source, *index, matched.len()))
        .count()
}

/// Text after skipping whitespace, `/* */` comments and `//` line comments.
fn skip_trivia(mut text: &str) -> &str {
    loop {
        text = text.trim_start();
        if let Some(inner) = text.strip_prefix("//") {
            text = inner
                .split_once(['\n', '\r', '\u{2028}', '\u{2029}'])
                .map_or("", |(_, after)| after);
        } else if let Some((_, after)) = text
            .strip_prefix("/*")
            .and_then(|inner| inner.split_once("*/"))
        {
            text = after;
        } else {
            return text;
        }
    }
}

/// `true` when `expect` at `index_after_expect` is followed, after trivia,
/// by `(` or `.` (a call or member access on the runner binding).
fn expect_mention_reaches_runner(source: &str, index_after_expect: usize) -> bool {
    let rest = skip_trivia(source.get(index_after_expect..).unwrap_or_default());
    rest.starts_with('(') || rest.starts_with('.')
}

/// `true` when a `\u` identifier escape outside strings and comments decodes
/// to a name the plain-text route scan must not miss (`extend`, `expect`,
/// `eval`, `Object`, or a [`GLOBAL_ROOTS`] spelling).
fn unicode_escape_hides_routing_name(source: &str) -> bool {
    if !source.contains("\\u") {
        return false;
    }
    let masked = ts_mask_literals_and_comments(source);
    let mut index = 0;
    while let Some(at) = masked[index..].find("\\u") {
        let start = index + at;
        if let Some(name) = decoded_identifier_at_escape(&masked, start)
            && routing_name_hidden_by_unicode(&name)
        {
            return true;
        }
        index = start + 2;
    }
    false
}

fn routing_name_hidden_by_unicode(name: &str) -> bool {
    name == "extend"
        || name == "eval"
        || name == "expect"
        || name == "Object"
        || name == "global"
        || GLOBAL_ROOTS.contains(&name)
}

/// The identifier containing a `\u` escape at `escape_at` (which must point at `\`).
fn decoded_identifier_at_escape(text: &str, escape_at: usize) -> Option<String> {
    let mut start = escape_at;
    while start > 0 {
        let prev = text[..start].chars().next_back()?;
        if !is_identifier_char(prev) {
            break;
        }
        start -= prev.len_utf8();
    }
    let mut name = String::new();
    let mut index = start;
    while index < text.len() {
        if text.as_bytes().get(index) == Some(&b'\\')
            && text.as_bytes().get(index + 1) == Some(&b'u')
        {
            let (ch, next) = decode_unicode_escape(text, index)?;
            name.push(ch);
            index = next;
            continue;
        }
        let ch = text[index..].chars().next()?;
        if !is_identifier_char(ch) {
            break;
        }
        name.push(ch);
        index += ch.len_utf8();
    }
    (!name.is_empty()).then_some(name)
}

fn decode_unicode_escape(text: &str, start: usize) -> Option<(char, usize)> {
    let rest = text.get(start..)?;
    let hex = rest.strip_prefix("\\u")?;
    let (value, end) = if hex.starts_with('{') {
        let inner = hex.get(1..)?.split_once('}')?;
        let code = u32::from_str_radix(inner.0, 16).ok()?;
        (code, 3 + inner.0.len())
    } else {
        let digits = hex.get(..4)?;
        let code = u16::from_str_radix(digits, 16).ok()?;
        (u32::from(code), 6)
    };
    char::from_u32(value).map(|ch| (ch, start + end))
}

fn is_identifier_char(ch: char) -> bool {
    crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '$')
}

/// `true` when `source[index..index + len]` is not inside a longer
/// identifier.
fn word_at(source: &str, index: usize, len: usize) -> bool {
    let is_identifier = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$';
    let before = source
        .get(..index)
        .and_then(|text| text.chars().next_back());
    let after = source
        .get(index + len..)
        .and_then(|text| text.chars().next());
    !before.is_some_and(is_identifier) && !after.is_some_and(is_identifier)
}

fn conjunction_terms<'s, 'a>(expression: &'s Expression<'a>, terms: &mut Vec<&'s Expression<'a>>) {
    match expression.get_inner_expression() {
        Expression::LogicalExpression(logical) if logical.operator == LogicalOperator::And => {
            conjunction_terms(&logical.left, terms);
            conjunction_terms(&logical.right, terms);
        }
        inner => terms.push(inner),
    }
}

fn is_strict_equality(term: &Expression<'_>, received: &str, expected: &str) -> bool {
    let is_name = |expression: &Expression<'_>, name: &str| matches!(expression.get_inner_expression(), Expression::Identifier(identifier) if identifier.name == name);
    let Expression::BinaryExpression(binary) = term else {
        return false;
    };
    binary.operator == BinaryOperator::StrictEquality
        && ((is_name(&binary.left, received) && is_name(&binary.right, expected))
            || (is_name(&binary.left, expected) && is_name(&binary.right, received)))
}

/// `true` unless `expression` is built only from names, literals, member
/// reads, calls and operators. Rebinding a parameter needs an assignment,
/// an update, a nested function or class (a `for (r of ...)` loop or a
/// static block), or the names `eval` and `arguments`; every one of them,
/// and any form not listed, refuses. A call to a function declared
/// elsewhere cannot rebind the matcher's parameters.
fn may_write(expression: &Expression<'_>) -> bool {
    let argument = |argument: &oxc_ast::ast::Argument<'_>| match argument {
        oxc_ast::ast::Argument::SpreadElement(spread) => may_write(&spread.argument),
        other => other.as_expression().is_none_or(may_write),
    };
    match expression.get_inner_expression() {
        // `eval` is refused for the whole file (`GLOBAL_ROOTS`).
        Expression::Identifier(identifier) => identifier.name == "arguments",
        Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::RegExpLiteral(_)
        | Expression::StringLiteral(_) => false,
        Expression::TemplateLiteral(template) => template.expressions.iter().any(may_write),
        Expression::StaticMemberExpression(member) => may_write(&member.object),
        Expression::ComputedMemberExpression(member) => {
            may_write(&member.object) || may_write(&member.expression)
        }
        Expression::CallExpression(call) => {
            may_write(&call.callee) || call.arguments.iter().any(argument)
        }
        Expression::BinaryExpression(binary) => may_write(&binary.left) || may_write(&binary.right),
        Expression::LogicalExpression(logical) => {
            may_write(&logical.left) || may_write(&logical.right)
        }
        Expression::UnaryExpression(unary) => may_write(&unary.argument),
        Expression::ConditionalExpression(conditional) => {
            may_write(&conditional.test)
                || may_write(&conditional.consequent)
                || may_write(&conditional.alternate)
        }
        Expression::SequenceExpression(sequence) => sequence.expressions.iter().any(may_write),
        _ => true,
    }
}
