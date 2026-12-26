//! Exact call-site projection binding for the existing collection observer.

use crate::analysis::classify::OwnerPinSyntax;
use crate::analysis::classify::call_identity::{CallTarget, shared_owner_call_identity};
use crate::analysis::classify::reveal::assertion_comparison_operands;
use crate::analysis::classify::targeted_free_call_reaches_owner;
use crate::analysis::facts::FunctionImplContext;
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
    edit: Option<&super::VectorPushComparison<'_>>,
) -> bool {
    observed_projection(receiver, owner, index, test, assertion, syntax).is_some()
        || super::collection_out_parameter::assertion_pins_vector_contents(
            receiver, owner, index, test, assertion, syntax, edit,
        )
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
    let imports = std::cell::OnceCell::new();
    let imports = || imports.get_or_init(|| imported_paths(index, test)).as_ref();
    // #18565: a later `&mut v` loan to anything but the owner may rewrite
    // what the owner wrote. It keeps credit only where the callee is shown
    // to forward to the owner: an import of the owner under another name, a
    // free function every same-named definition of which calls the owner,
    // an associated function `Bag::f` every impl definition of which calls
    // it, or a tuple-struct constructor `Bag(&mut v)` every impl method of
    // which calls it. A std/core/alloc path or an unresolved callee does not.
    let calls_owner =
        |function: &FunctionSummary| function.calls.iter().any(|call| call.name == owner.name);
    let forwards_to_owner = |path: &ast::Path| {
        let segments: Vec<_> = path.segments().collect();
        let (Some(first), Some(last)) = (segments.first(), segments.last()) else {
            return false;
        };
        if first.type_anchor().is_some() {
            return false;
        }
        let Some(callee) = last.name_ref().map(|name| name.text().to_string()) else {
            return false;
        };
        let callee = callee.trim_start_matches("r#");
        // `crate::`, `self::` and `super::` heads have no name and are
        // crate-local module paths.
        if let Some(head) = first.name_ref() {
            let head = head.text();
            let head = head.trim_start_matches("r#");
            let Some(imports) = imports() else {
                return false;
            };
            if let Some(path) = imports
                .iter()
                .find_map(|(bound, path)| (bound == head).then_some(path))
            {
                if matches!(
                    path.first().map(String::as_str),
                    Some("std" | "core" | "alloc")
                ) {
                    return false;
                }
                if segments.len() == 1 && path.last().is_some_and(|last| last == &owner.name) {
                    return true;
                }
            }
            if matches!(head, "std" | "core" | "alloc" | "mem" | "ptr") {
                return false;
            }
            if head.starts_with(|ch: char| ch.is_ascii_uppercase()) {
                // `Bag::f(&mut v)` names one associated function: every `f`
                // in an impl of `Bag` must call the owner. A tuple-struct
                // constructor `Bag(&mut v)` hands the loan to whatever method
                // the test calls next, so every method in an impl of `Bag`
                // must call it.
                let mut methods = index.functions().iter().filter(|function| {
                    matches!(&function.impl_context,
                        FunctionImplContext::Impl { self_type } if self_type == head)
                        && (segments.len() == 1 || function.name == callee)
                });
                return methods
                    .next()
                    .is_some_and(|first| calls_owner(first) && methods.all(&calls_owner));
            }
        }
        let mut definitions = index.functions().iter().filter(|function| {
            function.name == callee && matches!(function.impl_context, FunctionImplContext::Free)
        });
        definitions
            .next()
            .is_some_and(|first| calls_owner(first) && definitions.all(&calls_owner))
    };
    let owner_call = |call: &ast::CallExpr, position: usize| {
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
    };
    collection_binding_reaches_read_with(test, assertion, receiver, owner_call, &forwards_to_owner)
}

