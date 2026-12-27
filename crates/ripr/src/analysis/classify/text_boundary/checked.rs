//! Which arguments of an owner's calls a test checks the result of.
//!
//! A call counts when it stands in a compared operand of a real `assert!`,
//! `assert_eq!` or `assert_ne!`, or in the one `let` whose name such an
//! operand reads. A call nothing checks has a clearer gap: the assertion.

use crate::analysis::classify::activation::test_may_be_ignored;
use crate::analysis::rust_index::{FunctionSummary, TestSummary};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use crate::domain::OracleStrength;
use ra_ap_syntax::{
    AstNode, NodeOrToken, SyntaxKind, SyntaxNode, SyntaxToken, T,
    ast::{self, HasName},
};
use std::collections::{BTreeSet, HashMap};

/// The text of what each checked call of `owner` in `test` passes to
/// `parameter`. `None` when the owner's signature or the test is not read,
/// or the test may not run.
pub(super) fn checked_arguments(
    test: &TestSummary,
    owner: &FunctionSummary,
    parameter: &str,
) -> Option<Vec<String>> {
    if test_may_be_ignored(test) {
        return None;
    }
    let call = Call::of(owner, parameter)?;
    let mut found = Vec::new();
    let mut read = BTreeSet::new();
    let assertions = test
        .assertions
        .iter()
        .filter(|assertion| {
            !matches!(
                assertion.strength,
                OracleStrength::Smoke | OracleStrength::None
            )
        })
        .map(|assertion| (assertion.line, assertion.text.as_str()))
        .collect::<BTreeSet<_>>();
    for (_, assertion) in assertions {
        for token in compared_tokens(assertion) {
            if token.text() == call.owner {
                found.extend(call.argument(&token));
            } else if reads_value(&token) {
                read.insert(token.text().to_string());
            }
        }
    }
    let body = parse_clean_source_file_memoized(test.body.as_str())?;
    let body = body.tree().syntax().clone();
    let mut bound = HashMap::<String, usize>::new();
    for name in body.descendants().filter_map(ast::IdentPat::cast) {
        *bound.entry(name.name()?.text().to_string()).or_default() += 1;
    }
    for statement in body.descendants().filter_map(ast::LetStmt::cast) {
        let Some(ast::Pat::IdentPat(pattern)) = statement.pat() else {
            continue;
        };
        let name = pattern.name()?.text().to_string();
        // Another binding or a later assignment may give another value.
        if pattern.mut_token().is_some() || bound.get(&name) != Some(&1) || !read.contains(&name) {
            continue;
        }
        let Some(value) = statement.initializer() else {
            continue;
        };
        found.extend(
            identifiers(value.syntax())
                .filter(|token| token.text() == call.owner)
                .filter(|token| reaches_result(token, value.syntax()))
                .filter_map(|token| call.argument(&token)),
        );
    }
    // Calls are told apart by name, form and argument, not by receiver. When
    // one call with this argument is unchecked, it may be the owner's.
    let plain = |text: &str| text.split_whitespace().collect::<String>();
    let count = |arguments: &[String]| {
        let mut counts = HashMap::<String, usize>::new();
        for argument in arguments {
            *counts.entry(plain(argument)).or_default() += 1;
        }
        counts
    };
    let written = identifiers(&body)
        .filter(|token| token.text() == call.owner)
        .filter_map(|token| call.argument(&token))
        .collect::<Vec<_>>();
    let (written, checked) = (count(&written), count(&found));
    found.retain(|argument| {
        let argument = plain(argument);
        written.get(&argument) == checked.get(&argument)
    });
    Some(found)
}

/// How a call of the owner is written.
struct Call<'a> {
    owner: &'a str,
    method: bool,
    /// How many arguments it takes, and which one is the text.
    arity: usize,
    at: usize,
}

impl<'a> Call<'a> {
    fn of(owner: &'a FunctionSummary, parameter: &str) -> Option<Self> {
        let parse = parse_clean_source_file_memoized(owner.body.as_str())?;
        let list = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?
            .param_list()?;
        let names = list
            .params()
            .map(|param| match param.pat() {
                Some(ast::Pat::IdentPat(name)) => name.name().map(|name| name.text().to_string()),
                _ => None,
            })
            .collect::<Vec<_>>();
        Some(Call {
            owner: &owner.name,
            method: list.self_param().is_some(),
            arity: names.len(),
            at: names
                .iter()
                .position(|name| name.as_deref() == Some(parameter))?,
        })
    }

    /// The text argument of the call whose callee is `name`. The operands of
    /// a macro are plain tokens, so both forms are read by their commas.
    fn argument(&self, name: &SyntaxToken) -> Option<String> {
        let before = beside(name, SyntaxToken::prev_token);
        if before.is_some_and(|token| token.kind() == T![.]) != self.method {
            return None;
        }
        let open = beside(name, SyntaxToken::next_token)
            .filter(|token| token.kind() == SyntaxKind::L_PAREN)?;
        let mut arguments = operands(&open.parent()?)
            .into_iter()
            .map(|operand| operand.iter().map(ToString::to_string).collect::<String>())
            .collect::<Vec<_>>();
        if arguments.last().is_some_and(|last| last.trim().is_empty()) {
            arguments.pop();
        }
        (arguments.len() == self.arity).then(|| arguments.swap_remove(self.at))
    }
}

