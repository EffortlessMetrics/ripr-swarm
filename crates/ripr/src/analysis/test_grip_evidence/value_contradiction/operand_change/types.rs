//! The structs and enums of the owner's file, with the types their fields have.
//!
//! A number in a field is held to the type the field declares: `200 + 100` has
//! a value in a `u16` field and panics in a `u8` one. So a struct or an enum is
//! read only when the owner's file declares it, once, at the top, and with no
//! parameter but a lifetime. #21660: an enum's value is the path of its variant
//! (`Kind::High`), with the fields the variant carries.

use super::agreement::{Seeds, combinations};
use super::body_owner::Declared;
use super::constants::touches;
use super::{BTreeMap, Operand, literal_value};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, ast,
    ast::{HasAttrs, HasGenericArgs, HasGenericParams, HasModuleItem, HasName},
};
use std::cell::RefCell;
use std::rc::Rc;

/// The type a bare name stands for, when it is one that is read.
pub(super) type Named<'a> = dyn Fn(&str) -> Option<Declared> + 'a;

/// The structs and enums of one file, each read when a type first names it.
#[derive(Default)]
pub(super) struct Types {
    source: String,
    changed: Option<Vec<usize>>,
    read: RefCell<BTreeMap<String, Option<Rc<Shape>>>>,
}

/// A struct's or an enum's name, with its fields' declared types.
#[derive(Debug)]
pub(super) struct Shape {
    name: String,
    form: Form,
    has_default: bool,
    has_equality: bool,
}

type Fields = BTreeMap<String, Declared>;

#[derive(Debug)]
enum Form {
    Struct(Fields),
    Enum(Vec<Variant>),
}

#[derive(Debug)]
struct Variant {
    name: String,
    fields: Fields,
    /// What `as` gives.
    number: Option<i128>,
    is_default: bool,
}

thread_local! {
    /// The file last asked about. Each test of an owner asks about one file.
    static LAST: RefCell<Option<Rc<Types>>> = const { RefCell::new(None) };
}

impl Types {
    /// The types of `source`. `changed` holds the lines the diff touches, and
    /// is `None` when the diff is not at hand.
    pub(super) fn of(source: &str, changed: Option<&[usize]>) -> Rc<Self> {
        LAST.with(|last| {
            if let Some(known) = &*last.borrow()
                && known.changed.as_deref() == changed
                && known.source == source
            {
                return Rc::clone(known);
            }
            let types = Rc::new(Self {
                source: source.to_string(),
                changed: changed.map(<[usize]>::to_vec),
                read: RefCell::default(),
            });
            *last.borrow_mut() = Some(Rc::clone(&types));
            types
        })
    }

    /// The type `name` as a parameter, a field or a result declares it.
    ///
    /// `dyn Clock` is one of the types the file gives that trait of its own to.
    pub(super) fn named(&self, name: &str) -> Option<Declared> {
        match name.strip_prefix("dyn ") {
            Some(of) => Some(self.with_trait(of))
                .filter(|types| !types.is_empty())
                .map(Declared::Object),
            None => self.shape(name).map(Declared::Record),
        }
    }

    /// The types the file implements its trait `name` for. None when one of
    /// them is not read.
    fn with_trait(&self, name: &str) -> Vec<Rc<Shape>> {
        let Some(parse) = parse_clean_source_file_memoized(&self.source) else {
            return Vec::new();
        };
        let file = parse.tree();
        let declared = file
            .items()
            .filter(|item| {
                matches!(item, ast::Item::Trait(of)
                    if of.name().is_some_and(|of| of.text() == name))
            })
            .count();
        if declared != 1 {
            return Vec::new();
        }
        file.syntax()
            .descendants()
            .filter_map(ast::Impl::cast)
            .filter(|given| given.trait_().and_then(|of| bare_name(&of)).as_deref() == Some(name))
            .map(|given| self.shape(&bare_name(&given.self_ty()?)?))
            .collect::<Option<_>>()
            .unwrap_or_default()
    }

