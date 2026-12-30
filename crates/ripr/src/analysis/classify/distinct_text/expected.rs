//! The texts a test requires, read from checks that always run.

use super::sources::completes;
use super::{OwnerPinSyntax, fixed_runs, words};
use crate::analysis::classify::owner_pin::AssertionRefusal;
use crate::analysis::extract::{mask_comments_and_strings, string_literal_spans};
use crate::analysis::facts::TestSummary;
use crate::analysis::facts::cfg_predicates::attribute_test_build_availability;
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::{AssertionContextRefusal, parse_clean_source_file};
use ra_ap_syntax::ast::{self, HasArgList, HasAttrs, HasLoopBody, HasModuleItem, HasName};
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode};
use std::ops::Range;

/// One text a check requires.
#[derive(Clone, Debug)]
pub(super) struct Expected {
    /// The source between the quotes.
    pub(super) content: String,
    /// The check compares the whole value, not a part of it.
    pub(super) whole: bool,
    pub(super) assertion: String,
    /// The bytes of the test's body that hold the expected side; `None` for an
    /// attribute that stands outside them.
    span: Option<Range<usize>>,
}

/// The names that may stand around a literal on the expected side: they build
/// a string or a standard wrapper and bring no text of their own.
const PLAIN_NAMES: [&str; 11] = [
    "Some",
    "Ok",
    "Err",
    "String",
    "from",
    "to_string",
    "to_owned",
    "as_str",
    "r",
    "vec",
    "str",
];

/// `predicates` functions that require the text they are given.
const PREDICATE_NAMES: [&str; 12] = [
    "predicate",
    "predicates",
    "prelude",
    "str",
    "contains",
    "starts_with",
    "ends_with",
    "diff",
    "eq",
    "trim",
    "normalize",
    "r",
];

/// insta's macros that compare a value with an inline `@".."` snapshot.
const SNAPSHOT_MACROS: [&str; 6] = [
    "assert_snapshot",
    "assert_debug_snapshot",
    "assert_yaml_snapshot",
    "assert_json_snapshot",
    "assert_compact_json_snapshot",
    "assert_toml_snapshot",
];

/// Names that end a test early or run it another way.
const STOPPING_NAMES: [&str; 11] = [
    "break",
    "continue",
    "return",
    "exit",
    "skip",
    "catch_unwind",
    "should_skip",
    "with_settings",
    "bind",
    "add_filter",
    "set_snapshot_path",
];

