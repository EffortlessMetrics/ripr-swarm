//! What one source file declares, as far as the always-run rule asks: its
//! types and their fields, its imports, and the functions a `cfg` may remove.
//! Read once per file, because every caller of every changed statement asks.

use super::super::super::reveal::{UsePath, flattened_use_paths};
use ra_ap_syntax::{
    AstNode, Edition, SourceFile, SyntaxKind, SyntaxNode, ast,
    ast::{HasAttrs, HasGenericArgs, HasName},
};
use std::collections::{HashMap, HashSet};

/// One past the start offset of the module an item stands in; the file itself
/// is 0, also when its first item is a module.
type ModuleStart = u32;

#[derive(Debug, Default)]
pub(super) struct FileShape {
    /// Per type name, the module of each declaration.
    types: HashMap<String, Vec<ModuleStart>>,
    /// Per struct name, the module and the fields of each declaration.
    structs: HashMap<String, Vec<(ModuleStart, HashMap<String, Option<String>>)>>,
    type_parameters: HashSet<String>,
    /// Per line of a `fn` keyword, the module of the function.
    function_modules: HashMap<usize, ModuleStart>,
    /// Lines of the `fn` keywords of `async` functions.
    async_functions: HashSet<usize>,
    /// Words handed to macros called where items stand.
    item_macro_words: HashSet<String>,
    /// Lines of the `fn` keywords a `cfg` other than `cfg(test)` may remove.
    gated_functions: HashSet<usize>,
    /// Names of `mod name;` items such a `cfg` or a macro around them may
    /// remove, and of their files.
    pub(super) gated_modules: HashSet<String>,
    /// An inner `#![cfg(..)]` may remove the whole file.
    gated: bool,
    pub(super) imports: Vec<UsePath>,
}

impl FileShape {
    pub(super) fn read(source: &str) -> Self {
        let file = SourceFile::parse(source, Edition::CURRENT).tree();
        let starts: Vec<usize> = std::iter::once(0)
            .chain(source.match_indices('\n').map(|(at, _)| at + 1))
            .collect();
        let mut shape = Self {
            gated: file.attrs().any(|attr| may_remove(&attr)),
            imports: flattened_use_paths(source),
            ..Self::default()
        };
        for node in file.syntax().descendants() {
            if let Some(item) = ast::Fn::cast(node.clone()) {
                let Some(keyword) = item.fn_token() else {
                    continue;
                };
                let at = usize::from(keyword.text_range().start());
                let line = starts.partition_point(|&start| start <= at);
                shape.function_modules.insert(line, module_start(&node));
                if item.async_token().is_some() {
                    shape.async_functions.insert(line);
                }
                if is_gated(&node) {
                    shape.gated_functions.insert(line);
                }
            } else if let Some(item) = ast::Module::cast(node.clone()) {
                if item.item_list().is_none()
                    && is_gated(&node)
                    && let Some(name) = item.name()
                {
                    shape.gated_modules.insert(name.text().to_string());
                    // `#[path = "unix/mod_a.rs"]` loads a file of another name.
                    let words = item.attrs().map(|attr| attr.syntax().text().to_string());
                    shape.gated_modules.extend(words.filter_map(|text| {
                        let stem = text.split_once(".rs\"")?.0.rsplit(['"', '/']).next()?;
                        Some(stem.to_string())
                    }));
                }
            } else if ast::MacroCall::can_cast(node.kind()) {
                if node
                    .parent()
                    .is_some_and(|parent| !ast::MacroExpr::can_cast(parent.kind()))
                {
                    let tokens = node
                        .descendants_with_tokens()
                        .filter_map(|element| element.into_token())
                        .filter(|token| !token.kind().is_trivia());
                    let mut declares = false;
                    let mut words = Vec::new();
                    for token in tokens {
                        if token.kind() == SyntaxKind::IDENT {
                            words.push(token.text().to_string());
                            // `cfg_if! { if #[cfg(unix)] { mod sys; } }`.
                            if declares {
                                shape.gated_modules.insert(token.text().to_string());
                            }
                        }
                        declares = token.kind() == SyntaxKind::MOD_KW;
                    }
                    shape.item_macro_words.extend(words);
                }
            } else if let Some(parameter) = ast::TypeParam::cast(node.clone()) {
                if let Some(name) = parameter.name() {
                    shape.type_parameters.insert(name.text().to_string());
                }
            } else if let Some(name) = declared_type(&node) {
                shape
                    .types
                    .entry(name.clone())
                    .or_default()
                    .push(module_start(&node));
                if let Some(item) = ast::Struct::cast(node.clone()) {
                    let declared = (module_start(&node), fields(&item));
                    shape.structs.entry(name).or_default().push(declared);
                }
            }
        }
        shape
    }

    /// The modules that declare a type `name`.
    pub(super) fn type_modules(&self, name: &str) -> &[ModuleStart] {
        self.types.get(name).map_or(&[], Vec::as_slice)
    }