    /// The type of a value that names it by `path`: a struct, or an enum by
    /// one of its variants.
    pub(super) fn of_value(&self, path: &str) -> Option<Rc<Shape>> {
        if let Some((of, name)) = variant_path(path)
            && let Some(shape) = self.shape(of)
            && shape.variant(name).is_some()
        {
            return Some(shape);
        }
        self.shape(last_name(path))
            .filter(|shape| matches!(shape.form, Form::Struct(_)))
    }

    /// Whether `item` of another file has the name of a type of this one and is
    /// not that type, which stands here when the owner's file imports it.
    pub(super) fn declares_otherwise(&self, item: &ast::Adt) -> bool {
        item.name()
            .is_some_and(|name| self.shape(name.text()).is_some())
            && !self.source.contains(&item.syntax().text().to_string())
    }

    /// The value `name` spells when it is a struct without fields.
    pub(super) fn unit(&self, name: &str) -> Option<Operand> {
        matches!(&self.shape(name)?.form, Form::Struct(fields) if fields.is_empty())
            .then(|| Operand::Record(name.to_string(), BTreeMap::new()))
    }

    pub(super) fn shape(&self, name: &str) -> Option<Rc<Shape>> {
        if let Some(known) = self.read.borrow().get(name) {
            return known.clone();
        }
        // A type inside itself is not read there.
        self.read.borrow_mut().insert(name.to_string(), None);
        let shape = self.find(name).map(Rc::new);
        self.read
            .borrow_mut()
            .insert(name.to_string(), shape.clone());
        shape
    }

    fn find(&self, name: &str) -> Option<Shape> {
        if self.source.is_empty() {
            return None;
        }
        let parse = parse_clean_source_file_memoized(&self.source)?;
        let file = parse.tree();
        let mut declared = file
            .syntax()
            .descendants()
            .filter_map(ast::Adt::cast)
            .filter(|item| item.name().is_some_and(|of| of.text() == name));
        let (Some(item), None) = (declared.next(), declared.next()) else {
            return None;
        };
        if !has_only_lifetimes(&item) || item.syntax().parent()? != *file.syntax() {
            return None;
        }
        let derives = |of: &str| {
            item.attrs()
                .filter(|attribute| attribute.simple_name().is_some_and(|name| name == "derive"))
                .any(|attribute| {
                    attribute
                        .syntax()
                        .text()
                        .to_string()
                        .split(|letter: char| !letter.is_alphanumeric())
                        .any(|word| word == of)
                })
        };
        let form = match &item {
            ast::Adt::Struct(item) => Form::Struct(self.fields(item.field_list())?),
            ast::Adt::Enum(item) => {
                // On the old version the enum may have had other variants, and
                // an attribute may take one out.
                if touches(&self.source, item.syntax(), self.changed.as_deref()?)
                    || item.syntax().text().to_string().contains("cfg")
                {
                    return None;
                }
                Form::Enum(self.variants(item)?)
            }
            ast::Adt::Union(_) => return None,
        };
        Some(Shape {
            name: name.to_string(),
            form,
            has_default: derives("Default"),
            has_equality: derives("PartialEq"),
        })
    }

    fn variants(&self, item: &ast::Enum) -> Option<Vec<Variant>> {
        let mut next = Some(0);
        item.variant_list()?
            .variants()
            .map(|variant| {
                let number = match variant.const_arg() {
                    Some(given) => match given.expr() {
                        Some(ast::Expr::Literal(given)) => match literal_value(&given) {
                            Some(Operand::Int { value, .. }) => Some(value),
                            _ => None,
                        },
                        _ => None,
                    },
                    None => next,
                };
                next = number.and_then(|number| number.checked_add(1));
                Some(Variant {
                    name: variant.name()?.text().to_string(),
                    fields: self.fields(variant.field_list())?,
                    number,
                    is_default: variant.attrs().any(|attribute| {
                        attribute
                            .simple_name()
                            .is_some_and(|name| name == "default")
                    }),
                })
            })
            .collect()
    }