/// Every text `test` requires, or `None` when ripr cannot read that its checks
/// run.
pub(super) fn expected_texts(
    test: &TestSummary,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> Option<Vec<Expected>> {
    let panics = should_panic_text(test);
    if !test
        .attrs
        .iter()
        .all(|attr| runs_the_test(attr) || (panics.is_some() && is_should_panic(attr)))
    {
        return None;
    }
    let files = index.files();
    let facts = files.get(&test.file)?;
    if facts.used_lexical_fallback
        || facts
            .role_provenance
            .edges
            .iter()
            .any(|edge| edge.block_level)
        || !always_built(&facts.source, test)
    {
        return None;
    }
    let mut found = Vec::new();
    if let Some((content, attribute)) = panics {
        // Any other failure of the test has another text.
        let span = test
            .body
            .find(&attribute)
            .map(|start| start..start + attribute.len());
        found.push(Expected {
            content,
            whole: false,
            assertion: attribute,
            span,
        });
    } else {
        let body = test.body.as_str();
        let parse = parse_clean_source_file(body)?;
        let function = parse.tree().items().find_map(|item| match item {
            ast::Item::Fn(function) => Some(function),
            _ => None,
        })?;
        for statement in unconditional_statements(&function)? {
            read_statement(&statement, &facts.source, body, &mut found);
        }
    }
    let read = found.into_iter().filter(|check| {
        let mut oracles = test
            .assertions
            .iter()
            .filter(|oracle| same_call(&oracle.text, &check.assertion))
            .peekable();
        // The index leaves out a macro it cannot tell from a local one, so an
        // `assert!` without an oracle is not read.
        (oracles.peek().is_some() || !check.assertion.starts_with("assert"))
            && oracles.all(|oracle| {
                syntax
                    .refusal(test, oracle, index)
                    .is_none_or(|refusal| only_unread(&refusal))
            })
    });
    // The report names the check as the index wrote it.
    let named = read.map(|check| {
        let indexed = test
            .assertions
            .iter()
            .find(|oracle| same_call(&oracle.text, &check.assertion))
            .or_else(|| {
                test.assertions
                    .iter()
                    .find(|oracle| oracle.text.contains(&check.content))
            });
        Expected {
            assertion: indexed.map_or(check.assertion, |oracle| oracle.text.clone()),
            ..check
        }
    });
    Some(named.collect())
}

/// Whether `text` stands in `test` only where a check expects it, and no other
/// string of the test holds a part a template completes.
pub(super) fn stands_only_in_checks(test: &TestSummary, checks: &[Expected], text: &str) -> bool {
    let body = test.body.as_str();
    let expected = |at: usize| {
        checks
            .iter()
            .filter_map(|check| check.span.as_ref())
            .any(|span| span.contains(&at))
    };
    let in_attributes = should_panic_text(test).is_some();
    // What the test itself brings, in any case and joined in any way: words
    // that `join`, `replace` or a derived name could turn into the text.
    let brought: String = string_literal_spans(body)
        .into_iter()
        .filter(|(open, _, _)| !expected(*open))
        .flat_map(|(open, close, _)| body[open + 1..close].chars())
        .filter(|character| character.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    let left = words(text).filter(|word| !brought.contains(&word.to_lowercase()));
    left.take(2).count() == 2
        && body.match_indices(text).all(|(at, _)| expected(at))
        && (in_attributes || !super::holds(&test.attrs, text))
        && string_literal_spans(body)
            .into_iter()
            .filter(|(open, _, _)| !expected(*open))
            .flat_map(|(open, close, _)| fixed_runs(&body[open + 1..close]))
            .filter(|run| words(run).nth(1).is_some())
            .all(|run| !completes(run, text))
}

/// The shared gate has no reading for async tests, a `should_panic` test or a
/// snapshot macro; this module reads those itself. Any other refusal says the
/// check may not run, or may be another macro.
fn only_unread(refusal: &AssertionRefusal) -> bool {
    match refusal {
        AssertionRefusal::Syntax(AssertionContextRefusal::AsyncTest) => true,
        AssertionRefusal::Syntax(AssertionContextRefusal::TestAttribute(attr)) => {
            runs_the_test(attr) || is_should_panic(attr)
        }
        AssertionRefusal::Syntax(AssertionContextRefusal::UnreadMacro(path)) => {
            SNAPSHOT_MACROS.contains(&last_segment(path))
        }
        _ => false,
    }
}

fn last_segment(path: &str) -> &str {
    path.trim_end_matches('!')
        .rsplit("::")
        .next()
        .unwrap_or(path)
        .trim()
}

/// `#[test]`, an async runtime's own `test`, and attributes that change
/// nothing about the run.
fn runs_the_test(attribute: &str) -> bool {
    let compact = squeezed(attribute);
    let Some(inner) = compact
        .strip_prefix("#[")
        .and_then(|rest| rest.strip_suffix(']'))
    else {
        return false;
    };
    let path = inner.split(['(', '=']).next().unwrap_or(inner);
    matches!(
        path,
        "test"
            | "tokio::test"
            | "async_std::test"
            | "test_log::test"
            | "allow"
            | "expect"
            | "doc"
            | "serial"
            | "serial_test::serial"
    )
}

fn is_should_panic(attribute: &str) -> bool {
    squeezed(attribute).starts_with("#[should_panic")
}

/// The text and the attribute of a `#[should_panic(expected = "..")]` test.
fn should_panic_text(test: &TestSummary) -> Option<(String, String)> {
    let attribute = test.attrs.iter().find(|attr| is_should_panic(attr))?;
    let spans = string_literal_spans(attribute);
    let [(open, close, _)] = spans.as_slice() else {
        return None;
    };
    Some((
        attribute[open + 1..*close].to_string(),
        attribute.trim().to_string(),
    ))
}

/// The index keeps the `;` of a statement.
fn same_call(oracle: &str, assertion: &str) -> bool {
    squeezed(oracle).trim_end_matches(';') == squeezed(assertion).trim_end_matches(';')
}

fn squeezed(text: &str) -> String {
    text.chars()
        .filter(|character| !character.is_whitespace())
        .collect()
}

/// Whether every build of the tests holds `test`: no `cfg` that a test
/// build may leave out on the file or on a module around it, and no macro or function between.
fn always_built(source: &str, test: &TestSummary) -> bool {
    let Some(parse) = parse_clean_source_file(source) else {
        return false;
    };
    let file = parse.tree();
    let mut found = file
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            function
                .name()
                .is_some_and(|name| name.text() == test.name.as_str())
        })
        .filter(|function| {
            let range = function.syntax().text_range();
            let first = super::line_at(source, usize::from(range.start()));
            let last = super::line_at(source, usize::from(range.end()));
            (first..=last).contains(&test.start_line)
        });
    let (Some(function), None) = (found.next(), found.next()) else {
        return false;
    };
    let gates = |attribute: &ast::Attr| {
        let text = squeezed(&attribute.syntax().text().to_string());
        text.contains("cfg")
            && attribute_test_build_availability(&text) != Some(true)
            && !text.starts_with("#![cfg_attr(docsrs")
    };
    if file.attrs().any(|attribute| gates(&attribute)) {
        return false;
    }
    function
        .syntax()
        .ancestors()
        .skip(1)
        .all(|around| match around.kind() {
            SyntaxKind::SOURCE_FILE | SyntaxKind::ITEM_LIST => true,
            SyntaxKind::MODULE => ast::Module::cast(around)
                .is_some_and(|module| !module.attrs().any(|attribute| gates(&attribute))),
            _ => false,
        })
}