    pub(super) fn is_type_parameter(&self, name: &str) -> bool {
        self.type_parameters.contains(name)
    }

    pub(super) fn is_async(&self, line: usize) -> bool {
        self.async_functions.contains(&line)
    }

    /// Whether a macro called where items stand may write an item `name`.
    pub(super) fn may_generate(&self, name: &str) -> bool {
        self.item_macro_words.contains(name)
    }

    /// Whether a `cfg` may remove the function whose `fn` is on `line`.
    pub(super) fn may_be_removed(&self, line: usize) -> bool {
        self.gated || self.gated_functions.contains(&line)
    }

    /// The module of the function whose `fn` is on `line`.
    pub(super) fn module_of(&self, line: usize) -> Option<ModuleStart> {
        self.function_modules.get(&line).copied()
    }

    pub(super) fn same_module(&self, line: usize, other: usize) -> bool {
        self.module_of(line)
            .is_some_and(|module| self.module_of(other) == Some(module))
    }

    /// For each `struct holder`, its module and the outermost type name of
    /// `field`, or `None` where it has no such field or the type has no name.
    pub(super) fn field_types(
        &self,
        holder: &str,
        field: &str,
    ) -> Vec<(ModuleStart, Option<String>)> {
        self.structs
            .get(holder)
            .into_iter()
            .flatten()
            .map(|(module, fields)| (*module, fields.get(field).cloned().flatten()))
            .collect()
    }
}

/// The name of a type item. An associated type is no item of its own.
fn declared_type(node: &SyntaxNode) -> Option<String> {
    let name = if let Some(item) = ast::Struct::cast(node.clone()) {
        item.name()
    } else if let Some(item) = ast::Enum::cast(node.clone()) {
        item.name()
    } else if let Some(item) = ast::Union::cast(node.clone()) {
        item.name()
    } else if let Some(item) = ast::Trait::cast(node.clone()) {
        item.name()
    } else {
        ast::TypeAlias::cast(node.clone())
            .filter(|_| {
                !node
                    .parent()
                    .is_some_and(|parent| ast::AssocItemList::can_cast(parent.kind()))
            })?
            .name()
    }?;
    Some(name.text().to_string())
}

/// The innermost module or function body around an item: a type declared in a
/// function is not the module's type of the same name.
fn module_start(node: &SyntaxNode) -> ModuleStart {
    node.ancestors()
        .skip(1)
        .find(|outer| ast::Module::can_cast(outer.kind()) || ast::Fn::can_cast(outer.kind()))
        .map_or(0, |outer| u32::from(outer.text_range().start()) + 1)
}

/// Whether a `cfg` other than `cfg(test)` stands on the item or around it.
fn is_gated(node: &SyntaxNode) -> bool {
    node.ancestors()
        .filter_map(ast::AnyHasAttrs::cast)
        .any(|item| item.attrs().any(|attr| may_remove(&attr)))
}

fn may_remove(attr: &ast::Attr) -> bool {
    let text: String = attr
        .syntax()
        .text()
        .to_string()
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    let body = text.trim_start_matches(['#', '!', '[']);
    body.starts_with("cfg(") && body != "cfg(test)]"
        || body.starts_with("cfg_attr(") && body.contains(",cfg(")
}

fn fields(item: &ast::Struct) -> HashMap<String, Option<String>> {
    match item.field_list() {
        Some(ast::FieldList::RecordFieldList(list)) => list
            .fields()
            .filter_map(|field| {
                Some((
                    field.name()?.text().to_string(),
                    field.ty().and_then(pointee_name),
                ))
            })
            .collect(),
        Some(ast::FieldList::TupleFieldList(list)) => list
            .fields()
            .enumerate()
            .map(|(index, field)| (index.to_string(), field.ty().and_then(pointee_name)))
            .collect(),
        None => HashMap::new(),
    }
}

/// The last path segment of a type, read through `&` and `Box`.
fn pointee_name(ty: ast::Type) -> Option<String> {
    match ty {
        ast::Type::RefType(reference) => pointee_name(reference.ty()?),
        ast::Type::ParenType(inner) => pointee_name(inner.ty()?),
        ast::Type::PathType(path) => {
            let path = path.path()?;
            // `std::collections::HashSet` is not the file's own `HashSet`.
            if path.qualifier().is_some_and(|outer| {
                let outer = outer.syntax().text().to_string();
                !["crate", "self", "super"].contains(&outer.split("::").next().unwrap_or(""))
            }) {
                return None;
            }
            let segment = path.segment()?;
            let name = segment.name_ref()?.text().to_string();
            if name != "Box" {
                return Some(name);
            }
            let ast::GenericArg::TypeArg(inner) =
                segment.generic_arg_list()?.generic_args().next()?
            else {
                return None;
            };
            pointee_name(inner.ty()?)
        }
        _ => None,
    }
}