    /// The fields by name, a tuple's by position.
    fn fields(&self, list: Option<ast::FieldList>) -> Option<Fields> {
        let read = |ty: Option<ast::Type>| Some(Declared::read(&ty?, &|name| self.named(name)));
        match list {
            None => Some(Fields::new()),
            Some(ast::FieldList::RecordFieldList(list)) => list
                .fields()
                .map(|field| Some((field.name()?.text().to_string(), read(field.ty())?)))
                .collect(),
            Some(ast::FieldList::TupleFieldList(list)) => list
                .fields()
                .enumerate()
                .map(|(position, field)| Some((position.to_string(), read(field.ty())?)))
                .collect(),
        }
    }

    /// Whether two paths name one variant. `None` unless both name a variant
    /// of one enum that is read.
    pub(super) fn is_same_variant(&self, left: &str, right: &str) -> Option<bool> {
        let (of, left) = variant_path(left)?;
        let (other, right) = variant_path(right)?;
        let shape = self.shape(of).filter(|_| of == other)?;
        Some(shape.variant(left)?.name == shape.variant(right)?.name)
    }

    /// Whether `path` names the struct of a value that names it by `of`.
    pub(super) fn is_same_struct(&self, path: &str, of: &str) -> bool {
        let name = last_name(path);
        name == last_name(of)
            && self
                .shape(name)
                .is_some_and(|shape| matches!(shape.form, Form::Struct(_)))
    }

    /// Whether `==` compares the variant that `path` names field by field.
    pub(super) fn is_compared_by_value(&self, path: &str) -> bool {
        variant_path(path)
            .and_then(|(of, name)| {
                let shape = self.shape(of)?;
                let is_plain = shape.variant(name)?.fields.values().all(Declared::is_plain);
                Some(shape.has_equality && is_plain)
            })
            .unwrap_or(false)
    }

    /// `value` with each type under its plain name, when `==` tells it from
    /// every other value: no constant that stands for a value it does not
    /// spell, and no type whose `==` is written by hand. `None` otherwise.
    pub(super) fn settled(&self, value: &Operand) -> Option<Operand> {
        let all = |held: &[Operand]| -> Option<Vec<Operand>> {
            held.iter().map(|value| self.settled(value)).collect()
        };
        let held = |value: &Operand| Some(Box::new(self.settled(value)?));
        Some(match value {
            Operand::Int { .. } | Operand::Bool(_) | Operand::Text(_) => value.clone(),
            Operand::Float(number) if !number.is_rough() => value.clone(),
            Operand::Empty(_) | Operand::Maybe(None) => Operand::Maybe(None),
            Operand::Maybe(Some(value)) => Operand::Maybe(Some(held(value)?)),
            Operand::Outcome(Ok(value)) => Operand::Outcome(Ok(held(value)?)),
            Operand::Outcome(Err(value)) => Operand::Outcome(Err(held(value)?)),
            Operand::List(values) => Operand::List(all(values)?),
            Operand::Vector(values) => Operand::Vector(all(values)?),
            Operand::Record(path, fields) => {
                let fields = fields
                    .iter()
                    .map(|(name, value)| Some((name.clone(), self.settled(value)?)))
                    .collect::<Option<_>>()?;
                Operand::Record(self.plain_name(path)?, fields)
            }
            Operand::Path(path) => Operand::Path(self.plain_name(path)?),
            Operand::Keyed(entries)
                if entries
                    .operands()
                    .all(|value| self.settled(value).as_ref() == Some(value)) =>
            {
                value.clone()
            }
            _ => return None,
        })
    }

    /// `State::Idle` or `Point` for a path to it, when its type derives `==`.
    fn plain_name(&self, path: &str) -> Option<String> {
        if let Some(("Ordering", name @ ("Less" | "Equal" | "Greater"))) = variant_path(path)
            && self.shape("Ordering").is_none()
            && !self.source.contains("enum Ordering")
        {
            return Some(format!("Ordering::{name}"));
        }
        let shape = self.of_value(path).filter(|shape| shape.has_equality)?;
        Some(match variant_path(path) {
            Some((_, name)) if shape.variant(name).is_some() => format!("{}::{name}", shape.name),
            _ => shape.name.clone(),
        })
    }

    /// What `Kind::High as i32` starts from.
    pub(super) fn number(&self, path: &str) -> Option<i128> {
        let (of, name) = variant_path(path)?;
        self.shape(of)?.variant(name)?.number
    }
}

