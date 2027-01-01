//! #6649: an assertion on the parameter of a local closure or nested `fn`
//! that the test always calls with the owner's result:
//!
//! ```text
//! let check = |status: Status| {
//!     assert_eq!(status, Status::Complete(5));
//! };
//! check(header(&[1, 3, 0, 0, 0]));
//! ```
//!
//! The parameter holds exactly what the call passes, so the assertion pins
//! the owner call's result and joins the lent selections when that call's
//! input selects the arm. This is also the shape a `macro_rules!` test
//! generator with a closure callback expands to.
//!
//! Everything else refuses. The closure or `fn` is a statement of the test's
//! own top-level block, and its name appears only where it is defined and in
//! top-level `name(argument);` calls. A closure is called only after its
//! `let`; a nested `fn` is hoisted and may be called before its item.
//!
//! Nothing that runs may leave the test or never return. Only an inert
//! expression (see `is_inert`) is accepted in a `let` initializer before a
//! call, in any assertion's operands, and as a call's argument, which may also
//! be the owner call over inert inputs. Before a call stand only such `let`s,
//! items, assertions and other such calls; the closure body holds only such
//! assertions.

#[cfg(feature = "lang-rust")]
use super::split_top_level_arguments;
use super::{ArmSelection, ArmSelector, owner_calls_in, whole_word_offsets};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::rust_index::TestSummary;

impl ArmSelector {
    /// Keeps each related test's assertion that reads this arm's result
    /// through an always-called local closure or nested `fn`.
    pub(in crate::analysis) fn with_called_closures<'a>(
        mut self,
        tests: impl IntoIterator<Item = &'a TestSummary>,
    ) -> Self {
        for test in tests {
            for assertion in &test.assertions {
                if self.called_closure_selects(test, &assertion.text) {
                    self.lent_selections.insert((
                        test.file.clone(),
                        test.start_line,
                        test.name.clone(),
                        assertion.line,
                        assertion.text.clone(),
                    ));
                }
            }
        }
        self
    }

    fn called_closure_selects(&self, test: &TestSummary, assertion_text: &str) -> bool {
        // A panicking assertion passes a `should_panic` test.
        if test.attrs.iter().any(|attr| attr.contains("should_panic")) {
            return false;
        }
        let Some(operands) = self.exact_operands(assertion_text) else {
            return false;
        };
        let Some(call) = always_called_with(self, &test.body, assertion_text) else {
            return false;
        };
        let [left, right] = operands.map(str::trim);
        let other = match (left == call.parameter, right == call.parameter) {
            (true, false) => right,
            (false, true) => left,
            _ => return false,
        };
        let other = mask_comments_and_strings(other);
        if !whole_word_offsets(&other, &self.owner).is_empty()
            || !whole_word_offsets(&other, &call.parameter).is_empty()
        {
            return false;
        }
        call.arguments.iter().any(|argument| {
            let argument = argument.trim();
            owner_calls_in(argument, &self.owner, self.method, &self.local_roots, None)
                .into_iter()
                .filter(|owner_call| owner_call.span == (0, argument.len()))
                .filter_map(|owner_call| self.call_input_text(&owner_call))
                .any(|input| {
                    !self.input_import_ambiguous(test, &input)
                        && self.judge(&input) == ArmSelection::Selects
                })
        })
    }
}

/// The parameter an assertion's closure or nested `fn` takes, and the
/// argument of each call the test makes to it.
struct CalledWith {
    parameter: String,
    arguments: Vec<String>,
}

#[cfg(not(feature = "lang-rust"))]
fn always_called_with(_arm: &ArmSelector, _body: &str, _assertion: &str) -> Option<CalledWith> {
    None
}