/// What each `use` item in the test's file binds, at any depth: the bound
/// name and the path it names (`use std::mem::take as wipe;` binds `wipe` to
/// `std::mem::take`, `use super::add as push_big;` binds `push_big` to
/// `super::add`). Glob imports bind nothing. `None` when the file is not
/// indexed or does not parse: callers then fail closed.
fn imported_paths(index: &RustIndex, test: &TestSummary) -> Option<Vec<(String, Vec<String>)>> {
    fn leaves(tree: &ast::UseTree, prefix: &[String], out: &mut Vec<(String, Vec<String>)>) {
        let mut segments = prefix.to_vec();
        if let Some(path) = tree.path() {
            for segment in path.segments() {
                segments.push(
                    segment
                        .name_ref()
                        .map_or_else(String::new, |name| name.text().to_string()),
                );
            }
        }
        if let Some(list) = tree.use_tree_list() {
            for child in list.use_trees() {
                leaves(&child, &segments, out);
            }
            return;
        }
        let bound = match tree.rename() {
            Some(rename) => rename.name().map(|name| name.text().to_string()),
            None if tree.star_token().is_some() => None,
            None => segments
                .iter()
                .rev()
                .find(|segment| segment.as_str() != "self")
                .cloned(),
        };
        let path: Vec<String> = segments
            .into_iter()
            .filter(|segment| segment != "self")
            .collect();
        out.extend(bound.map(|bound| (bound, path)));
    }
    let source = &index.files().get(&test.file)?.source;
    let file = parse_clean_source_file(source)?.tree();
    let mut names = Vec::new();
    for item in file.syntax().descendants().filter_map(ast::Use::cast) {
        if let Some(tree) = item.use_tree() {
            leaves(&tree, &[], &mut names);
        }
    }
    Some(names)
}

#[cfg(test)]
pub(in crate::analysis::classify) fn collection_binding_reaches_read(
    test: &TestSummary,
    assertion: &OracleFact,
    receiver: &str,
    owner_call: impl Fn(&ast::CallExpr, usize) -> bool,
) -> bool {
    collection_binding_reaches_read_with(test, assertion, receiver, owner_call, &|_| false)
}

