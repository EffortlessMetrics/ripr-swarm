//! What the owner's file declares at its root: the structs, functions and
//! constants a run may use beside the owner.

use super::machine::Function;
use super::value::{Type, compact};
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasAttrs, HasGenericParams, HasName},
};

/// The items of one file. Without a file, as when the diff changes it beyond
/// the owner's line, there are none.
#[derive(Default)]
pub(super) struct Scope {
    items: Vec<ast::Item>,
}

/// A struct. The fields of a tuple struct are named `0`, `1` and so on.
pub(super) struct Declared {
    pub(super) is_tuple: bool,
    pub(super) fields: Vec<(String, Type)>,
    derives: String,
}

impl Declared {
    pub(super) fn derives(&self, name: &str) -> bool {
        self.derives
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|word| word == name)
    }
}

impl Scope {
    pub(super) fn new(items: impl Iterator<Item = ast::Item>) -> Self {
        Self {
            items: items.collect(),
        }
    }

    /// The one free function `name`; `types` has the structs it may take.
    pub(super) fn free_function(&self, name: &str, types: &Self) -> Option<Function> {
        let mut found = self.items.iter().filter_map(|item| match item {
            ast::Item::Fn(function) if function.name()?.text() == name => Some(function),
            _ => None,
        });
        match (found.next(), found.next()) {
            (Some(function), None) => Function::read(function, None, types),
            _ => None,
        }
    }

    fn structs(&self, name: &str) -> impl Iterator<Item = &ast::Struct> {
        self.items.iter().filter_map(move |item| match item {
            ast::Item::Struct(item) if item.name()?.text() == name => Some(item),
            _ => None,
        })
    }

    pub(super) fn is_record(&self, name: &str) -> bool {
        self.structs(name).next().is_some()
    }

    pub(super) fn ty(&self, ty: &ast::Type, this: Option<&str>) -> Option<Type> {
        Type::read(ty, this, &|name| self.is_record(name))
    }

    /// The one struct called `name`, when nothing about it depends on the
    /// build or on a type parameter.
    pub(super) fn record(&self, name: &str) -> Option<Declared> {
        let mut found = self.structs(name);
        let (Some(item), None) = (found.next(), found.next()) else {
            return None;
        };
        if item.generic_param_list().is_some() {
            return None;
        }
        let mut derives = String::new();
        for attribute in item.attrs() {
            match attribute.simple_name()?.as_str() {
                "derive" => derives.push_str(&attribute.syntax().text().to_string()),
                "doc" | "allow" | "must_use" | "non_exhaustive" => {}
                _ => return None,
            }
        }
        let is_tuple = matches!(item.field_list(), Some(ast::FieldList::TupleFieldList(_)));
        let mut fields = Vec::new();
        match item.field_list()? {
            ast::FieldList::RecordFieldList(list) => {
                for field in list.fields() {
                    if field.attrs().next().is_some() {
                        return None;
                    }
                    fields.push((
                        field.name()?.text().to_string(),
                        self.ty(&field.ty()?, Some(name))?,
                    ));
                }
            }
            ast::FieldList::TupleFieldList(list) => {
                for (at, field) in list.fields().enumerate() {
                    if field.attrs().next().is_some() {
                        return None;
                    }
                    fields.push((at.to_string(), self.ty(&field.ty()?, Some(name))?));
                }
            }
        }
        Some(Declared {
            is_tuple,
            fields,
            derives,
        })
    }

    /// The one function `name` of the struct `this`.
    pub(super) fn function(&self, this: &str, name: &str) -> Option<Function> {
        let mut found = Vec::new();
        for item in &self.items {
            let ast::Item::Impl(block) = item else {
                continue;
            };
            let Some(ty) = block.self_ty().map(|ty| compact(ty.syntax())) else {
                continue;
            };
            let own = match block.trait_() {
                None => true,
                Some(ty) => name == "default" && compact(ty.syntax()) == "Default",
            };
            if ty != this || !own {
                continue;
            }
            for function in block.assoc_item_list()?.assoc_items() {
                let ast::AssocItem::Fn(function) = function else {
                    continue;
                };
                if function.name().is_none_or(|own| own.text() != name) {
                    continue;
                }
                if block.attrs().next().is_some() || block.generic_param_list().is_some() {
                    return None;
                }
                found.push(function);
            }
        }
        match found.as_slice() {
            [function] => Function::read(function, Some(this), self),
            _ => None,
        }
    }

    /// The type and the value of the one constant `name` of the file.
    pub(super) fn constant(&self, name: &str, types: &Self) -> Option<(Type, ast::Expr)> {
        let mut found = self.items.iter().filter_map(|item| match item {
            ast::Item::Const(item) if item.name()?.text() == name => Some(item),
            _ => None,
        });
        let (Some(item), None) = (found.next(), found.next()) else {
            return None;
        };
        if item.attrs().next().is_some() {
            return None;
        }
        Some((types.ty(&item.ty()?, None)?, item.body()?))
    }
}

/// Whether no attribute of `item` changes what it is or whether it is built.
pub(super) fn attributes_are_inert(item: &impl HasAttrs) -> bool {
    item.attrs().all(|attribute| {
        attribute.simple_name().is_some_and(|name| {
            matches!(
                name.as_str(),
                "inline" | "must_use" | "doc" | "allow" | "cold"
            )
        })
    })
}
