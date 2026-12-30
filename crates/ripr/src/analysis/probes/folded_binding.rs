//! #21212: a changed `let` whose every later read sits on a changed line
//! that carries its own classified probe.
//!
//! A new local binding is not a behavior of its own: its value matters only
//! where it is read. When every read of every name the statement binds is on
//! a changed line that already has a classified finding, the binding's
//! generic `static_unknown` probe ("ripr cannot tell") repeats nothing those
//! findings do not already cover and only leads the first screen with an
//! analyzer limit. A read on an unchanged or unclassified line, a pattern
//! other than plain or tuple names, a block-shaped initializer, a binding
//! with no later read, or an owner that does not parse cleanly keeps the
//! probe. So does an initializer that changes something else (`c.fetch_add(2,
//! ..)`, `v.drain(..n)`, a workspace function that may do so): no read of the
//! binding shows that change. So does one that chooses between values
//! (`unwrap_or(9)`, `min(limit)`, `||`): a read shows only the value that the
//! test's input gives. A read on the line of another such binding counts as
//! covered: that binding's own reads are the classified ones.

use crate::analysis::classify::call_name_changes_state;
use crate::analysis::rust_index::{FunctionSummary, RustIndex};
use ra_ap_syntax::{
    AstNode, SyntaxKind, ast,
    ast::{HasArgList, HasName},
};
use std::collections::BTreeSet;

/// The body of `owner` as a tree, for every binding of it that is asked about.
/// The nesting budget keeps a deeply nested body from overflowing the parser's
/// stack; a refused or broken body gives none, and its probes stay.
pub(super) fn owner_tree(owner: &FunctionSummary) -> Option<ast::SourceFile> {
    crate::analysis::syntax::parse_clean_source_file(&owner.body).map(|parse| parse.tree())
}

/// Whether the `static_unknown` probe on `line` belongs to a `let` statement
/// of `owner`, whose body is `tree`, all of whose bound names are read only on
/// `classified` lines.
pub(super) fn binding_read_only_on_classified_lines(
    index: &RustIndex,
    owner: &FunctionSummary,
    tree: &ast::SourceFile,
    line: usize,
    classified: &BTreeSet<usize>,
) -> bool {
    let body = owner.body.as_str();
    let line_of = |offset: usize| owner.start_line + body[..offset].matches('\n').count();
    let Some(statement) = tree
        .syntax()
        .descendants()
        .filter_map(ast::LetStmt::cast)
        .find(|let_stmt| {
            let range = let_stmt.syntax().text_range();
            line_of(usize::from(range.start())) <= line && line <= line_of(usize::from(range.end()))
        })
    else {
        return false;
    };
    let Some(names) = statement.pat().and_then(|pattern| bound_names(&pattern)) else {
        return false;
    };
    // A block (also a closure's block body), `if`, `match` or macro
    // initializer holds statements or tokens of its own, which may be the
    // changed behavior. An expression closure (`|a, b| cmp(a, b)`) does not.
    let Some(initializer) = statement.initializer() else {
        return false;
    };
    if statement.let_else().is_some()
        || initializer.syntax().descendants().any(|node| {
            matches!(
                node.kind(),
                SyntaxKind::BLOCK_EXPR
                    | SyntaxKind::IF_EXPR
                    | SyntaxKind::MATCH_EXPR
                    | SyntaxKind::MACRO_CALL
            )
        })
        || changes_other_state(&initializer)
        || chooses_between_values(&initializer)
    {
        return false;
    }
    let end = usize::from(statement.syntax().text_range().end());
    let end_line = line_of(end);
    let mut read_lines = BTreeSet::new();
    for token in tree
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| usize::from(token.text_range().start()) >= end)
    {
        // An inline format capture (`format!("{total}")`, `"{total:>4}"`)
        // reads the binding inside a string token. Every string that spells
        // one counts as a read on each line it spans, `{{total}}` included:
        // over-counting only keeps a probe (#21332 review).
        if matches!(
            token.kind(),
            SyntaxKind::STRING | SyntaxKind::BYTE_STRING | SyntaxKind::C_STRING
        ) && names.iter().any(|name| spells_capture(token.text(), name))
        {
            let range = token.text_range();
            let (first, last) = (
                line_of(usize::from(range.start())),
                line_of(usize::from(range.end())),
            );
            if first <= end_line || (first..=last).any(|at| !classified.contains(&at)) {
                return false;
            }
            read_lines.extend(first..=last);
            continue;
        }
        if token.kind() == SyntaxKind::IDENT && names.contains(token.text()) {
            // A later pattern of the same name rebinds it (a shadowing `let`,
            // a closure or match binder): what follows may read another value.
            if token
                .parent()
                .is_some_and(|parent| parent.kind() == SyntaxKind::NAME)
            {
                return false;
            }
            let at = line_of(usize::from(token.text_range().start()));
            if at == end_line || !classified.contains(&at) {
                return false;
            }
            read_lines.insert(at);
        }
    }
    !read_lines.is_empty() && !calls_a_changing_workspace_function(index, &initializer)
}