fn collection_binding_reaches_read_with(
    test: &TestSummary,
    assertion: &OracleFact,
    receiver: &str,
    owner_call: impl Fn(&ast::CallExpr, usize) -> bool,
    forwards_to_owner: &dyn Fn(&ast::Path) -> bool,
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
    // #18524: a first loan that is not a call argument is an alias
    // (`let r = &mut v; add(r, 11); r.clear();`) whose later writes this
    // name-based walk cannot follow.
    if first_loan
        .syntax()
        .parent()
        .is_none_or(|parent| !ast::ArgList::can_cast(parent.kind()))
    {
        return false;
    }
    // A raw-pointer alias or a `macro_rules!` body naming the local can write
    // it from text that never spells `v` after the owner call.
    let hidden_writer = tree.syntax().descendants().any(|node| {
        ast::RefExpr::cast(node.clone()).is_some_and(|borrow| {
            borrow.raw_token().is_some()
                && borrow
                    .expr()
                    .is_some_and(|place| rooted_at_local(&place, receiver))
        }) || ast::MacroRules::cast(node)
            .is_some_and(|rules| mentions_binding(rules.syntax(), receiver))
    });
    if hidden_writer {
        return false;
    }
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
        // #18524: the name still holds the lent value, but the test may have
        // emptied or overwritten what the owner wrote (`v.clear()`,
        // `mem::take(&mut v)`, `v[0] = ..`) and refilled it. Fail closed.
        if statement_may_rewrite_receiver(
            &stmt,
            receiver,
            first_loan.syntax(),
            &owner_call,
            forwards_to_owner,
        ) {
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

/// Methods that leave every element the owner wrote in place. Anything else
/// called on the receiver between the owner call and the read may discard,
/// overwrite or hide that write (`clear`, `truncate`, `retain`, `fill`,
/// `iter_mut`, `pop`, ...), and an additive call can mask a partial read.
const CONTENT_PRESERVING_METHODS: &[&str] = &[
    "as_slice",
    "binary_search",
    "capacity",
    "chunks",
    "clone",
    "concat",
    "contains",
    "ends_with",
    "first",
    "get",
    "is_empty",
    "is_sorted",
    "iter",
    "join",
    "last",
    "len",
    "reserve",
    "reserve_exact",
    "reverse",
    "shrink_to_fit",
    "sort",
    "sort_by",
    "sort_by_key",
    "sort_unstable",
    "sort_unstable_by",
    "sort_unstable_by_key",
    "split_first",
    "split_last",
    "starts_with",
    "to_owned",
    "to_vec",
    "windows",
];

/// Std macros that only format or check their arguments.
const READ_ONLY_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "dbg",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "eprint",
    "eprintln",
    "format",
    "format_args",
    "matches",
    "panic",
    "print",
    "println",
    "unreachable",
];

/// #18524: may `statement` rewrite the contents the owner wrote into
/// `receiver`, without rebinding the name? Only syntax after `loan` counts.
/// A `&mut receiver` lent anywhere other than an owner call position, a
/// method call on the receiver outside [`CONTENT_PRESERVING_METHODS`], an
/// index write, or an unknown macro naming the receiver all count. A nested
/// `fn` item or a closure whose parameters rebind the name cannot reach it.
fn statement_may_rewrite_receiver(
    statement: &ast::Stmt,
    receiver: &str,
    loan: &SyntaxNode,
    owner_call: &impl Fn(&ast::CallExpr, usize) -> bool,
    forwards_to_owner: &dyn Fn(&ast::Path) -> bool,
) -> bool {
    // A nested `fn` cannot capture the local, but a `macro_rules!` body
    // that names it can write it when invoked.
    if let ast::Stmt::Item(item) = statement {
        return !matches!(item, ast::Item::Fn(_)) && mentions_binding(item.syntax(), receiver);
    }
    let after_loan = loan.text_range().end();
    let reaches = |node: &SyntaxNode| {
        node.text_range().start() >= after_loan
            && !node
                .ancestors()
                .take_while(|ancestor| ancestor != statement.syntax())
                .any(|ancestor| {
                    ast::Fn::can_cast(ancestor.kind())
                        || ast::ClosureExpr::cast(ancestor).is_some_and(|closure| {
                            closure.param_list().is_some_and(|params| {
                                params
                                    .params()
                                    .filter_map(|param| param.pat())
                                    .any(|pat| binds_local(&pat, receiver))
                            })
                        })
                })
    };
    statement
        .syntax()
        .descendants()
        .filter(reaches)
        .any(|node| {
            if let Some(borrow) = ast::RefExpr::cast(node.clone()) {
                // `&mut v`, `&mut v[..]`, `&mut v[0]`, `&raw mut v`.
                return borrow.mut_token().is_some()
                    && borrow
                        .expr()
                        .is_some_and(|place| rooted_at_local(&place, receiver))
                    && !(borrows_local(&borrow, receiver)
                        && lent_to_owner_or_forwarder(&borrow, owner_call, forwards_to_owner));
            }
            // `let ref mut r = v;` / `match v { ref mut r => .. }`.
            if let Some(pattern) = ast::IdentPat::cast(node.clone()) {
                return pattern.ref_token().is_some()
                    && pattern.mut_token().is_some()
                    && mentions_binding(statement.syntax(), receiver);
            }
            if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
                return call
                    .receiver()
                    .is_some_and(|place| rooted_at_local(&place, receiver))
                    && call.name_ref().is_none_or(|name| {
                        !CONTENT_PRESERVING_METHODS
                            .iter()
                            .any(|known| name.text() == *known)
                    });
            }
            if let Some(bin) = ast::BinExpr::cast(node.clone()) {
                return matches!(bin.op_kind(), Some(ast::BinaryOp::Assignment { .. }))
                    && bin
                        .lhs()
                        .is_some_and(|place| indexes_local(&place, receiver));
            }
            if let Some(call) = ast::MacroCall::cast(node) {
                return macro_may_rewrite(&call, receiver);
            }
            false
        })
}

/// Is a whole `&mut v` lent as a free-call argument to the owner, or to a
/// callee `forwards_to_owner` shows calls it (an aliased import, a wrapper
/// function, a constructor whose operator impl calls the owner)? Like the
/// first loan, such a call is not followed. Any other callee (a std path, a
/// type-associated path, a local helper that overwrites the vector, an
/// unresolved name) and any method-call argument (`w.append(&mut v)`) may
/// discard the owner's write and fail closed.
fn lent_to_owner_or_forwarder(
    borrow: &ast::RefExpr,
    owner_call: &impl Fn(&ast::CallExpr, usize) -> bool,
    forwards_to_owner: &dyn Fn(&ast::Path) -> bool,
) -> bool {
    let Some(args) = borrow.syntax().parent().and_then(ast::ArgList::cast) else {
        return false;
    };
    let Some(call) = args.syntax().parent().and_then(ast::CallExpr::cast) else {
        return false;
    };
    if args
        .args()
        .position(|arg| arg.syntax() == borrow.syntax())
        .is_some_and(|position| owner_call(&call, position))
    {
        return true;
    }
    let Some(ast::Expr::PathExpr(path)) = call.expr() else {
        return false;
    };
    path.path().is_some_and(|path| forwards_to_owner(&path))
}

