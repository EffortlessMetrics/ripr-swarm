//! Identity-only transfer for a helper mutating a caller-local ledger.
//! This establishes a returned binding, never the position of a pushed element.

use super::{HelperChain, caller_rebinds_parameter};
use crate::analysis::facts::FunctionSummary;
use crate::analysis::syntax::{fn_name_binding_count, parse_clean_source_file};
use crate::domain::{Probe, ProbeFamily};
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasArgList, HasGenericParams, HasName},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReturnedLedger {
    pub(crate) parameter: String,
    pub(crate) local: String,
    pub(crate) caller: crate::domain::SymbolId,
}

/// The first resolved hop borrows a local that its caller returns unchanged
/// after the call. A field initializer must be directly inside a pushed record
/// on a mutable owner parameter. The push itself remains a candidate edge:
/// neither method spelling nor a return proves which element a test observes.
pub(crate) fn returned_ledger(
    owner: &FunctionSummary,
    probe: &Probe,
    chain: &HelperChain,
    source: &str,
) -> Option<ReturnedLedger> {
    if probe.family != ProbeFamily::FieldConstruction || probe.owner.as_ref() != Some(&owner.id) {
        return None;
    }
    let hop = chain
        .hops
        .first()
        .filter(|hop| !hop.reach_only() && hop.receiver.is_none())?;
    let owner_parse = parse_clean_source_file(&owner.body)?;
    let function = owner_parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let changed_line = probe.location.line.checked_sub(owner.start_line)?;
    let mut matching_fields = function
        .body()?
        .syntax()
        .descendants()
        .filter_map(ast::RecordExprField::cast)
        .filter(|field| {
            let offset = usize::from(field.syntax().text_range().start());
            owner.body[..offset]
                .bytes()
                .filter(|byte| *byte == b'\n')
                .count()
                == changed_line
                && field_identity(&field.syntax().text().to_string())
                    == field_identity(&probe.expression)
        });
    // Probe locations retain a line, not an occurrence range. Identical fields
    // on that line cannot establish which receiver carries the changed value.
    let field = matching_fields.next()?;
    if matching_fields.next().is_some() {
        return None;
    }
    if function.async_token().is_some()
        || field.syntax().ancestors().find_map(ast::Fn::cast).as_ref() != Some(&function)
        || field.syntax().ancestors().any(|node| {
            ast::ClosureExpr::can_cast(node.kind())
                || ast::BlockExpr::cast(node).is_some_and(|block| block.async_token().is_some())
        })
    {
        return None;
    }
    let literal = field.syntax().ancestors().find_map(ast::RecordExpr::cast)?;
    let arguments = literal.syntax().parent().and_then(ast::ArgList::cast)?;
    let call = arguments
        .syntax()
        .parent()
        .and_then(ast::MethodCallExpr::cast)?;
    if call.name_ref()?.text() != "push" || arguments.args().count() != 1 {
        return None;
    }
    let parameter = call.receiver()?.syntax().text().to_string();
    let parameters = function.param_list()?.params().collect::<Vec<_>>();
    let position = parameters.iter().position(|param| {
        param
            .pat()
            .is_some_and(|pat| pat.syntax().text() == parameter.as_str())
            && param
                .ty()
                .and_then(|ty| ast::RefType::cast(ty.syntax().clone()))
                .is_some_and(|ty| ty.mut_token().is_some())
    })?;
    // The sole binding must be the mutable parameter, including raw spelling.
    // Opaque statement expansions may introduce a same-name local invisibly.
    if name_binding_count(&owner.body, &parameter)? != 1
        || has_opaque_bindings(&function.body()?)
        || caller_rebinds_parameter(&owner.body, &parameter)
    {
        return None;
    }
    if owner.file != hop.caller.file
        || owner.id.0.rsplit_once("::")?.0 != hop.caller.id.0.rsplit_once("::")?.0
        || function.generic_param_list().is_some()
    {
        return None;
    }
    let target_type = parameters.get(position)?.ty()?;
    let target_type = ast::RefType::cast(target_type.syntax().clone())?.ty()?;
    let caller_parse = parse_clean_source_file(&hop.caller.body)?;
    let caller_fn = caller_parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    if caller_fn.async_token().is_some()
        || caller_fn.generic_param_list().is_some()
        || canonical(&caller_fn.ret_type()?.ty()?.syntax().text().to_string())
            != canonical(&target_type.syntax().text().to_string())
    {
        return None;
    }
    // Use the existing full-function binding authority: signature patterns,
    // all body patterns and named items can replace this unqualified callee.
    // Check both source spellings of a raw-capable identifier, failing closed
    // when the authority cannot parse the declaration.
    if name_binding_count(&hop.caller.body, &owner.name)? != 0 {
        return None;
    }
    let body = caller_fn.body()?;
    // Imports, value/item declarations and opaque statement expansions can
    // replace the unqualified callee. Refuse before establishing an owner edge.
    if has_opaque_bindings(&body) {
        return None;
    }
    let last = body.statements().last()?;
    let ast::Stmt::ExprStmt(statement) = last else {
        return None;
    };
    let ast::Expr::CallExpr(last_call) = statement.expr()? else {
        return None;
    };
    if last_call.expr()?.syntax().text() != owner.name.as_str() {
        return None;
    }
    let arguments = last_call.arg_list()?.args().collect::<Vec<_>>();
    // Mutability is a grammar token, never a whitespace-stripped prefix:
    // `&mut_errors` is shared, and `&mutLedger` names a shared reference type.
    let ast::Expr::RefExpr(borrowed) = arguments.get(position)? else {
        return None;
    };
    if borrowed.mut_token().is_none() || borrowed.raw_token().is_some() {
        return None;
    }
    let ast::Expr::PathExpr(path) = borrowed.expr()? else {
        return None;
    };
    let local_text = path.syntax().text().to_string();
    let local = local_text.as_str();
    if !super::is_identifier(local) {
        return None;
    }
    let actual_arguments = arguments
        .iter()
        .map(|arg| canonical(&arg.syntax().text().to_string()))
        .collect::<Vec<_>>();
    if body.tail_expr()?.syntax().text() != local {
        return None;
    }
    // A single local binding and no assignment prevent shadow/overwrite from
    // supplying a different ledger to the call or return. The call is the last
    // statement in this block, so no subsequent write can discard its effect.
    let bindings = body
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter(|pat| pat.name().is_some_and(|name| name.text() == local))
        .collect::<Vec<_>>();
    if name_binding_count(&hop.caller.body, local)? != 1
        || bindings.len() != 1
        || bindings[0].mut_token().is_none()
    {
        return None;
    }
    let declaration = bindings[0].syntax().parent().and_then(ast::LetStmt::cast)?;
    if declaration.syntax().parent().as_ref()
        != body.stmt_list().map(|list| list.syntax().clone()).as_ref()
    {
        return None;
    }
    if body
        .syntax()
        .descendants()
        .filter_map(ast::BinExpr::cast)
        .any(|expr| {
            expr.op_token().is_some_and(|token| {
                token.text().ends_with('=')
                    && token.text() != "=="
                    && token.text() != "!="
                    && token.text() != "<="
                    && token.text() != ">="
            }) && expr.lhs().is_some_and(|lhs| lhs.syntax().text() == local)
        })
    {
        return None;
    }
    if actual_arguments
        != hop
            .arguments
            .iter()
            .map(|arg| canonical(arg))
            .collect::<Vec<_>>()
    {
        return None;
    }
    // Fact bodies start at `fn`, excluding qualifiers such as `async`. Bind
    // both definitions to the indexed source before claiming execution.
    if !synchronous_definitions(source, &[owner, &hop.caller]) {
        return None;
    }
    Some(ReturnedLedger {
        parameter,
        local: local.to_string(),
        caller: hop.caller.id.clone(),
    })
}