/// The statements of the body that run whenever the test passes: those before
/// anything that could leave it early.
fn unconditional_statements(function: &ast::Fn) -> Option<Vec<SyntaxNode>> {
    let mut read = Vec::new();
    add_statements(&function.body()?.stmt_list()?, &mut read).then_some(read)
}

/// `false` when an attribute stands in `list`.
fn add_statements(list: &ast::StmtList, read: &mut Vec<SyntaxNode>) -> bool {
    for statement in list.syntax().children() {
        if statement.kind() == SyntaxKind::ATTR {
            return false;
        }
        let code = mask_comments_and_strings(&statement.text().to_string());
        if words(&code).any(|word| STOPPING_NAMES.contains(&word)) || code.contains("#[") {
            break;
        }
        match body_of_a_filled_loop(&statement) {
            Some(body) => {
                if !add_statements(&body, read) {
                    return false;
                }
            }
            None => read.push(statement),
        }
    }
    true
}

/// The body of `for case in ["a", "b"] { .. }`, which runs at least once.
fn body_of_a_filled_loop(statement: &SyntaxNode) -> Option<ast::StmtList> {
    let expression = match ast::ExprStmt::cast(statement.clone()) {
        Some(statement) => statement.expr()?,
        None => ast::Expr::cast(statement.clone())?,
    };
    let ast::Expr::ForExpr(looped) = expression else {
        return None;
    };
    let values = match looped.iterable()? {
        ast::Expr::RefExpr(lent) => lent.expr()?,
        values => values,
    };
    let ast::Expr::ArrayExpr(values) = values else {
        return None;
    };
    (values.semicolon_token().is_none() && values.exprs().next().is_some())
        .then(|| looped.loop_body()?.stmt_list())
        .flatten()
}

