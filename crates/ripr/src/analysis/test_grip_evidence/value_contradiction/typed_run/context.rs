//! What the owner's file says of the names an owner uses.

use super::values::Shape;
use crate::analysis::facts::{FunctionImplContext, FunctionSummary};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::ast::{self, HasAttrs, HasName};
use ra_ap_syntax::{AstNode, SourceFile, SyntaxNode, TextRange};
use std::rc::Rc;

/// Function attributes that change neither what the function returns nor
/// whether it exists.
const PLAIN_ATTRIBUTES: [&str; 8] = [
    "allow",
    "cold",
    "deprecated",
    "doc",
    "expect",
    "inline",
    "must_use",
    "track_caller",
];

/// A record type of the owner's file.
pub(super) struct Record {
    shape: Rc<Shape>,
    fields: Vec<(String, ast::Type)>,
    derives_default: bool,
}

impl Record {
    pub(super) fn derives_default(&self) -> bool {
        self.derives_default
    }

    pub(super) fn shape(&self) -> Rc<Shape> {
        Rc::clone(&self.shape)
    }

    pub(super) fn fields(&self) -> &[(String, ast::Type)] {
        &self.fields
    }
}

/// The owner's file. A name is answered only for an item that the file
/// declares once, in the owner's own module for a constant or a function, on
/// lines the diff leaves alone: the old version then used the same item.
pub(super) struct Context<'s> {
    source: &'s str,
    file: Option<SourceFile>,
    owner: String,
    self_type: Option<String>,
    module: Option<TextRange>,
    changed_lines: &'s [usize],
}

impl<'s> Context<'s> {
    /// For a function read by itself: every other name is unknown.
    pub(super) fn alone() -> Self {
        Self {
            source: "",
            file: None,
            owner: String::new(),
            self_type: None,
            module: None,
            changed_lines: &[],
        }
    }

    /// `None` when `source` does not hold `owner` once.
    pub(super) fn of(
        owner: &FunctionSummary,
        source: &'s str,
        changed_lines: &'s [usize],
    ) -> Option<Self> {
        let file = parse_clean_source_file_memoized(source)?.tree();
        let body = owner.body.as_str().trim();
        let mut found = file
            .syntax()
            .descendants()
            .filter_map(ast::Fn::cast)
            .filter(|function| {
                named(function, &owner.name)
                    && function.syntax().text().to_string().trim().ends_with(body)
            });
        let function = found.next()?;
        if found.next().is_some() || !plain(&function) {
            return None;
        }
        let self_type = match &owner.impl_context {
            FunctionImplContext::Impl { self_type } => Some(self_type.clone()),
            _ => None,
        };
        let holder = function
            .syntax()
            .ancestors()
            .skip(1)
            .find(|node| !ast::AssocItemList::can_cast(node.kind()))?;
        let holds_function = match &self_type {
            // `a + b` calls a method of a foreign trait without its name, and
            // the run reads only the tests that have the name.
            Some(_) => ast::Impl::cast(holder)?.trait_().is_none_or(|held| {
                let mut traits = file.syntax().descendants().filter_map(ast::Trait::cast);
                traits.any(|item| named(&item, &held.syntax().text().to_string()))
            }),
            None => SourceFile::can_cast(holder.kind()) || ast::ItemList::can_cast(holder.kind()),
        };
        holds_function.then(|| Self {
            source,
            module: module_of(function.syntax()),
            file: Some(file.clone()),
            owner: owner.name.clone(),
            self_type,
            changed_lines,
        })
    }

    pub(super) fn source(&self) -> &str {
        self.source
    }

    pub(super) fn owner(&self) -> &str {
        &self.owner
    }

    pub(super) fn self_type(&self) -> Option<&str> {
        self.self_type.as_deref()
    }

    /// The type and the initializer of a `const` or an immutable `static`.
    pub(super) fn constant(&self, name: &str) -> Option<(ast::Type, ast::Expr)> {
        if let Some(item) = self.only::<ast::Const>(name) {
            self.settled(item.syntax(), item.attrs().next().is_none())?;
            return Some((item.ty()?, item.body()?));
        }
        let item = self.only::<ast::Static>(name)?;
        let plain = item.mut_token().is_none() && item.attrs().next().is_none();
        self.settled(item.syntax(), plain)?;
        Some((item.ty()?, item.body()?))
    }

    pub(super) fn function(&self, name: &str) -> Option<ast::Fn> {
        let function = self.only::<ast::Fn>(name)?;
        self.settled(function.syntax(), plain(&function))?;
        Some(function)
    }