impl Shape {
    pub(super) fn name(&self) -> &str {
        &self.name
    }

    /// Values of this type to try an owner on, with the fields that are read.
    pub(super) fn samples(&self, seeds: &Seeds) -> Vec<Operand> {
        match &self.form {
            Form::Struct(fields) => samples_of(fields, seeds)
                .map(|fields| Operand::Record(self.name.clone(), fields))
                .collect(),
            Form::Enum(variants) => variants
                .iter()
                .flat_map(|variant| {
                    samples_of(&variant.fields, seeds)
                        .map(|fields| self.of_variant(variant, fields))
                        .collect::<Vec<_>>()
                })
                .collect(),
        }
    }

    /// `before`, with the fields this type reads as `after` holds them.
    pub(super) fn updated(&self, before: Operand, after: Operand) -> Option<Operand> {
        let after = self.hold(after, false)?;
        if matches!(self.form, Form::Enum(_)) {
            return Some(after);
        }
        let (Operand::Record(path, mut fields), Operand::Record(_, after)) = (before, after) else {
            return None;
        };
        fields.extend(after);
        Some(Operand::Record(path, fields))
    }

    /// `value` as this type holds it, without the fields whose type is not
    /// read unless `whole` asks for them as they are. `None` when it is not a
    /// literal of this type.
    pub(super) fn hold(&self, value: Operand, whole: bool) -> Option<Operand> {
        let (path, given) = match value {
            Operand::Record(path, given) => (path, given),
            Operand::Path(path) => (path, BTreeMap::new()),
            _ => return None,
        };
        let variants = match &self.form {
            Form::Struct(fields) => {
                return (last_name(&path) == self.name && (fields.is_empty() || !given.is_empty()))
                    .then(|| held(fields, given, whole))?
                    .map(|fields| Operand::Record(path, fields));
            }
            Form::Enum(variants) => variants,
        };
        let (of, name) = variant_path(&path)?;
        let variant = variants
            .iter()
            .find(|variant| of == self.name && variant.name == name)?;
        (variant.fields.len() == given.len())
            .then(|| held(&variant.fields, given, whole))?
            .map(|fields| self.of_variant(variant, fields))
    }

    /// What `#[derive(Default)]` gives.
    pub(super) fn default_value(&self) -> Option<Operand> {
        if !self.has_default {
            return None;
        }
        match &self.form {
            Form::Struct(fields) => {
                let fields = fields
                    .iter()
                    .map(|(name, declared)| Some((name.clone(), declared.default_value()?)))
                    .collect::<Option<_>>()?;
                Some(Operand::Record(self.name.clone(), fields))
            }
            Form::Enum(variants) => variants
                .iter()
                .find(|variant| variant.is_default)
                .map(|variant| self.of_variant(variant, BTreeMap::new())),
        }
    }

    fn variant(&self, name: &str) -> Option<&Variant> {
        match &self.form {
            Form::Struct(_) => None,
            Form::Enum(variants) => variants.iter().find(|variant| variant.name == name),
        }
    }

    fn of_variant(&self, variant: &Variant, fields: BTreeMap<String, Operand>) -> Operand {
        let path = format!("{}::{}", self.name, variant.name);
        if variant.fields.is_empty() {
            Operand::Path(path)
        } else {
            Operand::Record(path, fields)
        }
    }
}

/// Each of the `given` fields as its declared type holds it.
fn held(
    fields: &Fields,
    given: BTreeMap<String, Operand>,
    whole: bool,
) -> Option<BTreeMap<String, Operand>> {
    let mut held = BTreeMap::new();
    for (name, value) in given {
        let declared = fields.get(&name)?;
        if whole {
            held.insert(name, declared.hold_whole(value)?);
        } else if declared.is_typed() {
            held.insert(name, declared.hold(value)?);
        }
    }
    Some(held)
}

fn samples_of(fields: &Fields, seeds: &Seeds) -> impl Iterator<Item = BTreeMap<String, Operand>> {
    let (names, choices): (Vec<_>, Vec<_>) = fields
        .iter()
        .filter(|(_, declared)| declared.is_typed())
        .map(|(name, declared)| (name.clone(), declared.samples(seeds)))
        .unzip();
    combinations(&choices)
        .map(|values| names.iter().cloned().zip(values).collect())
        .collect::<Vec<_>>()
        .into_iter()
}

