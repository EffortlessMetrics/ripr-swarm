//! #20712 (RIPR-SPEC-0035): an equality whose two sides read one value the
//! changed owner built, `assert_eq!(Size::mib(4).scaled(1_000_000),
//! Size::mib(4).as_mb())`. Both sides start from the same call with the same
//! arguments, so a wrong value reaches both and no expected value is written
//! anywhere. Withheld only where the owner returns its own type and that type
//! holds one number: a type with two fields can pin one against the other
//! (`Pair::new(4).left()` against `Pair::new(4).right()`).

use super::reveal::equality_operands;
use crate::analysis::facts::{FunctionContainer, FunctionSummary};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{AstNode, ast, ast::HasGenericParams, ast::HasName};

const NUMBER_TYPES: [&str; 14] = [
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize", "f32",
    "f64",
];

/// Whether both sides of the equality `text` are a chain of fields and method
/// calls on the same call of `owner`, spelled the same with the same
/// arguments, and `owner` returns its own one-number type.
pub(in crate::analysis) fn both_sides_read_one_owner_value(
    text: &str,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    let Some([left, right]) = equality_operands(text) else {
        return false;
    };
    owner_call_at_root(&left, &owner.name)
        .zip(owner_call_at_root(&right, &owner.name))
        .is_some_and(|(left, right)| left == right)
        && owner_returns_its_one_number_type(owner, index)
}

/// The text of the `owner(..)` or `path::owner(..)` call that `operand`'s
/// chain of fields and method calls starts from, without whitespace. `None`
/// when the chain starts elsewhere or an argument in it names the owner again.
fn owner_call_at_root(operand: &str, owner: &str) -> Option<String> {
    let wrapped = format!("fn compared() {{ {operand} }}");
    let parse = parse_clean_source_file_memoized(&wrapped)?;
    let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
    let body = function.body()?;
    if body.statements().next().is_some() {
        return None;
    }
    let mentions = body
        .syntax()
        .descendants()
        .filter_map(ast::NameRef::cast)
        .filter(|name| name.text() == owner)
        .count();
    if mentions != 1 {
        return None;
    }
    let mut expr = body.tail_expr()?;
    loop {
        expr = match expr {
            ast::Expr::MethodCallExpr(call) => call.receiver()?,
            ast::Expr::FieldExpr(field) => field.expr()?,
            ast::Expr::ParenExpr(paren) => paren.expr()?,
            ast::Expr::RefExpr(borrow) => borrow.expr()?,
            ast::Expr::CallExpr(call) => {
                let ast::Expr::PathExpr(callee) = call.expr()? else {
                    return None;
                };
                let name = callee.path()?.segment()?.name_ref()?;
                return (name.text() == owner).then(|| {
                    call.syntax()
                        .descendants_with_tokens()
                        .filter_map(|element| element.into_token())
                        .filter(|token| !token.kind().is_trivia())
                        .map(|token| token.text().to_string())
                        .collect::<Vec<_>>()
                        .join(" ")
                });
            }
            _ => return None,
        };
    }
}

fn owner_returns_its_one_number_type(owner: &FunctionSummary, index: &RustIndex) -> bool {
    let FunctionContainer::Inherent { self_ty } = &owner.item.container else {
        return false;
    };
    let returns_own_type = || {
        let parse = parse_clean_source_file_memoized(owner.body.as_str())?;
        let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
        let returned = function.ret_type()?.ty()?.syntax().text().to_string();
        Some(returned == "Self" || returned == *self_ty)
    };
    !owner.item.has_self_param
        && returns_own_type().unwrap_or(false)
        && holds_one_number(self_ty, index).unwrap_or(false)
}

/// Whether `ty` is the workspace's one struct of that name and has exactly
/// one field, of a primitive number type.
fn holds_one_number(ty: &str, index: &RustIndex) -> Option<bool> {
    let mut found = None;
    for facts in index.files().values() {
        let source = facts.data().source.as_ref();
        if !source.contains("struct") || !source.contains(ty) {
            continue;
        }
        let parse = parse_clean_source_file_memoized(source)?;
        for item in parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Struct::cast)
            .filter(|item| item.name().is_some_and(|name| name.text() == ty))
        {
            if found.is_some() || item.generic_param_list().is_some() {
                return None;
            }
            let fields = match item.field_list()? {
                ast::FieldList::RecordFieldList(list) => list
                    .fields()
                    .map(|field| Some(field.ty()?.syntax().text().to_string()))
                    .collect::<Option<Vec<_>>>()?,
                ast::FieldList::TupleFieldList(list) => list
                    .fields()
                    .map(|field| Some(field.ty()?.syntax().text().to_string()))
                    .collect::<Option<Vec<_>>>()?,
            };
            found =
                Some(matches!(fields.as_slice(), [only] if NUMBER_TYPES.contains(&only.as_str())));
        }
    }
    found
}

#[cfg(test)]
mod tests;
