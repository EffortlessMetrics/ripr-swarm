//! A shorthand expression names a local. Tie its occupied source position to
//! a field of the record returned by the resolved, directly called owner.

use super::super::owner_pin::{
    OwnerPinSyntax, targeted_free_call_reaches_owner, targeted_name_is_alias,
};
use crate::analysis::facts::{FunctionContainer, FunctionFact, ProbeShapeKind, TestFact};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, TextSize,
    ast::{self, HasAttrs, HasName},
};

pub(super) fn eligible(
    test: &TestFact,
    field: &str,
    owner: &FunctionFact,
    line: usize,
    index: &RustIndex,
) -> bool {
    returned_field(field, owner, line, index).is_some()
        && targeted_free_call_reaches_owner(test, owner, None, index, &OwnerPinSyntax::default())
}

fn returned_field(field: &str, owner: &FunctionFact, line: usize, index: &RustIndex) -> Option<()> {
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
    // The trait may itself be imported under an alias. Its method still has
    // the name serialize. An aliased receiver cannot establish a plain field.
    if index.functions().iter().any(|function| {
        let FunctionContainer::TraitImpl { self_ty, .. } = &function.item.container else {
            return false;
        };
        if function.name != "serialize" {
            return false;
        }
        let path = self_ty.split('<').next().unwrap_or(self_ty).trim();
        let receiver = path.rsplit("::").next().unwrap_or(path).trim();
        receiver == name || targeted_name_is_alias(index, receiver)
    }) {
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
        .then_some(())
}
