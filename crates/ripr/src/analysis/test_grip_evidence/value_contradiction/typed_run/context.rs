//! What the owner's file says of the names an owner uses.

use super::imports::{declared_name, means_another, modules_around};
use super::names::Names;
use super::reader::constant;
use super::values::{Data, IntType, Shape};
use crate::analysis::facts::{FunctionImplContext, FunctionSummary};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::ast::{self, HasAttrs, HasModuleItem, HasName};
use ra_ap_syntax::{AstNode, SourceFile, SyntaxKind, SyntaxNode, TextRange};
use std::ops::RangeInclusive;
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

/// A struct of the owner's file, or a variant of an enum.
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

/// A function in an `impl` block.
pub(super) struct Member {
    pub(super) ty: String,
    block: ast::Impl,
    /// No other `impl` of the type in the file has the name.
    pub(super) alone: bool,
    /// The function, when it is there as it is written on both versions.
    pub(super) function: Option<ast::Fn>,
}

/// The owner's file. A name is answered only for an item that the file
/// declares once, in the owner's own module for a constant or a function, on
/// lines the diff leaves alone: the old version then used the same item.
pub(super) struct Context<'s> {
    source: &'s str,
    file: Option<SourceFile>,
    owner: String,
    self_type: Option<String>,
    converts: bool,
    module: Option<TextRange>,
    modules: Vec<String>,
    changed_lines: &'s [usize],
    names: Names,
}

impl<'s> Context<'s> {
    /// For a function read by itself: every other name is unknown.
    pub(super) fn alone() -> Self {
        Self {
            source: "",
            file: None,
            owner: String::new(),
            self_type: None,
            converts: false,
            module: None,
            modules: Vec::new(),
            changed_lines: &[],
            names: Names::default(),
        }
    }