fn read_statement(statement: &SyntaxNode, source: &str, body: &str, found: &mut Vec<Expected>) {
    let expression = match statement.kind() {
        SyntaxKind::EXPR_STMT => ast::ExprStmt::cast(statement.clone()).and_then(|it| it.expr()),
        SyntaxKind::LET_STMT => {
            ast::LetStmt::cast(statement.clone()).and_then(|it| it.initializer())
        }
        _ => ast::Expr::cast(statement.clone()),
    };
    match expression {
        Some(ast::Expr::MacroExpr(call)) => {
            if let Some(call) = call.macro_call() {
                read_macro(&call, source, body, found);
            }
        }
        Some(ast::Expr::MethodCallExpr(call)) if source.contains("assert_cmd") => {
            read_program_output(&call, body, found);
        }
        _ => {}
    }
}

fn read_macro(call: &ast::MacroCall, source: &str, body: &str, found: &mut Vec<Expected>) {
    let Some((path, tokens)) = call.path().zip(call.token_tree()) else {
        return;
    };
    let path = squeezed(&path.syntax().text().to_string());
    let name = last_segment(&path);
    let assertion = call.syntax().text().to_string();
    let arguments = arguments(&tokens);
    let text = |range: &Range<usize>| body.get(range.clone()).unwrap_or_default();
    let mut push = |range: Range<usize>, whole: bool| {
        for (open, close, _) in string_literal_spans(body.get(range.clone()).unwrap_or_default()) {
            found.push(Expected {
                content: body[range.start + open + 1..range.start + close].to_string(),
                whole,
                assertion: assertion.clone(),
                span: Some(range.clone()),
            });
        }
    };
    match name {
        "assert_eq" => {
            let [left, right, ..] = arguments.as_slice() else {
                return;
            };
            match (is_plain_text(text(left)), is_plain_text(text(right))) {
                (true, false) => push(left.clone(), true),
                (false, true) => push(right.clone(), true),
                _ => {}
            }
        }
        "assert" => {
            if let Some(condition) = arguments.first() {
                read_condition(condition, body, &mut push);
            }
        }
        _ if SNAPSHOT_MACROS.contains(&name)
            && (path.starts_with("insta::") || imports_insta(source, name)) =>
        {
            if let Some(last) = arguments.last()
                && arguments.len() > 1
                && text(last).trim_start().starts_with('@')
            {
                push(last.clone(), true);
            }
        }
        _ => {}
    }
}

/// `value.contains("text")` and its kind, joined with `&&` only.
fn read_condition(condition: &Range<usize>, body: &str, push: &mut impl FnMut(Range<usize>, bool)) {
    let before = "fn condition() { ";
    let text = &body[condition.clone()];
    let Some(parse) = parse_clean_source_file(&format!("{before}{text} }}")) else {
        return;
    };
    let Some(expression) = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::StmtList::cast)
        .and_then(|list| list.tail_expr())
    else {
        return;
    };
    let place = |node: &SyntaxNode| {
        let range = node.text_range();
        let start = usize::from(range.start()) - before.len() + condition.start;
        start..start + usize::from(range.len())
    };
    let mut open = vec![expression];
    while let Some(expression) = open.pop() {
        match expression {
            ast::Expr::ParenExpr(inner) => open.extend(inner.expr()),
            ast::Expr::BinExpr(both) => match both.op_kind() {
                Some(ast::BinaryOp::LogicOp(ast::LogicOp::And)) => {
                    open.extend(both.lhs());
                    open.extend(both.rhs());
                }
                Some(ast::BinaryOp::CmpOp(ast::CmpOp::Eq { negated: false })) => {
                    let sides = both.lhs().zip(both.rhs()).map(|(left, right)| {
                        [left, right].map(|side| {
                            let plain = is_plain_text(&side.syntax().text().to_string());
                            (plain, place(side.syntax()))
                        })
                    });
                    match sides {
                        Some([(true, range), (false, _)] | [(false, _), (true, range)]) => {
                            push(range, true);
                        }
                        _ => {}
                    }
                }
                _ => {}
            },
            ast::Expr::MethodCallExpr(call) => {
                let asks_for_text = call.name_ref().is_some_and(|name| {
                    matches!(&*name.text(), "contains" | "starts_with" | "ends_with")
                });
                let argument = sole_argument(&call);
                if let Some(argument) = argument.filter(|argument| {
                    asks_for_text && is_plain_text(&argument.syntax().text().to_string())
                }) {
                    push(place(argument.syntax()), false);
                }
            }
            _ => {}
        }
    }
}

