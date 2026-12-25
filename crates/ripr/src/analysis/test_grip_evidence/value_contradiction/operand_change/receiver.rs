//! #20969: the struct a changed method reads as `self`.
//!
//! The test spells the receiver as a struct literal. Its fields are read only
//! when the owner's file declares the struct, once and without a type
//! parameter, so that each number is held to the type its field has: `200 + 100`
//! has a value in a `u16` field and panics in a `u8` one.
//!
//! `Counter::new(2)` is read by running `new`, when the type has one such
//! function and its body is one the evaluation reads.

use super::agreement::{Seeds, combinations};
use super::body_owner::{Body, Declared};
use super::{BTreeMap, Operand, Reading, Version};
use crate::analysis::facts::{FunctionImplContext, FunctionSummary};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxNode, ast,
    ast::{HasGenericParams, HasModuleItem, HasName},
};

/// The type a method's `impl` names, with its fields' declared types.
pub(super) struct Receiver {
    name: String,
    fields: BTreeMap<String, Declared>,
    /// The changed function's own name.
    owner: String,
    /// The other functions of the type that take no receiver, by name.
    constructors: BTreeMap<String, Body>,
}

impl Receiver {
    /// `None` for a function outside an `impl`, and where another method of the
    /// type has the owner's name, since a call does not say which it runs.
    pub(super) fn read(owner: &FunctionSummary, source: &str) -> Option<Self> {
        let FunctionImplContext::Impl { self_type } = &owner.impl_context else {
            return None;
        };
        let parse = parse_clean_source_file_memoized(source)?;
        let file = parse.tree();
        let mut structs = file
            .syntax()
            .descendants()
            .filter_map(ast::Struct::cast)
            .filter(|item| item.name().is_some_and(|name| name.text() == self_type));
        let (Some(item), None) = (structs.next(), structs.next()) else {
            return None;
        };
        if item.generic_param_list().is_some() || item.syntax().parent()? != *file.syntax() {
            return None;
        }
        // An item macro may write another method of any name.
        if file
            .items()
            .any(|item| matches!(item, ast::Item::MacroCall(_)))
        {
            return None;
        }
        let mut functions: BTreeMap<String, Vec<ast::Fn>> = BTreeMap::new();
        for item in file.syntax().descendants().filter_map(ast::Impl::cast) {
            if item
                .self_ty()
                .is_some_and(|ty| ty.syntax().text() != self_type.as_str())
            {
                continue;
            }
            for item in item.assoc_item_list()?.assoc_items() {
                match item {
                    ast::AssocItem::Fn(function) => functions
                        .entry(function.name()?.text().to_string())
                        .or_default()
                        .push(function),
                    ast::AssocItem::MacroCall(_) => return None,
                    _ => {}
                }
            }
        }
        if functions.get(&owner.name).map(Vec::len) != Some(1) {
            return None;
        }
        let constructors = functions
            .into_iter()
            .filter(|(name, _)| *name != owner.name)
            .filter_map(|(name, functions)| {
                let [function] = functions.as_slice() else {
                    return None;
                };
                let list = function.param_list()?;
                (list.self_param().is_none())
                    .then(|| Body::read(&spelled_out(function.syntax(), self_type)))?
                    .map(|body| (name, body))
            })
            .collect();
        let fields = match item.field_list()? {
            ast::FieldList::RecordFieldList(list) => list
                .fields()
                .map(|field| {
                    Some((
                        field.name()?.text().to_string(),
                        Declared::read(&field.ty()?),
                    ))
                })
                .collect::<Option<_>>()?,
            ast::FieldList::TupleFieldList(list) => list
                .fields()
                .enumerate()
                .map(|(position, field)| Some((position.to_string(), Declared::read(&field.ty()?))))
                .collect::<Option<_>>()?,
        };
        Some(Self {
            name: self_type.clone(),
            fields,
            owner: owner.name.clone(),
            constructors,
        })
    }

    /// `text`, a version of the changed function, with this type's name in place
    /// of `Self`.
    pub(super) fn spell_out(&self, text: &str) -> String {
        parse_clean_source_file_memoized(text).map_or_else(
            || text.to_string(),
            |parse| spelled_out(parse.tree().syntax(), &self.name),
        )
    }

    /// The value of `Counter::new(2)`. The changed function has one for each
    /// version.
    pub(super) fn constructed(
        &self,
        reading: &Reading<'_>,
        version: Version,
        callee: &ast::Expr,
        arguments: Vec<Operand>,
    ) -> Option<Operand> {
        let ast::Expr::PathExpr(callee) = callee else {
            return None;
        };
        let path = callee.path()?;
        let of = path.qualifier()?.segment()?.name_ref()?;
        if of.text() != self.name {
            return None;
        }
        let name = path.segment()?.name_ref()?;
        if name.text() == self.owner {
            let owner = reading.body_owner.as_ref()?;
            return owner.at(reading, version, None, arguments);
        }
        self.constructors
            .get(name.text())?
            .at(reading, version, None, arguments)
    }

    /// Values of this type to try an owner on, with the fields that are read.
    pub(super) fn samples(&self, seeds: &Seeds) -> Vec<Operand> {
        let (names, choices): (Vec<_>, Vec<_>) = self
            .fields
            .iter()
            .filter(|(_, declared)| declared.is_typed())
            .map(|(name, declared)| (name, declared.samples(seeds)))
            .unzip();
        combinations(&choices)
            .map(|values| {
                let fields = names.iter().map(|name| (*name).clone()).zip(values);
                Operand::Record(self.name.clone(), fields.collect())
            })
            .collect()
    }

    /// `before`, with the fields this type reads as `after` holds them.
    pub(super) fn updated(&self, before: Operand, after: Operand) -> Option<Operand> {
        let (Operand::Record(path, mut fields), Operand::Record(_, after)) =
            (before, self.hold(after)?)
        else {
            return None;
        };
        fields.extend(after);
        Some(Operand::Record(path, fields))
    }

    /// `value` as this type holds it, without the fields whose type is not
    /// read. `None` when it is not a literal of this type.
    pub(super) fn hold(&self, value: Operand) -> Option<Operand> {
        let Operand::Record(path, given) = value else {
            return None;
        };
        if path.rsplit("::").next() != Some(self.name.as_str()) {
            return None;
        }
        let mut fields = BTreeMap::new();
        for (name, value) in given {
            let declared = self.fields.get(&name)?;
            if declared.is_typed() {
                fields.insert(name, declared.hold(value)?);
            }
        }
        Some(Operand::Record(path, fields))
    }
}

/// The text of `node` with the type's name in place of `Self`.
fn spelled_out(node: &SyntaxNode, name: &str) -> String {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .map(|token| match token.text() {
            "Self" => name.to_string(),
            text => text.to_string(),
        })
        .collect()
}