// Shared authority for each value-namespace endpoint: the helper receiver,
// caller callee and returned local. Imports are unresolved by the name counter;
// opaque statement/item expansions may introduce names absent from the AST.
fn name_binding_count(function: &str, identifier: &str) -> Option<usize> {
    let name = identifier.trim_start_matches("r#");
    Some(
        fn_name_binding_count(function, name)?
            + fn_name_binding_count(function, &format!("r#{name}"))?,
    )
}

fn has_opaque_bindings(body: &ast::BlockExpr) -> bool {
    if body
        .syntax()
        .descendants()
        .any(|node| ast::Use::can_cast(node.kind()))
    {
        return true;
    }
    body.syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .any(|call| {
            // A block-tail MacroExpr cannot introduce a binding visible to a
            // subsequent push/call: its expression block has already ended.
            // Keep expression tails such as `if ... { format!(...) }` allowed.
            let block_tail = call.syntax().parent().is_some_and(|parent| {
                ast::MacroExpr::can_cast(parent.kind())
                    && parent
                        .parent()
                        .is_some_and(|node| ast::StmtList::can_cast(node.kind()))
            });
            !block_tail && crate::analysis::syntax::macro_call_is_statement(&call)
        })
}

fn field_identity(text: &str) -> String {
    crate::analysis::classify::propagation_witness::normalize_semantic_text(
        text.trim().trim_end_matches(','),
    )
}