/// `command.assert().stderr("text")` of `assert_cmd`: every `.stdout(..)` and
/// `.stderr(..)` of the chain after its `.assert()`.
fn read_program_output(call: &ast::MethodCallExpr, body: &str, found: &mut Vec<Expected>) {
    let mut outputs = Vec::new();
    let mut asserted = false;
    let mut next = Some(call.clone());
    while let Some(call) = next {
        let name = call.name_ref().map(|name| name.text().to_string());
        let argument = sole_argument(&call);
        match (name.as_deref(), argument) {
            (Some("stdout" | "stderr"), Some(argument)) => outputs.push(argument),
            (Some("assert"), None) => {
                asserted = true;
                break;
            }
            _ => {}
        }
        next = match call.receiver() {
            Some(ast::Expr::MethodCallExpr(receiver)) => Some(receiver),
            _ => None,
        };
    }
    if !asserted {
        return;
    }
    for argument in outputs {
        let text = argument.syntax().text().to_string();
        let code = mask_comments_and_strings(&text);
        let whole = is_plain_text(&text);
        if !whole && !words(&code).all(|word| PREDICATE_NAMES.contains(&word)) {
            continue;
        }
        let range = argument.syntax().text_range();
        let span = usize::from(range.start())..usize::from(range.end());
        for (open, close, _) in string_literal_spans(&body[span.clone()]) {
            found.push(Expected {
                content: body[span.start + open + 1..span.start + close].to_string(),
                whole,
                assertion: format!(".assert()..({text})"),
                span: Some(span.clone()),
            });
        }
    }
}

fn sole_argument(call: &ast::MethodCallExpr) -> Option<ast::Expr> {
    let mut arguments = call.arg_list()?.args();
    let first = arguments.next()?;
    arguments.next().is_none().then_some(first)
}

/// Whether `text` is string literals and nothing that computes: only the names
/// in [`PLAIN_NAMES`] stand around them.
fn is_plain_text(text: &str) -> bool {
    let code = mask_comments_and_strings(text);
    !string_literal_spans(text).is_empty()
        && !code.contains(['+', '!', '{', '|'])
        && words(&code).all(|word| PLAIN_NAMES.contains(&word))
}

/// The byte ranges of a macro call's arguments, split at its own commas.
fn arguments(tokens: &ast::TokenTree) -> Vec<Range<usize>> {
    let whole = tokens.syntax().text_range();
    let mut start = usize::from(whole.start()) + 1;
    let end = usize::from(whole.end()).saturating_sub(1);
    let mut found = Vec::new();
    for token in tokens
        .syntax()
        .children_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == SyntaxKind::COMMA)
    {
        let at = usize::from(token.text_range().start());
        found.push(start..at);
        start = at + 1;
    }
    found.push(start..end.max(start));
    // A trailing comma leaves nothing behind it.
    let source = tokens.syntax().text().to_string();
    let first = usize::from(whole.start());
    found.retain(|range| {
        source
            .get(range.start - first..range.end - first)
            .is_some_and(|text| !text.trim().is_empty())
    });
    found
}

/// Whether `source` imports `name` from insta, by name or by glob.
fn imports_insta(source: &str, name: &str) -> bool {
    !source.contains(&format!("macro_rules! {name}"))
        && source.split("use insta::").skip(1).any(|rest| {
            let names = rest.split(';').next().unwrap_or(rest);
            names.trim() == "*" || words(names).any(|word| word == name)
        })
}