#[cfg(feature = "lang-rust")]
fn always_called_with(arm: &ArmSelector, body: &str, assertion: &str) -> Option<CalledWith> {
    use ra_ap_syntax::{
        AstNode, SyntaxKind, SyntaxNode,
        ast::{self, HasArgList, HasGenericParams, HasName},
    };
    let squeeze = |text: &str| {
        text.chars()
            .filter(|ch| !ch.is_whitespace())
            .collect::<String>()
            .trim_end_matches(';')
            .to_string()
    };
    let plain_name = |pattern: Option<ast::Pat>| match pattern? {
        ast::Pat::IdentPat(pattern)
            if pattern.mut_token().is_none()
                && pattern.ref_token().is_none()
                && pattern.pat().is_none() =>
        {
            Some(pattern.name()?.text().to_string())
        }
        _ => None,
    };
    let is_assert = |node: &SyntaxNode| {
        node.descendants()
            .find_map(ast::MacroCall::cast)
            .and_then(|call| {
                let path = call.path()?.syntax().text().to_string();
                let whole =
                    squeeze(&node.text().to_string()) == squeeze(&call.syntax().text().to_string());
                Some(whole && matches!(path.as_str(), "assert" | "assert_eq" | "assert_ne"))
            })
            .unwrap_or(false)
    };

    let parse = crate::analysis::syntax::parse_clean_source_file(body)?;
    let tree = parse.tree();
    let function = tree.syntax().descendants().find_map(ast::Fn::cast)?;
    let test_block = function.body()?.stmt_list()?;
    // A `cfg`d statement may not run, and a local macro or import may
    // replace `assert_eq!` or a name read here.
    if test_block.syntax().descendants().any(|node| {
        ast::Attr::can_cast(node.kind())
            || ast::MacroRules::can_cast(node.kind())
            || ast::Use::can_cast(node.kind())
    }) {
        return None;
    }
    let wanted = squeeze(assertion);
    let mut matches = test_block
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .filter(|call| squeeze(&call.syntax().text().to_string()) == wanted);
    let asserted = matches.next()?;
    if matches.next().is_some() {
        return None;
    }

    // The innermost closure or `fn` holding the assertion.
    let holder = asserted
        .syntax()
        .ancestors()
        .find(|node| ast::ClosureExpr::can_cast(node.kind()) || ast::Fn::can_cast(node.kind()))?;
    let is_closure = ast::ClosureExpr::can_cast(holder.kind());
    let (name, params, holder_body, definition) =
        if let Some(closure) = ast::ClosureExpr::cast(holder.clone()) {
            let statement = ast::LetStmt::cast(closure.syntax().parent()?)?;
            if closure.async_token().is_some() || statement.let_else().is_some() {
                return None;
            }
            (
                plain_name(statement.pat())?,
                closure.param_list()?,
                closure.body()?.syntax().clone(),
                statement.syntax().clone(),
            )
        } else {
            let nested = ast::Fn::cast(holder)?;
            if nested.async_token().is_some()
                || nested.const_token().is_some()
                || nested.unsafe_token().is_some()
                || nested.generic_param_list().is_some()
            {
                return None;
            }
            (
                nested.name()?.text().to_string(),
                nested.param_list()?,
                nested.body()?.syntax().clone(),
                nested.syntax().clone(),
            )
        };
    if definition.parent().as_ref() != Some(test_block.syntax()) || params.self_param().is_some() {
        return None;
    }
    let mut params = params.params();
    let parameter = plain_name(params.next()?.pat())?;
    if params.next().is_some() {
        return None;
    }

    // Inside the holder the assertion is a statement of its block, which holds
    // only inert assertions, or the whole closure body.
    let inert_assert = |node: &SyntaxNode| {
        is_assert(node)
            && node
                .descendants()
                .find_map(ast::MacroCall::cast)
                .and_then(|call| call.token_tree())
                .is_some_and(|tree| has_inert_operands(&tree.syntax().text().to_string()))
    };
    let direct = |node: &SyntaxNode| squeeze(&node.text().to_string()) == wanted;
    match ast::BlockExpr::cast(holder_body.clone()) {
        Some(block) => {
            if block.syntax().children_with_tokens().any(|child| {
                !matches!(
                    child.kind(),
                    SyntaxKind::STMT_LIST | SyntaxKind::WHITESPACE | SyntaxKind::COMMENT
                )
            }) {
                return None;
            }
            let list = block.stmt_list()?;
            let statements = list
                .statements()
                .map(|statement| statement.syntax().clone())
                .chain(list.tail_expr().map(|tail| tail.syntax().clone()))
                .collect::<Vec<_>>();
            if !statements.iter().any(direct) || !statements.iter().all(inert_assert) {
                return None;
            }
        }
        None if direct(&holder_body) && inert_assert(&holder_body) => {}
        None => return None,
    }

    // Every other mention of the name is a top-level `name(argument)` call
    // that nothing earlier can skip.
    let statements = test_block
        .statements()
        .map(|statement| statement.syntax().clone())
        .chain(test_block.tail_expr().map(|tail| tail.syntax().clone()))
        .collect::<Vec<_>>();
    let mut arguments = Vec::new();
    let mut may_have_left = false;
    let mut defined = false;
    for statement in &statements {
        if *statement == definition {
            defined = true;
            continue;
        }
        let expression = ast::ExprStmt::cast(statement.clone())
            .and_then(|statement| statement.expr())
            .or_else(|| ast::Expr::cast(statement.clone()));
        if let Some(ast::Expr::CallExpr(call)) = expression
            && call
                .expr()
                .is_some_and(|callee| callee.syntax().text() == name.as_str())
        {
            let mut passed = call.arg_list()?.args();
            let argument = passed.next()?;
            let text = argument.syntax().text().to_string();
            // Before a closure's `let`, the name is some other function.
            if passed.next().is_some()
                || (is_closure && !defined)
                || may_have_left
                || !(is_inert(&argument) || is_inert_owner_call(arm, &text))
            {
                return None;
            }
            arguments.push(text);
        } else if let Some(statement) = ast::LetStmt::cast(statement.clone()) {
            // A closure literal runs nothing where it is written.
            may_have_left |= statement.let_else().is_some()
                || statement.initializer().is_some_and(|value| {
                    !(ast::ClosureExpr::can_cast(value.syntax().kind()) || is_inert(&value))
                });
        } else if !inert_assert(statement) {
            // An item runs nothing, unless it is a macro call. Any other
            // statement may leave or never return.
            may_have_left |= !ast::Item::can_cast(statement.kind())
                || ast::MacroCall::can_cast(statement.kind());
        }
    }
    let mentions = test_block
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        // `r#check` is the same name as `check`.
        .filter(|token| {
            token.kind() == SyntaxKind::IDENT && token.text().trim_start_matches("r#") == name
        })
        .count();
    // The definition and each call; anything else passes the closure away,
    // rebinds the name or calls it conditionally.
    (!arguments.is_empty() && mentions == arguments.len() + 1).then_some(CalledWith {
        parameter,
        arguments,
    })
}