    /// The function `name` that the `impl` blocks of the record type `ty`
    /// declare once. Of the traits only `Default` is known to give no other.
    pub(super) fn associated(&self, ty: &str, name: &str) -> Option<ast::Fn> {
        self.record(ty)?;
        let mut found = self
            .file
            .as_ref()?
            .syntax()
            .descendants()
            .filter_map(ast::Impl::cast)
            .filter(|block| {
                block
                    .self_ty()
                    .is_some_and(|held| held.syntax().text() == ty)
            })
            .filter_map(|block| Some((block.assoc_item_list()?, block)))
            .flat_map(|(items, block)| items.assoc_items().map(move |item| (item, block.clone())))
            .filter_map(|(item, block)| match item {
                ast::AssocItem::Fn(function) if named(&function, name) => Some((function, block)),
                _ => None,
            });
        let (function, block) = found.next()?;
        let of_no_trait = block
            .trait_()
            .is_none_or(|held| held.syntax().text() == "Default");
        let settled = found.next().is_none() && of_no_trait && block.attrs().next().is_none();
        // The diff may change another function of the block, the owner itself.
        (settled
            && plain(&function)
            && module_of(block.syntax()) == self.module
            && !self.touched(function.syntax()))
        .then_some(function)
    }

    pub(super) fn record(&self, name: &str) -> Option<Record> {
        let item = self.only::<ast::Struct>(name)?;
        self.settled(item.syntax(), true)?;
        // Its own `*` or `drop` runs code that the test does not spell.
        let mut impls = item
            .syntax()
            .parent()?
            .children()
            .filter_map(ast::Impl::cast);
        if impls.any(|held| {
            let part = |ty: Option<ast::Type>| {
                ty.map_or(String::new(), |ty| ty.syntax().text().to_string())
            };
            ["Deref", "Drop"]
                .iter()
                .any(|own| part(held.trait_()).ends_with(own))
                && part(held.self_ty()).starts_with(name)
        }) {
            return None;
        }
        let mut derived = Vec::new();
        for attribute in item.attrs() {
            let text = attribute.syntax().text().to_string();
            // A `cfg` may choose between two declarations.
            if text.contains("cfg") {
                return None;
            }
            if text.contains("derive") {
                derived.extend(
                    text.split(|character: char| !character.is_alphanumeric())
                        .map(str::to_string),
                );
            }
        }
        let derives = |name: &str| derived.iter().any(|derive| derive == name);
        let mut fields = Vec::new();
        match item.field_list() {
            Some(ast::FieldList::RecordFieldList(list)) => {
                for field in list.fields() {
                    if field.attrs().any(|attribute| changes_the_item(&attribute)) {
                        return None;
                    }
                    let name = field.name()?.text().to_string();
                    fields.push((name.trim_start_matches("r#").to_string(), field.ty()?));
                }
            }
            Some(ast::FieldList::TupleFieldList(list)) => {
                for (at, field) in list.fields().enumerate() {
                    if field.attrs().any(|attribute| changes_the_item(&attribute)) {
                        return None;
                    }
                    fields.push((at.to_string(), field.ty()?));
                }
            }
            None => {}
        }
        Some(Record {
            shape: Rc::new(Shape {
                name: name.to_string(),
                derives_eq: derives("PartialEq"),
                derives_clone: derives("Clone"),
            }),
            fields,
            derives_default: derives("Default"),
        })
    }

    /// The one item of this kind and name in the file.
    fn only<N: AstNode + HasName>(&self, name: &str) -> Option<N> {
        let mut found = self
            .file
            .as_ref()?
            .syntax()
            .descendants()
            .filter_map(N::cast)
            .filter(|item| named(item, name));
        let item = found.next()?;
        found.next().is_none().then_some(item)
    }

    /// Whether a bare name in the owner means `item`, on both versions.
    fn settled(&self, item: &SyntaxNode, plain: bool) -> Option<()> {
        let parent = item.parent()?;
        let in_a_module =
            SourceFile::can_cast(parent.kind()) || ast::ItemList::can_cast(parent.kind());
        (plain && in_a_module && module_of(item) == self.module && !self.touched(item))
            .then_some(())
    }

    /// Whether the diff changes a line of `item`, or one beside it.
    fn touched(&self, item: &SyntaxNode) -> bool {
        let line_of = |offset: usize| {
            1 + self
                .source
                .bytes()
                .take(offset)
                .filter(|byte| *byte == b'\n')
                .count()
        };
        let range = item.text_range();
        let first = line_of(usize::from(range.start()));
        let last = line_of(usize::from(range.end()));
        self.changed_lines
            .iter()
            .any(|line| line + 1 >= first && *line <= last + 1)
    }
}

fn named(item: &impl HasName, name: &str) -> bool {
    item.name().is_some_and(|declared| declared.text() == name)
}

/// The inline module around `node`, `None` at the top of the file.
fn module_of(node: &SyntaxNode) -> Option<TextRange> {
    node.ancestors()
        .skip(1)
        .find_map(ast::Module::cast)
        .map(|module| module.syntax().text_range())
}

fn changes_the_item(attribute: &ast::Attr) -> bool {
    attribute.syntax().text().to_string().contains("cfg")
}

/// Whether no attribute could replace the function or its result.
fn plain(function: &ast::Fn) -> bool {
    function.attrs().all(|attribute| {
        let text = attribute.syntax().text().to_string();
        let name: String = text
            .trim_start_matches(['#', '[', ' '])
            .chars()
            .take_while(|character| character.is_alphanumeric() || *character == '_')
            .collect();
        PLAIN_ATTRIBUTES.contains(&name.as_str())
    })
}