/// A place expression whose root is the bare local: `v`, `(v)`, `v[..]`,
/// `v[0].field`, `*v`.
fn rooted_at_local(place: &ast::Expr, local: &str) -> bool {
    match place {
        ast::Expr::IndexExpr(index) => index
            .base()
            .is_some_and(|base| rooted_at_local(&base, local)),
        ast::Expr::FieldExpr(field) => field
            .expr()
            .is_some_and(|inner| rooted_at_local(&inner, local)),
        ast::Expr::ParenExpr(paren) => paren
            .expr()
            .is_some_and(|inner| rooted_at_local(&inner, local)),
        ast::Expr::PrefixExpr(prefix) => prefix
            .expr()
            .is_some_and(|inner| rooted_at_local(&inner, local)),
        _ => bare_local(place, local),
    }
}

/// An assignment target that writes inside the local without rebinding it:
/// `v[0]`, `(*v)[0]`, `v[0].f`, or one inside a destructuring tuple/array.
fn indexes_local(place: &ast::Expr, local: &str) -> bool {
    match place {
        ast::Expr::TupleExpr(tuple) => tuple.fields().any(|field| indexes_local(&field, local)),
        ast::Expr::ArrayExpr(array) => array
            .syntax()
            .children()
            .filter_map(ast::Expr::cast)
            .any(|element| indexes_local(&element, local)),
        _ => rooted_at_local(place, local) && !bare_local(place, local),
    }
}

/// A macro body is unparsed tokens. Inside a read-only std macro the name
/// may appear only as a plain read or a preserving method call; any other
/// macro that names the receiver fails closed.
fn macro_may_rewrite(call: &ast::MacroCall, receiver: &str) -> bool {
    let Some(tokens) = call.token_tree() else {
        return false;
    };
    let tokens: Vec<_> = tokens
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect();
    let named = |token: &ra_ap_syntax::SyntaxToken| {
        token.kind() == SyntaxKind::IDENT
            && token.text().strip_prefix("r#").unwrap_or(token.text()) == receiver
    };
    if !tokens.iter().any(named) {
        return false;
    }
    let read_only = call
        .path()
        .and_then(|path| path.segment()?.name_ref())
        .is_some_and(|name| READ_ONLY_MACROS.iter().any(|known| name.text() == *known));
    !read_only
        || tokens.iter().enumerate().any(|(at, token)| {
            if !named(token) {
                return false;
            }
            let previous = at.checked_sub(1).and_then(|before| tokens.get(before));
            let next = tokens.get(at + 1).map(|next| next.kind());
            let method = tokens.get(at + 2);
            previous.is_some_and(|before| before.kind() == SyntaxKind::MUT_KW)
                || next == Some(SyntaxKind::EQ)
                || (next == Some(SyntaxKind::L_BRACK) && index_is_written(&tokens, at + 1))
                || (next == Some(SyntaxKind::DOT)
                    && method
                        .is_none_or(|method| !CONTENT_PRESERVING_METHODS.contains(&method.text())))
        })
}

/// Is the bracket group opening at `open` followed by an assignment
/// (`v[0] = ..`, `v[0] += ..`)? An unmatched group fails closed.
fn index_is_written(tokens: &[ra_ap_syntax::SyntaxToken], open: usize) -> bool {
    let mut depth = 0usize;
    for (at, token) in tokens.iter().enumerate().skip(open) {
        match token.kind() {
            SyntaxKind::L_BRACK => depth += 1,
            SyntaxKind::R_BRACK => {
                depth -= 1;
                if depth == 0 {
                    return tokens.get(at + 1).is_some_and(|next| {
                        matches!(
                            next.kind(),
                            SyntaxKind::EQ
                                | SyntaxKind::PLUSEQ
                                | SyntaxKind::MINUSEQ
                                | SyntaxKind::STAREQ
                                | SyntaxKind::SLASHEQ
                                | SyntaxKind::PERCENTEQ
                                | SyntaxKind::AMPEQ
                                | SyntaxKind::PIPEEQ
                                | SyntaxKind::CARETEQ
                                | SyntaxKind::SHLEQ
                                | SyntaxKind::SHREQ
                        )
                    });
                }
            }
            _ => {}
        }
    }
    true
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

pub(super) fn literal_vec(text: &str) -> bool {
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
