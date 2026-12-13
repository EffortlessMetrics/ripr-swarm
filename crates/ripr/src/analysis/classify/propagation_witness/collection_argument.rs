//! Exact call-site projection binding for the existing collection observer.

use crate::analysis::classify::OwnerPinSyntax;
use crate::analysis::classify::call_identity::{CallTarget, shared_owner_call_identity};
use crate::analysis::classify::reveal::assertion_comparison_operands;
use crate::analysis::classify::targeted_free_call_reaches_owner;
use crate::analysis::rust_index::{FunctionSummary, OracleFact, RustIndex, TestSummary};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode,
    ast::{self, HasArgList, HasAttrs, HasGenericParams, HasName},
};

#[cfg(test)]
thread_local! {
    static COLLECTION_OWNER_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A narrow extension of the bare collection observer: a sole, unconditional
/// parameter push, called with an exact mutable field projection, followed by
/// an equality on that unchanged projection and an independent literal vec.
/// Aliases, nested execution, unresolved calls and intervening uses fail closed.
pub(in crate::analysis) fn assertion_observes_collection_argument(
    receiver: &str,
    owner: &FunctionSummary,
    index: &RustIndex,
    test: &TestSummary,
    assertion: &OracleFact,
    syntax: &OwnerPinSyntax,
) -> bool {
    observed_projection(receiver, owner, index, test, assertion, syntax).is_some()
}

fn observed_projection(
    receiver: &str,
    owner: &FunctionSummary,
    index: &RustIndex,
    test: &TestSummary,
    assertion: &OracleFact,
    syntax: &OwnerPinSyntax,
) -> Option<()> {
    if !assertion.text.trim_start().starts_with("assert_eq!") {
        return None;
    }
    let syntax_admits = syntax.admits(test, assertion, index)
        && syntax.targeted_macro_binding_is_unambiguous(test, assertion.line, "vec", index);
    if !syntax_admits {
        return None;
    }
    let [left, right] = assertion_comparison_operands(&assertion.text)?;
    // #18369: either operand may be the `vec![..]` literal; the other one is
    // the observed projection. Two literals project nothing.
    let (subject, expected) = match (literal_vec(left), literal_vec(right)) {
        (false, true) => (left, right),
        (true, false) => (right, left),
        _ => return None,
    };
    let subject = compact(subject);
    let (binding, _) = subject.split_once('.')?;
    if !super::is_bare_ident(binding)
        || !subject.split('.').skip(1).all(|field| {
            super::is_bare_ident(field)
                || (!field.is_empty() && field.chars().all(|c| c.is_ascii_digit()))
        })
        || !literal_vec(expected)
    {
        return None;
    }
    #[cfg(test)]
    COLLECTION_OWNER_PARSES.with(|count| count.set(count.get() + 1));
    let owner_tree = parse_clean_source_file(&owner.body)?.tree();
    let function = owner_tree.syntax().descendants().find_map(ast::Fn::cast)?;
    if function.async_token().is_some()
        || function.gen_token().is_some()
        || function.generic_param_list().is_some()
    {
        return None;
    }
    let parameters: Vec<_> = function.param_list()?.params().collect();
    let parameter = parameters.iter().position(|parameter| {
        let Some(ast::Pat::IdentPat(pattern)) = parameter.pat() else {
            return false;
        };
        let Some(ast::Type::RefType(ty)) = parameter.ty() else {
            return false;
        };
        pattern.name().is_some_and(|name| name.text() == receiver)
            && pattern.ref_token().is_none()
            && pattern.pat().is_none()
            && ty.mut_token().is_some()
    })?;
    let owner_statements = function.body()?.stmt_list()?;
    let expressions: Vec<_> = owner_statements
        .statements()
        .filter_map(statement_expression)
        .chain(owner_statements.tail_expr())
        .collect();
    if expressions.len() != 1 || owner_statements.statements().count() > 1 {
        return None;
    }
    let ast::Expr::MethodCallExpr(push) = &expressions[0] else {
        return None;
    };
    if push.attrs().next().is_some() {
        return None;
    }
    if push.name_ref()?.text() != "push" || push.receiver()?.syntax().text() != receiver {
        return None;
    }
    let tree = parse_clean_source_file(&test.body)?.tree();
    let function = tree.syntax().descendants().find_map(ast::Fn::cast)?;
    let statements: Vec<_> = function.body()?.stmt_list()?.statements().collect();
    // The exact recorded assertion must be one top-level statement on its line.
    let assertions: Vec<_> = statements
        .iter()
        .enumerate()
        .filter(|(_, statement)| {
            let at = usize::from(statement.syntax().text_range().start());
            test.start_line + test.body[..at].matches('\n').count() == assertion.line
                && compact(&statement.syntax().text().to_string()).trim_end_matches(';')
                    == compact(&assertion.text).trim_end_matches(';')
        })
        .map(|(at, _)| at)
        .collect();
    let [assertion_at] = assertions.as_slice() else {
        return None;
    };
    let visible = &statements[..*assertion_at];
    let mentions: Vec<_> = visible
        .iter()
        .enumerate()
        .filter(|(_, statement)| mentions_binding(statement.syntax(), binding))
        .collect();
    let [(binding_at, definition), (call_at, call_statement)] = mentions.as_slice() else {
        return None;
    };
    if binding_at >= call_at {
        return None;
    }
    let ast::Stmt::LetStmt(definition) = definition else {
        return None;
    };
    let ast::Pat::IdentPat(pattern) = definition.pat()? else {
        return None;
    };
    if pattern.name()?.text() != binding
        || pattern.ref_token().is_some()
        || pattern.pat().is_some()
        || definition.let_else().is_some()
    {
        return None;
    }
    // Construction owns a value; a borrowed or renamed binding is an alias.
    let initializer = definition.initializer()?;
    if initializer
        .syntax()
        .descendants()
        .any(|node| ast::RefExpr::can_cast(node.kind()))
        || !matches!(
            initializer,
            ast::Expr::CallExpr(_) | ast::Expr::RecordExpr(_)
        )
    {
        return None;
    }
    let constructor = match &initializer {
        ast::Expr::CallExpr(call) => {
            let ast::Expr::PathExpr(path) = call.expr()? else {
                return None;
            };
            compact(&path.syntax().text().to_string())
        }
        ast::Expr::RecordExpr(record) => compact(&record.path()?.syntax().text().to_string()),
        _ => return None,
    };
    let (_, field) = subject.split_once('.')?;
    let ast::Type::RefType(receiver_type) = parameters.get(parameter)?.ty()? else {
        return None;
    };
    let receiver_type_text = receiver_type.ty()?.syntax().text().to_string();
    if definition.ty().is_some()
        || !super::is_bare_ident(&constructor)
        || !crate::analysis::classify::owner_pin::projected_collection_has_value_equality(
            &constructor,
            field,
            &receiver_type_text,
            owner,
            test,
            index,
            syntax,
        )
    {
        return None;
    }
    let ast::Expr::CallExpr(call) = statement_expression((*call_statement).clone())? else {
        return None;
    };
    let ast::Expr::PathExpr(path) = call.expr()? else {
        return None;
    };
    if call.attrs().next().is_some() {
        return None;
    }
    let spelled = compact(&path.syntax().text().to_string());
    let mut segments: Vec<String> = spelled.split("::").map(str::to_string).collect();
    if segments.pop()?.as_str() != owner.name {
        return None;
    }
    let prefix = (!segments.is_empty()).then(|| format!("{}::", segments.join("::")));
    let targeted_reaches =
        targeted_free_call_reaches_owner(test, owner, prefix.as_deref(), index, syntax);
    if !targeted_reaches
        || shared_owner_call_identity(index, owner).is_some_and(|identity| {
            identity.resolve_call(test, index, &segments) != CallTarget::Owner
        })
    {
        return None;
    }
    let arguments: Vec<_> = call.arg_list()?.args().collect();
    if arguments.len() != parameters.len() {
        return None;
    }
    let ast::Expr::RefExpr(argument) = arguments.get(parameter)? else {
        return None;
    };
    if argument.mut_token().is_none() || argument.raw_token().is_some() {
        return None;
    }
    let ast::Expr::FieldExpr(projection) = argument.expr()? else {
        return None;
    };
    if compact(&projection.syntax().text().to_string()) != subject {
        return None;
    }
    // Other call arguments cannot use, mutate or alias this same root.
    if arguments
        .iter()
        .enumerate()
        .any(|(at, argument)| at != parameter && mentions_binding(argument.syntax(), binding))
    {
        return None;
    }
    Some(())
}

/// Does this assertion still read the value lent to the owner? A later
/// direct call may write a replacement only when its target and argument
/// position both resolve to the changed collection parameter.
pub(in crate::analysis) fn direct_collection_call_reaches_read(
    test: &TestSummary,
    assertion: &OracleFact,
    receiver: &str,
    owner: &FunctionSummary,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> bool {
    collection_binding_reaches_read(test, assertion, receiver, |call, position| {
        let Some(ast::Expr::PathExpr(path)) = call.expr() else {
            return false;
        };
        if !path
            .path()
            .and_then(|path| path.segment()?.name_ref())
            .is_some_and(|name| name.text() == owner.name)
            || !crate::analysis::classify::bound_free_owner_calls(
                index,
                owner,
                test,
                &call.syntax().text().to_string(),
                syntax,
            )
        {
            return false;
        }
        let Some(parse) = crate::analysis::syntax::parse_clean_source_file_memoized(&owner.body)
        else {
            return false;
        };
        parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)
            .and_then(|function| function.param_list()?.params().nth(position))
            .and_then(|parameter| parameter.pat())
            .is_some_and(|pat| {
                matches!(pat, ast::Pat::IdentPat(name)
                if name.name().is_some_and(|name| name.text() == receiver))
            })
    })
}

pub(in crate::analysis::classify) fn collection_binding_reaches_read(
    test: &TestSummary,
    assertion: &OracleFact,
    receiver: &str,
    owner_call: impl Fn(&ast::CallExpr, usize) -> bool,
) -> bool {
    use crate::analysis::syntax::{parse_clean_source_file_memoized, ra::LineIndex};
    let Some(parse) = parse_clean_source_file_memoized(&test.body) else {
        return false;
    };
    let tree = parse.tree();
    let lines = LineIndex::new(&test.body);
    let text = compact(assertion.text.trim_end_matches(';'));
    let mut reads = tree
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .filter(|call| {
            test.start_line + lines.line(call.syntax().text_range().start()) - 1 == assertion.line
                && compact(&call.syntax().text().to_string()) == text
        });
    let (Some(read), None) = (reads.next(), reads.next()) else {
        return false;
    };
    // Existing reach can come through a wrapper. Only invalidate that evidence
    // when the test changes which value the name refers to after lending it.
    let first_loan = tree
        .syntax()
        .descendants()
        .filter_map(ast::RefExpr::cast)
        .find(|borrow| borrows_local(borrow, receiver));
    let Some(first_loan) = first_loan else {
        return false;
    };
    let loan_at = first_loan.syntax().text_range().start();
    if read.syntax().text_range().end() <= loan_at {
        return false;
    }
    let read_range = read.syntax().text_range();
    let binding_scope = read
        .syntax()
        .ancestors()
        .filter_map(|node| {
            if let Some(closure) = ast::ClosureExpr::cast(node.clone()) {
                return closure
                    .param_list()?
                    .params()
                    .filter_map(|param| param.pat())
                    .filter(|pat| binds_local(pat, receiver))
                    .map(|pat| pat.syntax().text_range().end())
                    .max();
            }
            // These patterns introduce a new binding at entry to the arm/body.
            let pat = if let Some(arm) = ast::MatchArm::cast(node.clone()) {
                arm.pat()
            } else if let Some(loop_expr) = ast::ForExpr::cast(node.clone()) {
                loop_expr.pat()
            } else if let Some(loop_expr) = ast::WhileExpr::cast(node.clone()) {
                match loop_expr.condition()? {
                    ast::Expr::LetExpr(binding) => binding.pat(),
                    _ => None,
                }
            } else if let Some(branch) = ast::IfExpr::cast(node) {
                let body = branch.then_branch()?;
                if !body.syntax().text_range().contains_range(read_range) {
                    return None;
                }
                match branch.condition()? {
                    ast::Expr::LetExpr(binding) => binding.pat(),
                    _ => None,
                }
            } else {
                None
            }?;
            binds_local(&pat, receiver).then(|| pat.syntax().text_range().end())
        })
        .max();
    let mut later_calls = Vec::new();
    let mut replaced = binding_scope.is_some_and(|start| loan_at < start);
    // A closure can capture an outer binding or introduce its own. Read each
    // enclosing capture site after the statements in the closure itself.
    let scopes = std::iter::once(read.syntax().clone()).chain(
        read.syntax()
            .ancestors()
            .skip(1)
            .take_while(|node| !ast::Fn::can_cast(node.kind()))
            .filter(|node| ast::ClosureExpr::can_cast(node.kind())),
    );
    for stmt in scopes.flat_map(|scope| {
        super::super::builder_override::visible_statements_before(&scope)
            .into_iter()
            .rev()
    }) {
        let range = stmt.syntax().text_range();
        if range.end() <= loan_at || binding_scope.is_some_and(|start| range.end() <= start) {
            break;
        }
        if matches!(&stmt, ast::Stmt::LetStmt(binding)
                if binding.pat().is_some_and(|pat| binds_local(&pat, receiver)))
            || stmt
                .syntax()
                .descendants()
                .filter_map(ast::BinExpr::cast)
                .any(|bin| {
                    matches!(bin.op_kind(), Some(ast::BinaryOp::Assignment { .. }))
                        && bin.lhs().is_some_and(|lhs| assigns_local(&lhs, receiver))
                })
        {
            replaced = true;
            break;
        }
        let expr = match stmt {
            ast::Stmt::LetStmt(binding) => binding.initializer(),
            other => statement_expression(other),
        };
        if let Some(ast::Expr::CallExpr(call)) = expr
            && call.attrs().next().is_none()
        {
            later_calls.push(call);
        }
    }
    !replaced
        || later_calls.iter().any(|call| {
            call.arg_list().is_some_and(|args| {
                args.args().enumerate().any(|(position, arg)| {
                    matches!(arg, ast::Expr::RefExpr(borrow) if borrows_local(&borrow, receiver))
                        && owner_call(call, position)
                })
            })
        })
}

fn binds_local(pat: &ast::Pat, local: &str) -> bool {
    pat.syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .any(|ident| {
            ident
                .name()
                .is_some_and(|name| name.text().trim_start_matches("r#") == local)
        })
}

fn bare_local(place: &ast::Expr, local: &str) -> bool {
    match place {
        ast::Expr::PathExpr(path) => path
            .path()
            .and_then(|p| p.as_single_name_ref())
            .is_some_and(|name| name.text().trim_start_matches("r#") == local),
        ast::Expr::ParenExpr(paren) => paren.expr().is_some_and(|inner| bare_local(&inner, local)),
        _ => false,
    }
}

fn assigns_local(place: &ast::Expr, local: &str) -> bool {
    match place {
        ast::Expr::TupleExpr(tuple) => tuple.fields().any(|field| assigns_local(&field, local)),
        ast::Expr::ArrayExpr(array) => array
            .syntax()
            .children()
            .filter_map(ast::Expr::cast)
            .any(|element| assigns_local(&element, local)),
        ast::Expr::ParenExpr(paren) => paren
            .expr()
            .is_some_and(|inner| assigns_local(&inner, local)),
        _ => bare_local(place, local),
    }
}

fn borrows_local(borrow: &ast::RefExpr, local: &str) -> bool {
    borrow.mut_token().is_some()
        && borrow.raw_token().is_none()
        && borrow.expr().is_some_and(|place| bare_local(&place, local))
}

fn statement_expression(statement: ast::Stmt) -> Option<ast::Expr> {
    match statement {
        ast::Stmt::ExprStmt(statement) => statement.expr(),
        _ => None,
    }
}

fn mentions_binding(node: &SyntaxNode, binding: &str) -> bool {
    node.descendants_with_tokens()
        .filter_map(|node| node.into_token())
        .any(|token| {
            token.kind() == SyntaxKind::IDENT
                && token.text().strip_prefix("r#").unwrap_or(token.text()) == binding
        })
}

fn compact(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_whitespace()).collect()
}

fn literal_vec(text: &str) -> bool {
    let text = compact(text);
    let Some(elements) = text
        .strip_prefix("vec![")
        .and_then(|text| text.strip_suffix(']'))
    else {
        return false;
    };
    elements.is_empty()
        || elements
            .trim_end_matches(',')
            .split(',')
            .all(|element| !element.is_empty() && element.chars().all(|ch| ch.is_ascii_digit()))
}

#[cfg(test)]
mod tests;
