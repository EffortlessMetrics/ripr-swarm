//! A shorthand expression names a local. Tie its occupied source position to
//! a field of the record returned by the resolved, directly called owner.

use super::super::owner_pin::{
    OwnerPinSyntax, targeted_free_call_reaches_owner, targeted_name_is_alias,
};
use super::Idiom;
use crate::analysis::facts::{FunctionContainer, FunctionFact, ProbeShapeKind, TestFact};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::{
    function_with_name_scopes, name_scopes_for_fn, parse_clean_source_file_memoized,
};
use ra_ap_syntax::{
    AstNode, TextSize,
    ast::{self, HasAttrs, HasName},
};

pub(super) fn checked_idiom(
    test: &TestFact,
    field: &str,
    owner: &FunctionFact,
    line: usize,
    index: &RustIndex,
) -> Option<Idiom> {
    let file = index.files().get(&test.file)?;
    let (function, scopes) = function_with_name_scopes(&file.source, test.start_line, &test.name)?;
    let start = usize::from(function.fn_token()?.text_range().start());
    let end = usize::from(function.syntax().text_range().end());
    if file.source.get(start..end)? != test.body.as_str() {
        return None;
    }
    let offsets = snapshot_offsets(&function.body()?, start)?;
    let idiom = super::insta_field_snapshot_limit(
        test,
        field,
        &owner.name,
        super::BindingReach::BareOwnerCall,
        Some(&offsets),
    )?;
    if scopes.scopes.iter().any(|scope| {
        scope.child_modules.contains("insta")
            || scope.defines.contains("insta")
            || scope.block_binds("insta")
            || scope.imports_of("insta").next().is_some()
            || scope
                .globs
                .iter()
                .any(|path| path.as_ref().is_none_or(|p| p.as_slice() != ["super"]))
    }) {
        return None;
    }
    let derived = returned_field(field, owner, line, index)?;
    if !targeted_free_call_reaches_owner(test, owner, None, index, &OwnerPinSyntax::default()) {
        return None;
    }
    Some(if !derived && idiom == Idiom::InstaSnapshot {
        Idiom::InstaSerializerUnknown
    } else {
        idiom
    })
}

fn statement_macro(statement: ast::Stmt) -> Option<ast::MacroCall> {
    match statement {
        ast::Stmt::Item(ast::Item::MacroCall(call)) => Some(call),
        ast::Stmt::ExprStmt(expr) => match expr.expr()? {
            ast::Expr::MacroExpr(expr) => expr.macro_call(),
            _ => None,
        },
        _ => None,
    }
}

fn is_json_snapshot(call: &ast::MacroCall) -> bool {
    call.path().is_some_and(|path| {
        matches!(
            path.syntax().text().to_string().as_str(),
            "insta::assert_json_snapshot" | "insta::assert_compact_json_snapshot"
        )
    })
}

// Bind the selector and operand reader to the very same authored invocation.
// Macro argument tokens can contain identical text without executing it.
fn snapshot_offsets(body: &ast::BlockExpr, function_start: usize) -> Option<Vec<usize>> {
    let tail = match body.tail_expr() {
        Some(ast::Expr::MacroExpr(expr)) => expr.macro_call(),
        _ => None,
    };
    let first_return = body.statements().find_map(|statement| {
        let ast::Stmt::ExprStmt(expr) = statement else {
            return None;
        };
        matches!(expr.expr()?, ast::Expr::ReturnExpr(_)).then(|| expr.syntax().text_range().start())
    });
    let mut offsets = Vec::new();
    for call in body.statements().filter_map(statement_macro).chain(tail) {
        // Any other statement macro can introduce an alias into this block,
        // including an import that is in scope before its declaration.
        if !is_json_snapshot(&call) {
            return None;
        }
        if first_return.is_some_and(|at| at < call.syntax().text_range().start())
            || call
                .syntax()
                .ancestors()
                .take_while(|node| node != body.syntax())
                .any(|node| {
                    node.children()
                        .any(|child| ast::Attr::can_cast(child.kind()))
                })
        {
            continue;
        }
        let segment = call.path()?.segment()?;
        offsets
            .push(usize::from(segment.syntax().text_range().start()).checked_sub(function_start)?);
    }
    (!offsets.is_empty()).then_some(offsets)
}