/// Whether evaluating `expression` runs no code that could leave the test or
/// never return: a literal, a path, a tuple, array, reference or struct
/// literal of inert parts, or an uppercase constructor over inert arguments.
/// Every other shape (a call, method call, macro, operator, block, branch,
/// loop, `return`, `?`, `break`) may.
#[cfg(feature = "lang-rust")]
fn is_inert(expression: &ra_ap_syntax::ast::Expr) -> bool {
    use ra_ap_syntax::{
        AstNode, SyntaxKind,
        ast::{self, HasArgList},
    };
    let parts_inert = || {
        expression
            .syntax()
            .children()
            .filter_map(ast::Expr::cast)
            .all(|part| is_inert(&part))
    };
    match expression {
        ast::Expr::Literal(_) | ast::Expr::PathExpr(_) => true,
        ast::Expr::ParenExpr(_)
        | ast::Expr::RefExpr(_)
        | ast::Expr::TupleExpr(_)
        | ast::Expr::ArrayExpr(_) => parts_inert(),
        ast::Expr::PrefixExpr(prefix) => {
            prefix
                .syntax()
                .first_token()
                .is_some_and(|token| token.kind() == SyntaxKind::MINUS)
                && matches!(prefix.expr(), Some(ast::Expr::Literal(_)))
        }
        ast::Expr::RecordExpr(record) => record.record_expr_field_list().is_some_and(|list| {
            list.spread().is_none_or(|spread| is_inert(&spread))
                && list
                    .fields()
                    .all(|field| field.expr().is_none_or(|value| is_inert(&value)))
        }),
        ast::Expr::CallExpr(call) => {
            let constructor = matches!(call.expr(), Some(ast::Expr::PathExpr(callee))
                if callee
                    .path()
                    .and_then(|path| path.segment())
                    .and_then(|segment| segment.name_ref())
                    .is_some_and(|name| name.text().starts_with(char::is_uppercase)));
            constructor
                && call
                    .arg_list()
                    .is_some_and(|list| list.args().all(|argument| is_inert(&argument)))
        }
        _ => false,
    }
}

/// [`is_inert`] over one expression's text; text that is not exactly one
/// expression is not inert.
#[cfg(feature = "lang-rust")]
fn is_inert_text(text: &str) -> bool {
    use ra_ap_syntax::{AstNode, ast};
    let text = text.trim();
    crate::analysis::syntax::parse_clean_source_file(&format!("fn f() {{ let _x = {text}; }}"))
        .and_then(|parse| {
            parse
                .tree()
                .syntax()
                .descendants()
                .find_map(ast::LetStmt::cast)?
                .initializer()
        })
        .is_some_and(|value| value.syntax().text() == text && is_inert(&value))
}

/// Whether every comma-separated operand of a macro's delimited token tree,
/// message arguments included, is inert.
#[cfg(feature = "lang-rust")]
fn has_inert_operands(token_tree: &str) -> bool {
    token_tree
        .get(1..token_tree.len().saturating_sub(1))
        .and_then(split_top_level_arguments)
        .is_some_and(|operands| {
            operands
                .iter()
                .all(|operand| operand.trim().is_empty() || is_inert_text(operand))
        })
}

/// Whether `argument` is exactly a direct owner call whose receiver and inputs
/// are inert.
#[cfg(feature = "lang-rust")]
fn is_inert_owner_call(arm: &ArmSelector, argument: &str) -> bool {
    let argument = argument.trim();
    owner_calls_in(argument, &arm.owner, arm.method, &arm.local_roots, None)
        .iter()
        .any(|call| {
            call.span == (0, argument.len())
                && call.receiver.is_none_or(is_inert_text)
                && call.arguments.iter().all(|input| is_inert_text(input))
        })
}