type Element = NodeOrToken<SyntaxNode, SyntaxToken>;

/// What stands between the commas of a bracketed list.
fn operands(list: &SyntaxNode) -> Vec<Vec<Element>> {
    let mut found = vec![Vec::new()];
    let inner = list.children_with_tokens().skip(1);
    for element in inner {
        match element.kind() {
            SyntaxKind::COMMA => found.push(Vec::new()),
            SyntaxKind::R_PAREN | SyntaxKind::R_BRACK | SyntaxKind::R_CURLY => {}
            _ => {
                if let Some(operand) = found.last_mut() {
                    operand.push(element);
                }
            }
        }
    }
    found
}

/// The identifiers in the operands the assertion compares, not those in its
/// message or in another macro, which may do anything with them.
fn compared_tokens(assertion: &str) -> Vec<SyntaxToken> {
    let parse = parse_clean_source_file_memoized(&format!("fn ripr_check() {{\n{assertion};\n}}"));
    let Some(call) = parse.and_then(|parse| {
        parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::MacroCall::cast)
    }) else {
        return Vec::new();
    };
    let compared = match call.path().map(|path| path.syntax().text().to_string()) {
        Some(name) if name == "assert" => 1,
        Some(name) if name == "assert_eq" || name == "assert_ne" => 2,
        _ => return Vec::new(),
    };
    let Some(tree) = call.token_tree() else {
        return Vec::new();
    };
    operands(tree.syntax())
        .into_iter()
        .take(compared)
        .flatten()
        .flat_map(|element| match element {
            NodeOrToken::Node(node) => identifiers(&node).collect(),
            NodeOrToken::Token(token) if token.kind() == SyntaxKind::IDENT => vec![token],
            NodeOrToken::Token(_) => Vec::new(),
        })
        .filter(|token| reaches_result(token, tree.syntax()))
        .collect()
}

/// Whether what `token` gives may reach the value of `whole`. It may not
/// when it is one of several arguments of another call, in another macro, in
/// a statement of a block, or in a tuple or array one element is taken from.
fn reaches_result(token: &SyntaxToken, whole: &SyntaxNode) -> bool {
    token
        .parent_ancestors()
        .take_while(|node| node != whole)
        .chain(
            ast::Expr::can_cast(whole.kind())
                .then(|| whole.clone())
                .filter(|whole| whole.first_token().as_ref() != Some(token)),
        )
        .filter(|node| {
            node.first_token().is_some_and(|open| {
                matches!(
                    open.kind(),
                    SyntaxKind::L_PAREN | SyntaxKind::L_BRACK | SyntaxKind::L_CURLY
                )
            })
        })
        .all(|group| {
            let holds = |kind| {
                group
                    .children_with_tokens()
                    .any(|element| element.kind() == kind)
            };
            let before = group
                .first_token()
                .and_then(|open| beside(&open, SyntaxToken::prev_token));
            let after = group
                .last_token()
                .and_then(|close| beside(&close, SyntaxToken::next_token))
                .map(|token| token.kind());
            // `!(a == b)` negates; `name!(..)` is a macro.
            let in_macro = before
                .as_ref()
                .filter(|token| token.kind() == T![!])
                .and_then(|bang| beside(bang, SyntaxToken::prev_token))
                .filter(|name| name.kind() == SyntaxKind::IDENT);
            if let Some(name) = in_macro {
                return name.text() == "matches";
            }
            let of_call = before.is_some_and(|token| token.kind() == SyntaxKind::IDENT);
            let taken_from = matches!(after, Some(T![.] | SyntaxKind::L_BRACK));
            !holds(SyntaxKind::SEMICOLON)
                && !ast::StmtList::can_cast(group.kind())
                && !(holds(SyntaxKind::COMMA) && (of_call || taken_from))
        })
}

/// Whether `token` reads a variable: not a field, a method, a path segment,
/// a call, a field label or a closure parameter.
fn reads_value(token: &SyntaxToken) -> bool {
    let kind = |step| beside(token, step).map(|token| token.kind());
    !matches!(
        kind(SyntaxToken::prev_token),
        Some(T![.] | T![:] | T![::] | T![|])
    ) && !matches!(
        kind(SyntaxToken::next_token),
        Some(SyntaxKind::L_PAREN | T![:] | T![::] | T![!] | T![|])
    )
}

fn identifiers(node: &SyntaxNode) -> impl Iterator<Item = SyntaxToken> {
    node.descendants_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .filter(|token| token.kind() == SyntaxKind::IDENT)
}

/// The nearest token in one direction that is not blank or a comment.
fn beside(
    token: &SyntaxToken,
    step: fn(&SyntaxToken) -> Option<SyntaxToken>,
) -> Option<SyntaxToken> {
    let mut next = step(token);
    while let Some(blank) = next.as_ref().filter(|token| token.kind().is_trivia()) {
        next = step(blank);
    }
    next
}
