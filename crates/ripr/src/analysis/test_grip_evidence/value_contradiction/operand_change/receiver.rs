//! #20969: the struct a changed method reads as `self`.
//!
//! The test spells the receiver as a struct literal. Its fields are read only
//! when the owner's file declares the struct, once and without a type
//! parameter, so that each number is held to the type its field has: `200 + 100`
//! has a value in a `u16` field and panics in a `u8` one.
//!
//! `Counter::new(2)` is read by running `new`, when the type has one such
//! function and its body is one the evaluation reads.
//!
//! A function outside an `impl` that takes such a struct (`f(&c)`,
//! `f(&mut c)`) is read the same way.

use super::agreement::{Seeds, combinations};
use super::body_owner::{Body, Declared};
use super::{BTreeMap, Operand, Reading, Version};
use crate::analysis::facts::{FunctionImplContext, FunctionSummary};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxNode, ast,
    ast::{HasGenericArgs, HasGenericParams, HasModuleItem, HasName},
};
use std::cell::RefCell;
use std::rc::Rc;

/// The type a method's `impl` names, or a function's parameter has.
pub(super) struct Receiver {
    shape: Rc<Shape>,
    /// The changed function's own name, for an associated one.
    owner: Option<String>,
    /// The other functions of the type that take no receiver, by name.
    constructors: BTreeMap<String, Body>,
}

/// A struct's name, with its fields' declared types.
#[derive(Debug)]
pub(super) struct Shape {
    name: String,
    fields: BTreeMap<String, Declared>,
}

/// What [`Receiver::read`] last read, by the source, the owner's name and first
/// line, and its `impl` type. Two modules of a file may each have a `total`.
type LastRead = (
    String,
    (String, usize),
    Option<String>,
    Option<Rc<Receiver>>,
);

thread_local! {
    /// Every assertion of every related test asks for the same receiver, and a
    /// file of many tests is past the size the parse memo keeps. One entry is
    /// enough, since the assertions on one owner are read one after another.
    static LAST_READ: RefCell<Option<LastRead>> = const { RefCell::new(None) };
}

impl Receiver {
    /// The receiver of `owner` in its file's `source`, read once for all the
    /// assertions on the owner.
    pub(super) fn of(owner: &FunctionSummary, source: &str) -> Option<Rc<Self>> {
        let self_type = match &owner.impl_context {
            FunctionImplContext::Impl { self_type } => Some(self_type),
            _ => None,
        };
        LAST_READ.with(|last| {
            if let Some((read, (name, line), of, receiver)) = &*last.borrow()
                && *name == owner.name
                && *line == owner.start_line
                && of.as_ref() == self_type
                && read == source
            {
                return receiver.clone();
            }
            let receiver = Self::read(owner, source).map(Rc::new);
            *last.borrow_mut() = Some((
                source.to_string(),
                (owner.name.clone(), owner.start_line),
                self_type.cloned(),
                receiver.clone(),
            ));
            receiver
        })
    }

    /// `None` for a function outside an `impl` that takes no struct, and where
    /// another method of the type has the owner's name, since a call does not
    /// say which it runs.
    fn read(owner: &FunctionSummary, source: &str) -> Option<Self> {
        let parse = parse_clean_source_file_memoized(source)?;
        let file = parse.tree();
        let (self_type, associated) = match &owner.impl_context {
            FunctionImplContext::Impl { self_type } => (self_type.clone(), true),
            _ => (parameter_struct(owner, &file)?, false),
        };
        let mut structs = file
            .syntax()
            .descendants()
            .filter_map(ast::Struct::cast)
            .filter(|item| {
                item.name()
                    .is_some_and(|name| name.text() == self_type.as_str())
            });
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
        if associated && functions.get(&owner.name).map(Vec::len) != Some(1) {
            return None;
        }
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
        let shape = Rc::new(Shape {
            name: self_type.clone(),
            fields,
        });
        let constructors = functions
            .into_iter()
            .filter(|(name, _)| !associated || *name != owner.name)
            .filter_map(|(name, functions)| {
                let [function] = functions.as_slice() else {
                    return None;
                };
                let list = function.param_list()?;
                (list.self_param().is_none())
                    .then(|| Body::read(&spelled_out(function.syntax(), &self_type), Some(&shape)))?
                    .map(|body| (name, body))
            })
            .collect();
        Some(Self {
            shape,
            owner: associated.then(|| owner.name.clone()),
            constructors,
        })
    }

    /// `text`, a version of the changed function, with this type's name in place
    /// of `Self`.
    pub(super) fn spell_out(&self, text: &str) -> String {
        parse_clean_source_file_memoized(text).map_or_else(
            || text.to_string(),
            |parse| spelled_out(parse.tree().syntax(), &self.shape.name),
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
        if of.text() != self.shape.name {
            return None;
        }
        let name = path.segment()?.name_ref()?;
        if self
            .owner
            .as_deref()
            .is_some_and(|owner| name.text() == owner)
        {
            let owner = reading.body_owner.as_ref()?;
            return owner.at(reading, version, None, arguments);
        }
        self.constructors
            .get(name.text())?
            .at(reading, version, None, arguments)
    }

    pub(super) fn shape(&self) -> &Rc<Shape> {
        &self.shape
    }
}

impl Shape {
    /// Whether `ty`, or what it refers to, is this struct by its bare name.
    pub(super) fn is_of(&self, ty: &ast::Type) -> bool {
        struct_name(ty).is_some_and(|name| name == self.name)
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

/// The struct that a parameter of `owner`, a function of the file itself, names.
fn parameter_struct(owner: &FunctionSummary, file: &ast::SourceFile) -> Option<String> {
    let mut named = file.items().filter_map(|item| match item {
        ast::Item::Fn(function) => {
            (function.name()?.text() == owner.name.as_str()).then_some(function)
        }
        _ => None,
    });
    let (Some(function), None) = (named.next(), named.next()) else {
        return None;
    };
    let structs: Vec<String> = file
        .items()
        .filter_map(|item| match item {
            ast::Item::Struct(item) => Some(item.name()?.text().to_string()),
            _ => None,
        })
        .collect();
    function
        .param_list()?
        .params()
        .filter_map(|param| struct_name(&param.ty()?))
        .find(|name| structs.contains(name))
}

/// The bare name `C` that `C`, `&C` or `&mut C` spells.
fn struct_name(ty: &ast::Type) -> Option<String> {
    match ty {
        ast::Type::RefType(reference) => match reference.ty()? {
            ast::Type::RefType(_) => None,
            of => struct_name(&of),
        },
        ast::Type::PathType(of) => {
            let path = of.path()?;
            let segment = path.segment()?;
            (path.qualifier().is_none() && segment.generic_arg_list().is_none())
                .then(|| segment.name_ref().map(|name| name.text().to_string()))?
        }
        _ => None,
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