/// Whether `initializer` picks one of several values. A read of the binding
/// pins the picked one; the changed one may be the other.
fn chooses_between_values(initializer: &ast::Expr) -> bool {
    let chooses = |name: Option<ast::NameRef>| {
        name.is_some_and(|name| {
            matches!(
                name.text().as_ref(),
                "unwrap_or"
                    | "unwrap_or_else"
                    | "unwrap_or_default"
                    | "map_or"
                    | "map_or_else"
                    | "or"
                    | "or_else"
                    | "min"
                    | "max"
                    | "clamp"
            )
        })
    };
    initializer.syntax().descendants().any(|node| {
        if let Some(binary) = ast::BinExpr::cast(node.clone()) {
            return matches!(binary.op_kind(), Some(ast::BinaryOp::LogicOp(_)));
        }
        if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
            return chooses(call.name_ref());
        }
        ast::CallExpr::cast(node).is_some_and(|call| chooses(called_name(&call)))
    })
}

/// The last name of a called path: `max` in `std::cmp::max(a, b)`.
fn called_name(call: &ast::CallExpr) -> Option<ast::NameRef> {
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    callee.path()?.segment()?.name_ref()
}

/// Whether `initializer` calls a workspace function by a name whose function
/// may change something: a method with `&mut self`, or a free function whose
/// body calls anything, invokes a macro or holds an `unsafe` block. Calls are
/// matched by name alone, which only keeps a probe.
fn calls_a_changing_workspace_function(index: &RustIndex, initializer: &ast::Expr) -> bool {
    let mut methods = BTreeSet::new();
    let mut functions = BTreeSet::new();
    for node in initializer.syntax().descendants() {
        if let Some(name) = ast::MethodCallExpr::cast(node.clone()).and_then(|call| call.name_ref())
        {
            methods.insert(name.text().to_string());
        } else if let Some(name) = ast::CallExpr::cast(node).and_then(|call| called_name(&call)) {
            functions.insert(name.text().to_string());
        }
    }
    if methods.is_empty() && functions.is_empty() {
        return false;
    }
    index.functions().iter().any(|function| {
        let (method, called) = (
            methods.contains(&function.name),
            functions.contains(&function.name),
        );
        (method || called)
            && owner_tree(function)
                .and_then(|tree| tree.syntax().descendants().find_map(ast::Fn::cast))
                .is_none_or(|item| {
                    let mutable_receiver = item
                        .param_list()
                        .and_then(|list| list.self_param())
                        .is_some_and(|receiver| {
                            receiver.amp_token().is_some() && receiver.mut_token().is_some()
                        });
                    mutable_receiver || (called && may_change_state(&item))
                })
    })
}

/// Whether the body of `item` holds a call, a macro or an `unsafe` block. A
/// tuple struct or variant built by its name (`Some(value)`) is no call.
fn may_change_state(item: &ast::Fn) -> bool {
    let Some(body) = item.body() else {
        return true;
    };
    body.syntax().descendants().any(|node| match node.kind() {
        SyntaxKind::METHOD_CALL_EXPR | SyntaxKind::MACRO_CALL => true,
        SyntaxKind::BLOCK_EXPR => {
            ast::BlockExpr::cast(node).is_some_and(|block| block.unsafe_token().is_some())
        }
        SyntaxKind::CALL_EXPR => ast::CallExpr::cast(node)
            .and_then(|call| called_name(&call))
            .is_none_or(|name| !name.text().starts_with(char::is_uppercase)),
        _ => false,
    })
}