fn returned_field(
    field: &str,
    owner: &FunctionFact,
    line: usize,
    index: &RustIndex,
) -> Option<bool> {
    let file = index.files().get(&owner.file)?;
    let mut sites = file.probe_shapes.iter().filter(|shape| {
        shape.kind == ProbeShapeKind::FieldConstruction
            && shape.start_line() == line
            && shape.text.as_str() == field
    });
    let (Some(site), None) = (sites.next(), sites.next()) else {
        return None;
    };
    let parse = parse_clean_source_file_memoized(&file.source)?;
    let tree = parse.tree();
    let token = tree
        .syntax()
        .token_at_offset(TextSize::from(site.start_byte))
        .right_biased()?;
    let initializer = token
        .parent_ancestors()
        .find_map(ast::RecordExprField::cast)?;
    let record = ast::RecordExpr::cast(initializer.syntax().parent()?.parent()?)?;
    let block = ast::StmtList::cast(record.syntax().parent()?)?;
    if block.tail_expr()?.syntax() != record.syntax() {
        return None;
    }
    let function = ast::Fn::cast(block.syntax().parent()?.parent()?)?;
    if function.name()?.text() != owner.name.as_str()
        || function
            .body()?
            .syntax()
            .descendants()
            .any(|n| ast::ReturnExpr::can_cast(n.kind()) || ast::TryExpr::can_cast(n.kind()))
    {
        return None;
    }
    let name = record.path()?.syntax().text().to_string();
    // A body-local item or import can change which type the tail literal
    // constructs even when an enclosing struct has exactly the same name.
    let scopes = name_scopes_for_fn(&file.source, owner.start_line, &owner.name)?;
    let body_scope = scopes.scopes.first().filter(|scope| scope.fn_body)?;
    let binding = name.trim_start_matches("r#");
    if body_scope.imports_of(binding).next().is_some()
        || body_scope.defines.contains(binding)
        || body_scope.child_modules.contains(binding)
        || !body_scope.globs.is_empty()
        || block
            .statements()
            .any(|statement| statement_macro(statement).is_some())
    {
        return None;
    }
    let mut declarations = tree
        .syntax()
        .descendants()
        .filter_map(ast::Struct::cast)
        .filter(|item| item.name().is_some_and(|n| n.text() == name.as_str()));
    let (Some(declaration), None) = (declarations.next(), declarations.next()) else {
        return None;
    };
    if declaration.syntax().parent() != function.syntax().parent()
        || declaration.attrs().any(|attr| {
            !attr
                .simple_name()
                .is_some_and(|n| matches!(n.as_str(), "derive" | "doc"))
        })
    {
        return None;
    }
    // A canonical derive rules out a competing hand-written implementation
    // for this type. Without it an opaque receiver or type alias is ambiguous.
    let derives_serialize = declaration
        .attrs()
        .filter(|attr| attr.simple_name().is_some_and(|n| n == "derive"))
        .filter_map(|attr| {
            let ast::Meta::TokenTreeMeta(meta) = attr.meta()? else {
                return None;
            };
            meta.token_tree()
        })
        .any(|args| {
            args.syntax()
                .text()
                .to_string()
                .trim_matches(['(', ')'])
                .split(',')
                .any(|path| path.trim() == "serde::Serialize")
        });
    if !derives_serialize
        && index.functions().iter().any(|function| {
            let FunctionContainer::TraitImpl { self_ty, .. } = &function.item.container else {
                return false;
            };
            if function.name != "serialize" {
                return false;
            }
            let path = self_ty.split('<').next().unwrap_or(self_ty).trim();
            let receiver = path.rsplit("::").next().unwrap_or(path).trim();
            receiver == name
                || !super::is_ident(receiver)
                || targeted_name_is_alias(index, receiver)
        })
    {
        return None;
    }
    let ast::FieldList::RecordFieldList(fields) = declaration.field_list()? else {
        return None;
    };
    let target = fields
        .fields()
        .find(|f| f.name().is_some_and(|n| n.text() == field))?;
    target
        .attrs()
        .all(|attr| attr.simple_name().is_some_and(|n| n == "doc"))
        .then_some(derives_serialize)
}