    /// `None` when `source` does not hold `owner` once.
    pub(super) fn of(
        owner: &FunctionSummary,
        source: &'s str,
        changed_lines: &'s [usize],
    ) -> Option<Self> {
        let file = parse_clean_source_file_memoized(source)?.tree();
        let at = (source, owner.start_line);
        let function = function_in(&file, &owner.name, owner.body.as_str(), at)?;
        if !plain(&function) || redefines_a_known_name(&file) {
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
        let mut converts = false;
        let holds_function = match &self_type {
            // `a + b` calls a method of a foreign trait without its name, and
            // the run reads only the tests that have the name.
            // `from` has a name in `T::from(..)`; see `converts` for `into`.
            Some(_) => ast::Impl::cast(holder)?.trait_().is_none_or(|held| {
                let held = held.syntax().text().to_string();
                converts = held.starts_with("From<");
                let mut traits = file.syntax().descendants().filter_map(ast::Trait::cast);
                converts || traits.any(|item| named(&item, &held))
            }),
            None => SourceFile::can_cast(holder.kind()) || ast::ItemList::can_cast(holder.kind()),
        };
        let modules = modules_around(function.syntax())?;
        let context = holds_function.then(|| Self {
            source,
            module: module_of(function.syntax()),
            modules,
            file: Some(file.clone()),
            owner: owner.name.clone(),
            self_type,
            converts,
            changed_lines,
            names: Names::default(),
        })?;
        // Which of two `impl From` a call means is up to its argument.
        let mut members = context.members(&owner.name).into_iter();
        let alone =
            || members.any(|member| Some(&member.ty) == context.self_type.as_ref() && member.alone);
        (!converts || { alone }()).then_some(context)
    }

    /// The same file, with what the other files say of the names in it.
    pub(super) fn beside(self, names: Names) -> Self {
        Self { names, ..self }
    }

    pub(super) fn names(&self) -> &Names {
        &self.names
    }

    /// Whether `name`, called on a value of the standard library, is that
    /// library's method: no type or trait that is read has one of the name.
    pub(super) fn leaves_to_the_library(&self, name: &str) -> bool {
        self.members(name).is_empty() && !self.names.is_hidden(name)
    }

    /// Whether the owner is the `from` of a `From`, which `into` calls without
    /// its name.
    pub(super) fn converts(&self) -> bool {
        self.converts
    }

    pub(super) fn source(&self) -> &str {
        self.source
    }

    /// Whether the file gives the macro `name` a meaning of its own.
    pub(super) fn defines_macro(&self, name: &str) -> bool {
        self.only::<ast::MacroRules>(name).is_some()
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

    /// The names of the inline modules around the owner.
    pub(super) fn modules(&self) -> &[String] {
        &self.modules
    }

    /// Whether `path`, from the top of the file, names an item.
    pub(super) fn declares(&self, path: &[String]) -> bool {
        self.item_at(path).is_some()
    }

    /// The constant that `path`, from the top of the file, names. Its value
    /// is read where the owner stands, so elsewhere it may name nothing.
    pub(super) fn constant_at(&self, path: &[String]) -> Option<(ast::Type, ast::Expr)> {
        let item = self.item_at(path)?;
        let (ty, value, plain) = match &item {
            ast::Item::Const(item) => (item.ty()?, item.body()?, true),
            ast::Item::Static(item) => (item.ty()?, item.body()?, item.mut_token().is_none()),
            _ => return None,
        };
        let mut paths = value.syntax().descendants().filter_map(ast::Path::cast);
        let settled = plain
            && !self.touched(item.syntax())
            && (module_of(item.syntax()) == self.module || paths.next().is_none());
        settled.then_some((ty, value))
    }

    /// The one item at `path`, when neither it nor a module around it has an
    /// attribute that may leave it out.
    fn item_at(&self, path: &[String]) -> Option<ast::Item> {
        let (name, modules) = path.split_last()?;
        let one = |items: &mut dyn Iterator<Item = ast::Item>, name: &str| {
            let mut found = items.filter(|item| declared_name(item).as_deref() == Some(name));
            let item = found.next().filter(|_| found.next().is_none())?;
            let mut attributes = item.syntax().children().filter_map(ast::Attr::cast);
            (!attributes.any(|attribute| changes_the_item(&attribute))).then_some(item)
        };
        let mut list: Option<ast::ItemList> = None;
        let within = |list: &Option<ast::ItemList>, name: &str| match list {
            Some(list) => one(&mut list.items(), name),
            None => one(&mut self.file.as_ref()?.items(), name),
        };
        for module in modules {
            let ast::Item::Module(module) = within(&list, module)? else {
                return None;
            };
            list = Some(module.item_list()?);
        }
        within(&list, name)
    }

    /// The function of the owner's module that `path`, from the top of the
    /// file, names.
    pub(super) fn function_at(&self, path: &[String]) -> Option<ast::Fn> {
        let ast::Item::Fn(item) = self.item_at(path)? else {
            return None;
        };
        let function = self.function(path.last()?)?;
        (function.syntax() == item.syntax()).then_some(function)
    }

    pub(super) fn function(&self, name: &str) -> Option<ast::Fn> {
        let function = self.only::<ast::Fn>(name)?;
        self.settled(function.syntax(), plain(&function))?;
        Some(function)
    }

    /// The function `name` that the `impl` blocks of the type `ty`
    /// declare once. Of the traits only `Default` is known to give no other.
    pub(super) fn associated(&self, ty: &str, name: &str) -> Option<ast::Fn> {
        self.members(name)
            .into_iter()
            .filter(|member| member.ty == ty && self.has_type(ty))
            .filter(|_| !self.names.is_elsewhere(ty, name))
            .find_map(|member| {
                let of_no_trait = member
                    .block
                    .trait_()
                    .is_none_or(|held| held.syntax().text() == "Default");
                member.function.filter(|_| of_no_trait)
            })
    }

    /// The constant `name` that one `impl` block of the type `ty` holds. One
    /// of a trait may be the constant of another type.
    pub(super) fn associated_constant(
        &self,
        ty: &str,
        name: &str,
    ) -> Option<(ast::Type, ast::Expr)> {
        let blocks = self.file.as_ref()?.syntax().descendants();
        let mut found = blocks.filter_map(ast::Impl::cast).filter_map(|block| {
            let held = block.self_ty()?.syntax().text().to_string();
            let mut items = block.assoc_item_list()?.assoc_items();
            let item = items.find_map(|item| match item {
                ast::AssocItem::Const(item) if named(&item, name) => Some(item),
                _ => None,
            })?;
            (without_lifetimes(&held) == ty).then_some((block, item))
        });
        let (block, item) = found.next()?;
        let settled = found.next().is_none()
            && self.has_type(ty)
            && block.trait_().is_none()
            && block.attrs().next().is_none()
            && item.attrs().next().is_none()
            && module_of(block.syntax()) == self.module
            && !self.touched(item.syntax());
        settled.then_some((item.ty()?, item.body()?))
    }

    /// What the `impl` blocks of the file hold under `name`, type by type.
    pub(super) fn members(&self, name: &str) -> Vec<Member> {
        let mut found: Vec<Member> = Vec::new();
        let mut hold = |ty: String, block: &ast::Impl, function: ast::Fn| {
            if let Some(known) = found.iter_mut().find(|known| known.ty == ty) {
                known.alone = false;
                known.function = None;
                return;
            }
            // The diff may change another function of the block, the
            // owner itself.
            let settled = block.attrs().next().is_none()
                && plain(&function)
                && module_of(block.syntax()) == self.module
                && module_of(function.syntax()) == self.module
                && !self.touched(function.syntax());
            found.push(Member {
                ty,
                block: block.clone(),
                alone: true,
                function: settled.then_some(function),
            });
        };
        let file = self.file.as_ref().map(|file| file.syntax().descendants());
        for block in file.into_iter().flatten().filter_map(ast::Impl::cast) {
            let Some(ty) = block.self_ty() else {
                continue;
            };
            let ty = without_lifetimes(&ty.syntax().text().to_string());
            let mut own = functions(block.assoc_item_list(), name);
            if own.is_empty() {
                // What the trait says for every type that says nothing.
                let held = block.trait_().map(|held| held.syntax().text().to_string());
                let held = held.and_then(|held| self.only::<ast::Trait>(&held));
                own = functions(held.and_then(|held| held.assoc_item_list()), name);
                own.retain(|function| function.body().is_some());
            }
            for function in own {
                hold(ty.clone(), &block, function);
            }
        }
        found
    }

    pub(super) fn record(&self, name: &str) -> Option<Record> {
        let item = self.only::<ast::Struct>(name)?;
        self.settled(item.syntax(), true)?;
        if self.names.is_foreign(name) {
            return None;
        }
        let derived = derives(&item)?;
        Some(Record {
            shape: Rc::new(derived.shape(name.to_string(), None)),
            fields: fields_of(item.field_list())?,
            derives_default: derived.default,
        })
    }

    /// The variants of the enum `name`, each as a record named
    /// `Kind::Variant`. The one that `Default` gives derives it.
    pub(super) fn variants(&self, name: &str) -> Option<Vec<Record>> {
        let item = self.only::<ast::Enum>(name)?;
        self.settled(item.syntax(), true)?;
        if self.names.is_foreign(name) {
            return None;
        }
        let derived = derives(&item)?;
        let mut numbers = numbers(&item).into_iter().flatten();
        let variants = item.variant_list()?.variants().map(|variant| {
            let number = numbers.next();
            let attributes = || variant.attrs().map(|held| held.syntax().text().to_string());
            if attributes().any(|text| text.contains("cfg")) {
                return None;
            }
            let label = variant.name()?.text().to_string();
            let mut shape = derived.shape(format!("{name}::{label}"), Some(name.to_string()));
            shape.number = number;
            Some(Record {
                shape: Rc::new(shape),
                fields: fields_of(variant.field_list())?,
                derives_default: derived.default && attributes().any(|text| text == "#[default]"),
            })
        });
        variants.collect()
    }

    pub(super) fn variant(&self, ty: &str, name: &str) -> Option<Record> {
        let mut variants = self.variants(ty)?.into_iter();
        variants.find(|variant| variant.shape.name == format!("{ty}::{name}"))
    }

    /// The types of the file that implement its trait `name`, or nothing when
    /// the file has no such trait.
    pub(super) fn implementers(&self, name: &str) -> Vec<String> {
        if self.only::<ast::Trait>(name).is_none() {
            return Vec::new();
        }
        let file = self.file.as_ref().map(|file| file.syntax().descendants());
        let blocks = file.into_iter().flatten().filter_map(ast::Impl::cast);
        blocks
            .filter(|block| {
                let held = block.trait_().map(|held| held.syntax().text().to_string());
                held.as_deref() == Some(name)
            })
            .filter_map(|block| {
                Some(without_lifetimes(
                    &block.self_ty()?.syntax().text().to_string(),
                ))
            })
            .filter(|ty| self.has_type(ty))
            .collect()
    }

    /// Whether the file has a function `name` outside every `impl` and trait.
    pub(super) fn has_a_function(&self, name: &str) -> bool {
        let file = self.file.as_ref().map(|file| file.syntax().descendants());
        let mut functions = file.into_iter().flatten().filter_map(ast::Fn::cast);
        functions.any(|function| {
            let parent = function.syntax().parent();
            named(&function, name)
                && !parent.is_some_and(|parent| ast::AssocItemList::can_cast(parent.kind()))
        })
    }

    /// Whether the file gives `name`, a module of the standard library,
    /// another meaning.
    pub(super) fn means_another(&self, name: &str) -> bool {
        match &self.file {
            Some(file) => means_another(file.syntax(), name),
            // Nothing says what the file imports.
            None => !["std", "core"].contains(&name),
        }
    }

    /// Whether `function` builds an array, or it or the file declares one.
    pub(super) fn may_hold_an_array(&self, function: &SyntaxNode) -> bool {
        let file = self.file.as_ref().map(|file| file.syntax().descendants());
        let mut declared = file.into_iter().flatten().chain(function.descendants());
        declared.any(|node| ast::ArrayType::can_cast(node.kind()))
            || function
                .descendants()
                .any(|node| ast::ArrayExpr::can_cast(node.kind()))
    }

    /// Whether the file's struct or enum of this name is read.
    pub(super) fn has_type(&self, name: &str) -> bool {
        self.record(name).is_some() || self.variants(name).is_some()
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
        let lines = lines_of(self.source, item);
        self.changed_lines
            .iter()
            .any(|line| line + 1 >= *lines.start() && *line <= lines.end() + 1)
    }
}

/// The functions called `name` in the list of a trait or an `impl`.
fn functions(list: Option<ast::AssocItemList>, name: &str) -> Vec<ast::Fn> {
    let items = list.into_iter().flat_map(|list| list.assoc_items());
    items
        .filter_map(|item| match item {
            ast::AssocItem::Fn(function) if named(&function, name) => Some(function),
            _ => None,
        })
        .collect()
}

/// `Row` for `Row<'a>`: how long a reference lives changes no value.
pub(super) fn without_lifetimes(ty: &str) -> String {
    let bare = ty.strip_suffix('>').and_then(|ty| ty.split_once('<'));
    match bare {
        Some((name, list)) if list.split(',').all(|part| part.trim().starts_with('\'')) => {
            name.trim_end_matches(':').to_string()
        }
        _ => ty.to_string(),
    }
}

/// What the attributes of a type derive.
struct Derives {
    eq: bool,
    clone: bool,
    default: bool,
}

impl Derives {
    fn shape(&self, name: String, variant_of: Option<String>) -> Shape {
        Shape {
            name,
            variant_of,
            derives_eq: self.eq,
            derives_clone: self.clone,
            number: None,
        }
    }
}

fn integer(literal: &ast::Literal) -> Option<i128> {
    match constant(literal)? {
        Data::Int(value, _) => Some(value),
        _ => None,
    }
}

/// The number of each variant of an enum whose variants hold nothing.
fn numbers(item: &ast::Enum) -> Option<Vec<i128>> {
    let mut numbers = Vec::new();
    let mut next = 0i128;
    for variant in item.variant_list()?.variants() {
        if variant.field_list().is_some() {
            return None;
        }
        if let Some(number) = variant.const_arg() {
            next = match number.expr()? {
                ast::Expr::Literal(number) => integer(&number)?,
                ast::Expr::PrefixExpr(negated) if negated.op_kind()? == ast::UnaryOp::Neg => {
                    let ast::Expr::Literal(number) = negated.expr()? else {
                        return None;
                    };
                    -integer(&number)?
                }
                _ => return None,
            };
        }
        numbers.push(next);
        next += 1;
    }
    Some(numbers)
}

/// `None` where a `cfg` may choose between two declarations.
fn derives(item: &impl HasAttrs) -> Option<Derives> {
    let mut derived = Vec::new();
    for attribute in item.attrs() {
        let text = attribute.syntax().text().to_string();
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
    Some(Derives {
        eq: derives("PartialEq"),
        clone: derives("Clone"),
        default: derives("Default"),
    })
}

/// The names of the fields, or their places, with their types.
fn fields_of(list: Option<ast::FieldList>) -> Option<Vec<(String, ast::Type)>> {
    let mut fields = Vec::new();
    match list {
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
    Some(fields)
}

/// The function `name` of the file whose text ends with `body`. Two types may
/// hold the same one: then the one that has the line `start` of `source`.
pub(super) fn function_in(
    file: &SourceFile,
    name: &str,
    body: &str,
    (source, start): (&str, usize),
) -> Option<ast::Fn> {
    let mut found: Vec<ast::Fn> = file
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            named(function, name)
                && function
                    .syntax()
                    .text()
                    .to_string()
                    .trim()
                    .ends_with(body.trim())
        })
        .collect();
    if found.len() > 1 {
        found.retain(|function| lines_of(source, function.syntax()).contains(&start));
    }
    let function = found.pop()?;
    found.is_empty().then_some(function)
}

/// The first and the last line of `item` in `source`.
fn lines_of(source: &str, item: &SyntaxNode) -> RangeInclusive<usize> {
    let line_of = |offset: usize| {
        let before = source.bytes().take(offset);
        1 + before.filter(|byte| *byte == b'\n').count()
    };
    let range = item.text_range();
    line_of(usize::from(range.start()))..=line_of(usize::from(range.end()))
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
pub(super) fn plain(function: &ast::Fn) -> bool {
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

/// The names a run gives the meaning they have in every file.
pub(super) const KNOWN_TYPES: [&str; 17] = [
    "Arc", "Box", "Cow", "Duration", "Rc", "bool", "char", "f32", "f64", "Err", "None", "Ok",
    "Option", "Ordering", "Some", "String", "Vec",
];

/// Whether the file gives one of the known names, or an integer type's, a
/// meaning of its own.
pub(super) fn redefines_a_known_name(file: &SourceFile) -> bool {
    let known = |name: &str| KNOWN_TYPES.contains(&name) || IntType::named(name).is_some();
    file.syntax().descendants().any(|node| {
        if let Some(tree) = ast::UseTree::cast(node.clone()) {
            let renamed = tree.rename().and_then(|rename| rename.name());
            let path = tree.path().map(|path| path.syntax().text().to_string());
            let first = path.as_deref().and_then(|path| path.split("::").next());
            let own = first.is_some_and(|first| ["std", "core", "alloc"].contains(&first));
            let last = path.as_deref().and_then(|path| path.rsplit("::").next());
            return match renamed {
                Some(name) => known(name.text()) || name.text() == "cmp",
                None => {
                    !own && tree.use_tree_list().is_none()
                        && last.is_some_and(|last| known(last) || last == "cmp")
                }
            };
        }
        // `cmp::max` would be another one.
        if let Some(module) = ast::Module::cast(node.clone()) {
            return named(&module, "cmp");
        }
        let name = match node.kind() {
            SyntaxKind::STRUCT => ast::Struct::cast(node).and_then(|item| item.name()),
            SyntaxKind::ENUM => ast::Enum::cast(node).and_then(|item| item.name()),
            SyntaxKind::TYPE_ALIAS => ast::TypeAlias::cast(node).and_then(|item| item.name()),
            SyntaxKind::FN => ast::Fn::cast(node).and_then(|item| item.name()),
            _ => None,
        };
        name.is_some_and(|name| known(name.text()))
    })
}