/// Whether evaluating `initializer` can change something besides the binding:
/// an assignment, a `&mut` borrow, a `&mut` parameter passed on by name, or a
/// call whose name changes a collection, shared state or an iterator.
/// Workspace functions are read by [`calls_a_changing_workspace_function`].
fn changes_other_state(initializer: &ast::Expr) -> bool {
    let arguments = |list: Option<ast::ArgList>| -> Vec<ast::Expr> {
        list.map(|list| list.args().collect()).unwrap_or_default()
    };
    initializer.syntax().descendants().any(|node| {
        if let Some(binary) = ast::BinExpr::cast(node.clone()) {
            return matches!(binary.op_kind(), Some(ast::BinaryOp::Assignment { .. }));
        }
        if let Some(reference) = ast::RefExpr::cast(node.clone()) {
            return reference.mut_token().is_some();
        }
        if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
            let Some(name) = call.name_ref() else {
                return true;
            };
            let name = name.text().to_string();
            let count = arguments(call.arg_list()).len();
            return call_name_changes_state(&name)
                || name.starts_with("fetch_")
                // `Option::take()`, not `Iterator::take(n)`.
                || (name == "take" && count == 0)
                // `rest.next()` advances an iterator that lives on;
                // `text.chars().next()` drops its own.
                || (matches!(name.as_str(), "next" | "next_back" | "nth" | "nth_back")
                    && call.receiver().is_some_and(|receiver| {
                        matches!(receiver, ast::Expr::PathExpr(_) | ast::Expr::FieldExpr(_))
                    }))
                || passes_mutable_parameter(initializer, &arguments(call.arg_list()));
        }
        if let Some(call) = ast::CallExpr::cast(node) {
            let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
                return false;
            };
            let name = callee
                .path()
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref())
                .map(|name| name.text().to_string())
                .unwrap_or_default();
            // `mem::replace(slot, ..)` and `mem::take(slot)` need no `&mut`
            // when `slot` is a reference already.
            return call_name_changes_state(&name)
                || matches!(name.as_str(), "replace" | "take")
                || passes_mutable_parameter(initializer, &arguments(call.arg_list()));
        }
        false
    })
}

/// Whether an argument is, by its bare name, a `&mut` parameter of the
/// function that holds `initializer`: the call may write through it.
fn passes_mutable_parameter(initializer: &ast::Expr, arguments: &[ast::Expr]) -> bool {
    let Some(parameters) = initializer
        .syntax()
        .ancestors()
        .find_map(ast::Fn::cast)
        .and_then(|function| function.param_list())
    else {
        return false;
    };
    let by_mutable_reference: Vec<String> = parameters
        .params()
        .filter(|parameter| {
            matches!(parameter.ty(), Some(ast::Type::RefType(ty)) if ty.mut_token().is_some())
        })
        .filter_map(|parameter| parameter.pat())
        .map(|pattern| pattern.syntax().text().to_string())
        .collect();
    arguments.iter().any(|argument| {
        by_mutable_reference
            .iter()
            .any(|name| argument.syntax().text() == name.as_str())
    })
}

/// Whether `text` holds `{name}` or `{name:`, an inline format capture of
/// `name`.
fn spells_capture(text: &str, name: &str) -> bool {
    text.match_indices('{').any(|(at, _)| {
        text[at + 1..]
            .strip_prefix(name)
            .is_some_and(|rest| rest.starts_with('}') || rest.starts_with(':'))
    })
}

/// The names a plain (`x`, `mut x`) or tuple (`(a, mut b)`) pattern binds;
/// `None` for any other pattern.
fn bound_names(pattern: &ast::Pat) -> Option<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    let mut collect = |pattern: ast::Pat| -> Option<()> {
        let ast::Pat::IdentPat(ident) = pattern else {
            return None;
        };
        if ident.ref_token().is_some() || ident.pat().is_some() {
            return None;
        }
        let name = ident.name()?.text().to_string();
        (!name.starts_with("r#")).then_some(())?;
        names.insert(name);
        Some(())
    };
    match pattern {
        ast::Pat::TuplePat(tuple) => {
            for field in tuple.fields() {
                collect(field)?;
            }
        }
        other => collect(other.clone())?,
    }
    (!names.is_empty()).then_some(names)
}