fn canonical(text: &str) -> String {
    crate::analysis::language::mask_rust_comments_and_strings(text)
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>()
        .trim_end_matches(',')
        .to_string()
}

fn synchronous_definitions(source: &str, facts: &[&FunctionSummary]) -> bool {
    let Some(parsed) = parse_clean_source_file(source) else {
        return false;
    };
    // File-level lint/doc attributes are inert for declaration identity. Other
    // inner attributes can exclude or transform this source scope; no cfg
    // evaluation or macro expansion is claimed here.
    if ast::attrs_including_inner(&parsed.tree()).any(|attr| {
        !matches!(
            attr.simple_name().as_deref(),
            Some("allow" | "warn" | "deny" | "forbid" | "doc")
        )
    }) {
        return false;
    }
    let mut declaration_scope = None;
    facts.iter().all(|fact| {
        let mut matches = parsed
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Fn::cast)
            .filter(|function| {
                let Some(token) = function.fn_token() else {
                    return false;
                };
                let start = usize::from(token.text_range().start());
                let end = usize::from(function.syntax().text_range().end());
                function
                    .name()
                    .is_some_and(|name| name.text() == fact.name.as_str())
                    && source[..start]
                        .bytes()
                        .filter(|byte| *byte == b'\n')
                        .count()
                        + 1
                        == fact.start_line
                    && source.get(start..end) == Some(fact.body.as_str())
            });
        // Same-line identical siblings have indistinguishable fact bodies.
        // Reject ambiguity before checking the matched declaration's qualifier.
        let Some(function) = matches.next() else {
            return false;
        };
        if matches.next().is_some()
            || function.async_token().is_some()
            || ast::attrs_including_inner(&function).next().is_some()
            || function
                .syntax()
                .ancestors()
                .filter_map(ast::Module::cast)
                .any(|module| ast::attrs_including_inner(&module).next().is_some())
        {
            return false;
        }
        // Free-function facts also include declarations inside const/block
        // expressions. Only direct, unconditional module items share the bare
        // call's namespace; associated/local declarations are unsupported.
        let Some(scope) = function.syntax().parent() else {
            return false;
        };
        if !(ast::SourceFile::can_cast(scope.kind())
            || (ast::ItemList::can_cast(scope.kind())
                && scope
                    .parent()
                    .is_some_and(|parent| ast::Module::can_cast(parent.kind()))))
            || declaration_scope
                .as_ref()
                .is_some_and(|previous| previous != &scope)
        {
            return false;
        }
        let count = scope
            .children()
            .filter_map(ast::AnyHasName::cast)
            .filter_map(|item| item.name())
            .filter(|name| {
                name.text().trim_start_matches("r#") == fact.name.trim_start_matches("r#")
            })
            .count();
        if count != 1 {
            return false;
        }
        declaration_scope = Some(scope);
        true
    })
}

#[cfg(test)]
mod tests;