/// `Kind` and `High` of `app::Kind::High`.
fn variant_path(path: &str) -> Option<(&str, &str)> {
    let (of, name) = path.rsplit_once("::")?;
    Some((last_name(of), name))
}

fn last_name(path: &str) -> &str {
    path.rsplit("::").next().unwrap_or(path)
}

fn has_only_lifetimes(item: &ast::Adt) -> bool {
    item.generic_param_list().is_none_or(|list| {
        list.generic_params()
            .all(|param| matches!(param, ast::GenericParam::LifetimeParam(_)))
    })
}

/// The bare name `C` that `C`, `&C`, `&mut C` or `C<'a>` spells.
pub(super) fn bare_name(ty: &ast::Type) -> Option<String> {
    match ty {
        ast::Type::RefType(reference) => match reference.ty()? {
            ast::Type::RefType(_) => None,
            of => bare_name(&of),
        },
        ast::Type::PathType(of) => {
            let path = of.path()?;
            let segment = path.segment()?;
            let is_plain = segment.generic_arg_list().is_none_or(|list| {
                list.generic_args()
                    .all(|argument| matches!(argument, ast::GenericArg::LifetimeArg(_)))
            });
            (path.qualifier().is_none() && is_plain)
                .then(|| segment.name_ref().map(|name| name.text().to_string()))?
        }
        _ => None,
    }
}

/// The names of the structs and enums at the top of `file`.
pub(super) fn declared_types(file: &ast::SourceFile) -> Vec<String> {
    file.items()
        .filter_map(|item| match item {
            ast::Item::Struct(item) => Some(item.name()?.text().to_string()),
            ast::Item::Enum(item) => Some(item.name()?.text().to_string()),
            _ => None,
        })
        .collect()
}

/// What a type parameter, or an `impl Trait`, with these bounds holds. A value
/// that the function can only clone, compare or print keeps what the call
/// spells, and one it reads as a text is one.
/// `named` gives what a trait of the file stands for.
pub(super) fn bounded(
    bounds: impl Iterator<Item = ast::TypeBoundList>,
    named: &Named<'_>,
) -> Declared {
    let mut is_text = false;
    let mut object = None;
    let mut items = None;
    for bound in bounds.flat_map(|list| list.bounds()) {
        if let Some(of) = super::early_exits::item_of(&bound) {
            items = Some(Declared::List(Box::new(Declared::read(&of, named))));
            continue;
        }
        let text: String = bound
            .syntax()
            .text()
            .to_string()
            .split_whitespace()
            .collect();
        match text.as_str() {
            "AsRef<str>" | "Into<String>" => is_text = true,
            "Clone" | "Copy" | "PartialEq" | "Eq" | "PartialOrd" | "Ord" | "Debug" | "Display"
            | "ToString" | "Hash" | "Send" | "Sync" | "std::fmt::Debug" | "std::fmt::Display"
            | "fmt::Debug" | "fmt::Display" | "std::hash::Hash" => {}
            lifetime if lifetime.starts_with('\'') => {}
            operator if is_an_operator(operator) => {}
            of => match named(&format!("dyn {of}")) {
                Some(declared) if object.is_none() => object = Some(declared),
                _ => return Declared::Other,
            },
        }
    }
    if let Some(items) = items {
        if is_text || object.is_some() {
            Declared::Other
        } else {
            items
        }
    } else if let Some(object) = object {
        if is_text { Declared::Other } else { object }
    } else if is_text {
        Declared::Text
    } else {
        Declared::Any
    }
}

/// `Add<Output=T>`: a number that is passed has its operators.
fn is_an_operator(bound: &str) -> bool {
    let bound = bound
        .trim_start_matches("std::")
        .trim_start_matches("core::")
        .trim_start_matches("ops::");
    let name = bound.split('<').next().unwrap_or_default();
    ["Add", "Sub", "Mul", "Div", "Rem", "Neg"]
        .iter()
        .any(|operator| name.strip_suffix("Assign").unwrap_or(name) == *operator)
}
