//! Parser-owned signature facts for the function that owns one seam offset.
//!
//! The Rust test-stub producer needs the owner's exact call shape (receiver,
//! parameters, return type, enclosing impl) to write a call that compiles.
//! Line-text heuristics cannot recover that, so this reads it from the same
//! clean `ra_ap_syntax` parse the rest of the analyzer trusts and returns
//! `None` when the file is not parser-valid.

use super::parse_clean_source_file;
use super::ra::module_attributes_require_test;
use crate::analysis::facts::cfg_predicates::{attribute_test_build_availability, rust_ident_name};
use crate::analysis::facts::rust_source_text;
use ra_ap_syntax::{
    AstNode, SyntaxKind, TextSize,
    ast::{self, HasArgList, HasAttrs, HasGenericParams, HasName},
};

/// How the owner takes `self`, when it is a method.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum OwnerReceiver {
    Value,
    Ref,
    RefMut,
    /// `self: Box<Self>`, `self: Rc<Self>` and other explicitly typed
    /// receivers: the subject is not a plain value of the impl type.
    Typed,
}

/// One non-`self` parameter as written in the signature.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct OwnerParam {
    /// The binding name when the pattern is a plain identifier.
    pub(crate) name: Option<String>,
    pub(crate) ty: String,
}

/// Where the owner sits relative to `impl` and `trait` items.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum OwnerContainer {
    /// A module-level `fn`.
    Free,
    /// An inherent `impl` whose self type is a plain path, with lifetime
    /// arguments at most (`Parser<'a>`), spelled as written.
    Inherent { self_type: String },
    /// A trait `impl` whose self type is a plain path with lifetime
    /// arguments at most. `trait_path` is the trait as written in the impl
    /// header, or `None` when it is not a plain path the test can name.
    TraitImpl {
        self_type: String,
        trait_path: Option<String>,
    },
    /// An `impl` that declares type or const generics, or whose self type
    /// has non-lifetime generic arguments: the stub cannot choose them.
    GenericImpl(&'static str),
    /// Anything else the stub cannot call by name: a trait body, a non-path
    /// impl, or a function nested inside another function body.
    Unsupported(&'static str),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct OwnerSignature {
    pub(crate) name: String,
    pub(crate) container: OwnerContainer,
    pub(crate) receiver: Option<OwnerReceiver>,
    pub(crate) params: Vec<OwnerParam>,
    /// `None` for `()`-returning functions.
    pub(crate) return_type: Option<String>,
    pub(crate) is_async: bool,
    pub(crate) is_unsafe: bool,
    /// Type or const generic parameters (lifetimes do not count).
    pub(crate) has_type_generics: bool,
    /// A parameter projection cannot be spelled through the implemented trait in a test.
    pub(crate) has_unnameable_parameter_projection: bool,
    /// Production (non-`cfg(test)`) modules enclosing the owner, outermost
    /// first, matching `production_owner_module_path`.
    pub(crate) parent_modules: Vec<String>,
}

/// Signature of the innermost `fn` whose text range contains `byte_offset`.
pub(crate) fn owner_signature_at(source: &str, byte_offset: usize) -> Option<OwnerSignature> {
    let parse = parse_clean_source_file(source)?;
    let offset = TextSize::try_from(byte_offset).ok()?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| function.syntax().text_range().contains_inclusive(offset))
        .max_by_key(|function| function.syntax().text_range().start())?;
    Some(signature_of(&function))
}

/// Traits a struct or enum named `name` in `source` is known to implement,
/// from its `#[derive(..)]` list and from `impl Trait for Name` blocks. Only
/// the last path segment of each trait is kept (`fmt::Debug` → `Debug`).
/// `None` when the file does not parse or does not define exactly one type
/// with that name, so callers cannot mistake an unknown type for one without
/// the trait.
pub(crate) fn local_type_traits(source: &str, name: &str) -> Option<Vec<String>> {
    let mut traits = local_type_derives(source, name)?;
    traits.extend(local_impl_traits(source, name)?);
    Some(traits)
}

/// One field of a local type, as written.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct LocalTypeField {
    /// The field name; `None` for a tuple field.
    pub(crate) name: Option<String>,
    /// The field's type text.
    pub(crate) ty: String,
    /// Whether the field carries any attribute (one may change equality,
    /// such as a `derivative` or `educe` ignore).
    pub(crate) has_attributes: bool,
}

/// The parser facts that decide whether `==` on a local type is the
/// derived field-by-field comparison (#6692, RIPR-SPEC-0225 rules 3-4).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct LocalTypeEquality {
    /// Traits in the type's `#[derive(..)]` lists.
    pub(crate) derives: Vec<String>,
    /// Whether the type carries an attribute other than `derive`, `doc`,
    /// a lint level, `repr` or `non_exhaustive` (one may change equality).
    pub(crate) other_attributes: bool,
    /// Every field of the type, across all variants of an enum.
    pub(crate) fields: Vec<LocalTypeField>,
    /// Whether the type declares any generic parameter (type, const or
    /// lifetime): a parameter may be named like a standard type, and an
    /// instantiation-specific `impl` may coexist with the derive.
    pub(crate) generic_params: bool,
    /// Whether a `#[derive(..)]` entry is a path (`foo::PartialEq`), which
    /// may name a derive other than the standard one.
    pub(crate) qualified_derives: bool,
    /// The declared variant names of an enum (empty for a struct or union),
    /// so a `Type::NAME` path can be told from an associated constant
    /// (#7063).
    pub(crate) variants: Vec<String>,
}

/// Equality facts of the one non-test struct, enum or union named `name`
/// in `source`. `None` when the file does not parse or does not define
/// exactly one such type.
pub(crate) fn local_type_equality(source: &str, name: &str) -> Option<LocalTypeEquality> {
    let parse = parse_clean_source_file(source)?;
    let tree = parse.tree();
    let in_test_module = |node: &ra_ap_syntax::SyntaxNode| {
        node.ancestors()
            .filter_map(ast::Module::cast)
            .any(|module| module_attributes_require_test(&module))
    };
    let mut definitions = tree
        .syntax()
        .descendants()
        .filter_map(ast::Adt::cast)
        .filter(|adt| adt.name().is_some_and(|ident| ident.text() == name))
        .filter(|adt| !in_test_module(adt.syntax()));
    let adt = definitions.next()?;
    if definitions.next().is_some() {
        return None;
    }
    let derives = local_type_derives(source, name)?;
    let other_attributes = ast::HasAttrs::attrs(&adt).any(|attr| {
        let text = attr.syntax().text().to_string();
        let head = text
            .trim()
            .trim_start_matches("#[")
            .trim_start()
            .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
            .next()
            .unwrap_or("")
            .to_string();
        !matches!(
            head.as_str(),
            "derive"
                | "doc"
                | "allow"
                | "expect"
                | "warn"
                | "deny"
                | "forbid"
                | "repr"
                | "non_exhaustive"
                | "must_use"
                | "clippy"
                | "rustfmt"
        )
    });
    let mut fields = Vec::new();
    let mut variants = Vec::new();
    let mut push_list = |list: Option<ast::FieldList>| match list {
        Some(ast::FieldList::RecordFieldList(list)) => {
            for field in list.fields() {
                fields.push(LocalTypeField {
                    name: field.name().map(|name| name.text().to_string()),
                    ty: field
                        .ty()
                        .map(|ty| ty.syntax().text().to_string())
                        .unwrap_or_default(),
                    has_attributes: ast::HasAttrs::attrs(&field).next().is_some(),
                });
            }
        }
        Some(ast::FieldList::TupleFieldList(list)) => {
            for field in list.fields() {
                fields.push(LocalTypeField {
                    name: None,
                    ty: field
                        .ty()
                        .map(|ty| ty.syntax().text().to_string())
                        .unwrap_or_default(),
                    has_attributes: ast::HasAttrs::attrs(&field).next().is_some(),
                });
            }
        }
        None => {}
    };
    match &adt {
        ast::Adt::Struct(item) => push_list(item.field_list()),
        ast::Adt::Union(item) => {
            push_list(
                item.record_field_list()
                    .map(ast::FieldList::RecordFieldList),
            );
        }
        ast::Adt::Enum(item) => {
            for variant in item
                .variant_list()
                .into_iter()
                .flat_map(|list| list.variants())
            {
                if let Some(name) = variant.name() {
                    variants.push(name.text().to_string());
                }
                push_list(variant.field_list());
            }
        }
    }
    let generic_params = match &adt {
        ast::Adt::Struct(item) => item.generic_param_list(),
        ast::Adt::Union(item) => item.generic_param_list(),
        ast::Adt::Enum(item) => item.generic_param_list(),
    }
    .is_some_and(|list| list.generic_params().next().is_some());
    let qualified_derives = ast::HasAttrs::attrs(&adt).any(|attr| {
        let text = attr.syntax().text().to_string();
        text.trim()
            .strip_prefix("#[")
            .is_some_and(|rest| rest.trim_start().starts_with("derive") && rest.contains("::"))
    });
    Some(LocalTypeEquality {
        derives,
        other_attributes,
        fields,
        generic_params,
        qualified_derives,
        variants,
    })
}

/// The traits in the `#[derive(..)]` lists of the one non-test struct, enum
/// or union named `name` in `source` (last path segment only). `None` when
/// the file does not parse or does not define exactly one such type. A
/// derive behind `cfg_attr` is not read, so it never counts.
pub(crate) fn local_type_derives(source: &str, name: &str) -> Option<Vec<String>> {
    let parse = parse_clean_source_file(source)?;
    let tree = parse.tree();
    // A test-only definition does not stand in for the production type.
    let in_test_module = |node: &ra_ap_syntax::SyntaxNode| {
        node.ancestors()
            .filter_map(ast::Module::cast)
            .any(|module| module_attributes_require_test(&module))
    };
    let mut definitions = tree
        .syntax()
        .descendants()
        .filter_map(ast::Adt::cast)
        .filter(|adt| adt.name().is_some_and(|ident| ident.text() == name))
        .filter(|adt| !in_test_module(adt.syntax()));
    let adt = definitions.next()?;
    if definitions.next().is_some() {
        return None;
    }
    let last_segment = |path: &str| {
        path.rsplit("::")
            .next()
            .map(|segment| segment.trim().to_string())
            .unwrap_or_default()
    };
    let mut traits = Vec::new();
    for attr in ast::HasAttrs::attrs(&adt) {
        let text = attr.syntax().text().to_string();
        let Some(inner) = text
            .trim()
            .strip_prefix("#[")
            .and_then(|rest| rest.trim_start().strip_prefix("derive"))
            .and_then(|rest| rest.trim_start().strip_prefix('('))
            .and_then(|rest| rest.trim_end().strip_suffix("]"))
            .and_then(|rest| rest.trim_end().strip_suffix(')'))
        else {
            continue;
        };
        traits.extend(
            inner
                .split(',')
                .map(last_segment)
                .filter(|name| !name.is_empty()),
        );
    }
    Some(traits)
}

/// Traits `source` implements for `name` in ungated `impl Trait for Name`
/// blocks (last path segment; a trait parameterized by another type keeps
/// its argument). `None` when the file does not parse.
fn local_impl_traits(source: &str, name: &str) -> Option<Vec<String>> {
    let parse = parse_clean_source_file(source)?;
    let tree = parse.tree();
    let last_segment = |path: &str| {
        path.rsplit("::")
            .next()
            .map(|segment| segment.trim().to_string())
            .unwrap_or_default()
    };
    let mut traits = Vec::new();
    for item in tree.syntax().descendants().filter_map(ast::Impl::cast) {
        // A `cfg`-gated impl (or one in a gated module) may be compiled
        // out, so its trait is not counted.
        let gated = item.syntax().ancestors().any(|node| {
            ast::AnyHasAttrs::cast(node).is_some_and(|owner| {
                ast::HasAttrs::attrs(&owner).any(|attr| {
                    // Outer `#[cfg(..)]` or inner `#![cfg(..)]`, spaced or not.
                    let text = attr
                        .syntax()
                        .text()
                        .to_string()
                        .split_whitespace()
                        .collect::<String>();
                    let text = text
                        .strip_prefix("#![")
                        .or_else(|| text.strip_prefix("#["))
                        .unwrap_or(&text);
                    text.starts_with("cfg(") || text.starts_with("cfg_attr(")
                })
            })
        });
        if gated {
            continue;
        }
        let self_is_name = item
            .self_ty()
            .is_some_and(|ty| ty.syntax().text().to_string().trim() == name);
        if let (true, Some(trait_ty)) = (self_is_name, item.trait_()) {
            // `impl PartialEq<u8> for Name` compares with another type, so
            // only a bare trait or one parameterized by `Self`/`Name` counts
            // as the trait; any other argument keeps its generics and so
            // never matches a bare-name lookup.
            let text = trait_ty.syntax().text().to_string();
            let (path, argument) = match text.split_once('<') {
                Some((path, rest)) => (path, rest.trim_end().trim_end_matches('>').trim()),
                None => (text.as_str(), ""),
            };
            if argument.is_empty() || argument == "Self" || argument == name {
                traits.push(last_segment(path));
            } else {
                traits.push(format!("{}<{argument}>", last_segment(path)));
            }
        }
    }
    Some(traits)
}

/// Whether `source` binds the type name `name` outside test-only modules,
/// which shadows any std type of that name: a struct, enum, union or type
/// alias, a non-std `use` that ends in `name`, any `use` that renames to
/// `name`, or a non-std glob import that may bring it in. That includes
/// `self::`/`super::` globs, which can reach another file's module. An
/// unparsed file counts as binding it, so callers fail closed.
pub(crate) fn shadows_type_name(source: &str, name: &str) -> bool {
    TypeNameBindings::from_source(source).shadows(name)
}

/// Collect a file's binding evidence once when several parameter types need
/// admission. Root rebinding still reaches a fixed point, but never rescans
/// the AST for each root or queried type.
pub(crate) struct TypeNameBindings {
    names: std::collections::BTreeSet<String>,
    unresolved_glob: bool,
}

impl TypeNameBindings {
    pub(crate) fn from_source(source: &str) -> Self {
        Self::collect(source, None)
    }

    /// Generic spellings in the owner's enclosing declarations cannot prove
    /// primitive identity, including an outer fn's forbidden generic capture.
    /// Descendant generic declarations do not bind the selected owner.
    pub(crate) fn for_owner(source: &str, name: &str, start_line: usize) -> Self {
        Self::collect(source, Some((name, start_line)))
    }

    fn collect(source: &str, owner: Option<(&str, usize)>) -> Self {
        let Some(parse) = parse_clean_source_file(source) else {
            return Self {
                names: Default::default(),
                unresolved_glob: true,
            };
        };
        let mut names = std::collections::BTreeSet::new();
        let mut root_bindings = std::collections::BTreeSet::new();
        let mut imports = Vec::new();
        let owner_line = owner.and_then(|(_, line)| {
            let start = match line {
                0 => return None,
                1 => 0,
                _ => source.match_indices('\n').nth(line - 2)?.0 + 1,
            };
            let end = source[start..]
                .find('\n')
                .map_or(source.len(), |offset| start + offset);
            Some(start..end)
        });
        let mut owner_functions = Vec::new();
        for node in parse.tree().syntax().descendants().filter(|node| {
            !node
                .ancestors()
                .filter_map(ast::Module::cast)
                .any(|module| module_attributes_require_test(&module))
        }) {
            if let Some(function) = ast::Fn::cast(node.clone())
                && let Some((name, _)) = owner
                && function.name().is_some_and(|ident| ident.text() == name)
                && function.fn_token().is_some_and(|token| {
                    owner_line
                        .as_ref()
                        .is_some_and(|line| line.contains(&usize::from(token.text_range().start())))
                })
            {
                owner_functions.push(function);
            }
            let type_name = ast::Adt::cast(node.clone())
                .and_then(|item| item.name())
                .or_else(|| ast::TypeAlias::cast(node.clone()).and_then(|item| item.name()));
            if let Some(name) = type_name {
                names.insert(name.text().trim_start_matches("r#").to_string());
            }
            let root_name = ast::Module::cast(node.clone())
                .and_then(|item| item.name())
                .or_else(|| ast::Rename::cast(node.clone()).and_then(|item| item.name()));
            if let Some(name) = root_name {
                root_bindings.insert(name.text().trim_start_matches("r#").to_string());
            }
            if let Some(tree) = ast::UseTree::cast(node)
                && tree.use_tree_list().is_none()
            {
                imports.push(TypeImportBinding::from_tree(&tree));
            }
        }
        if owner.is_some() {
            let [function] = owner_functions.as_slice() else {
                // A missing or same-name/same-line ambiguous owner cannot
                // establish which scoped bindings apply.
                return Self {
                    names,
                    unresolved_glob: true,
                };
            };
            let mut add_generics = |list: Option<ast::GenericParamList>| {
                for parameter in list.into_iter().flat_map(|list| list.generic_params()) {
                    if let ast::GenericParam::TypeParam(parameter) = parameter
                        && let Some(name) = parameter.name()
                    {
                        names.insert(name.text().trim_start_matches("r#").to_string());
                    }
                }
            };
            add_generics(function.generic_param_list());
            for ancestor in function.syntax().ancestors().skip(1) {
                // A module resets type lookup. A nested fn cannot capture
                // an outer generic (E0401), but that forbidden reference is
                // still not evidence of a primitive with the same spelling.
                if ast::Module::can_cast(ancestor.kind()) {
                    break;
                }
                if let Some(item) = ast::Fn::cast(ancestor.clone()) {
                    add_generics(item.generic_param_list());
                } else if let Some(item) = ast::Impl::cast(ancestor.clone()) {
                    add_generics(item.generic_param_list());
                } else if let Some(item) = ast::Trait::cast(ancestor) {
                    add_generics(item.generic_param_list());
                }
            }
        }
        root_bindings.extend(names.iter().cloned());
        // A standard-looking import can name a local module or an extern-crate
        // rename. Three roots require at most three propagation rounds, including
        // a chain whose dependency order is alloc -> core -> std.
        let mut rebound_roots = Vec::new();
        for _ in 0..3 {
            let before = rebound_roots.len();
            for root in ["std", "core", "alloc"] {
                if !rebound_roots.contains(&root)
                    && (root_bindings.contains(root)
                        || imports
                            .iter()
                            .any(|import| import.binds(root, &rebound_roots)))
                {
                    rebound_roots.push(root);
                }
            }
            if before == rebound_roots.len() {
                break;
            }
        }
        let mut unresolved_glob = false;
        for import in imports {
            if import.glob {
                unresolved_glob |= !import.is_std_source(&rebound_roots);
            } else if let Some(name) = &import.name
                && import.binds(name, &rebound_roots)
            {
                names.insert(name.clone());
            }
        }
        Self {
            names,
            unresolved_glob,
        }
    }

    pub(crate) fn shadows(&self, name: &str) -> bool {
        self.unresolved_glob || self.names.contains(name)
    }
}

struct TypeImportBinding {
    root: Option<String>,
    name: Option<String>,
    renamed: bool,
    glob: bool,
}

impl TypeImportBinding {
    fn from_tree(tree: &ast::UseTree) -> Self {
        // The full path: this leaf's segments behind every enclosing prefix.
        let mut segments = Vec::new();
        let mut current = Some(tree.clone());
        while let Some(tree) = current {
            if let Some(path) = tree.path() {
                let text = path.syntax().text().to_string();
                segments.splice(
                    0..0,
                    text.split("::")
                        .map(|s| s.trim().trim_start_matches("r#").to_string()),
                );
            }
            current = tree
                .syntax()
                .parent()
                .and_then(ast::UseTreeList::cast)
                .and_then(|list| list.syntax().parent())
                .and_then(ast::UseTree::cast);
        }
        let root = segments.iter().find(|segment| !segment.is_empty()).cloned();
        let rename = tree.rename();
        let name = match &rename {
            // `use std::sync::Mutex as Vec` shadows `Vec` as surely as a local
            // import does.
            Some(rename) => rename
                .name()
                .map(|ident| ident.text().trim_start_matches("r#").to_string()),
            // A std path keeps its own name; the same-named std types ripr
            // assumes (`Result` aside, which needs both arguments) compare.
            // `use a::Name::{self}` binds the segment before `self`.
            None => {
                let leaf = match segments.as_slice() {
                    [.., parent, last] if last == "self" => Some(parent),
                    [.., last] => Some(last),
                    [] => None,
                };
                leaf.cloned()
            }
        };
        Self {
            root,
            name,
            renamed: rename.is_some(),
            glob: tree.star_token().is_some(),
        }
    }

    fn is_std_source(&self, rebound_roots: &[&str]) -> bool {
        self.root.as_deref().is_some_and(|root| {
            matches!(root, "std" | "core" | "alloc") && !rebound_roots.contains(&root)
        })
    }

    fn binds(&self, name: &str, rebound_roots: &[&str]) -> bool {
        if self.glob {
            !self.is_std_source(rebound_roots)
        } else {
            self.name.as_deref() == Some(name)
                && (self.renamed || !self.is_std_source(rebound_roots))
        }
    }
}

/// Whether `source` parses without errors under the analyzer's own parse.
pub(crate) fn rust_source_parses_cleanly(source: &str) -> bool {
    parse_clean_source_file(source).is_some()
}

/// The 1-based line of a byte offset into `source` (1 when the offset is
/// not inside it), answered from newline offsets read once. Counting the
/// newlines before each function's start and end instead reads the file
/// once per function, so a lookup in a file of many functions was
/// quadratic and a check that asks once per finding was cubic (#15621).
fn source_line_of(source: &str) -> impl Fn(TextSize) -> usize + '_ {
    let newlines: Vec<usize> = source.match_indices('\n').map(|(at, _)| at).collect();
    move |at: TextSize| {
        let at = usize::from(at);
        source
            .get(..at)
            .map_or(1, |_| newlines.partition_point(|&newline| newline < at) + 1)
    }
}

/// 1-based inclusive line span of the innermost `fn` containing `line`.
pub(crate) fn owner_fn_line_span(source: &str, line: usize) -> Option<(usize, usize)> {
    let parse = parse_clean_source_file(source)?;
    let line_of = source_line_of(source);
    parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            let range = function.syntax().text_range();
            line_of(range.start()) <= line && line <= line_of(range.end())
        })
        .max_by_key(|function| function.syntax().text_range().start())
        .map(|function| {
            let range = function.syntax().text_range();
            (line_of(range.start()), line_of(range.end()))
        })
}

/// Source text of every syntax node whose lines reach `line` or a neighbor
/// (a hunk header can be one line off), inside the innermost `fn` that
/// contains `line` (the whole file outside a function). `None` when the
/// file does not parse cleanly. A caller comparing a finding's expression
/// with these texts asks "is this exact expression written here", which a
/// substring test cannot: `a > 10` is a substring of `b - a > 10`, but no
/// node of that comparison reads `a > 10` (#17996).
pub(crate) fn syntax_node_texts_near_line(source: &str, line: usize) -> Option<Vec<String>> {
    let parse = parse_clean_source_file(source)?;
    let line_of = source_line_of(source);
    let (scope_start, scope_end) = owner_fn_line_span(source, line).unwrap_or((1, usize::MAX));
    let reach_lo = line.saturating_sub(1).max(scope_start);
    let reach_hi = line.saturating_add(1).min(scope_end);
    Some(
        parse
            .tree()
            .syntax()
            .descendants()
            .filter(|node| {
                let range = node.text_range();
                let (first, last) = (line_of(range.start()), line_of(range.end()));
                scope_start <= first && last <= scope_end && first <= reach_hi && reach_lo <= last
            })
            .map(|node| node.text().to_string())
            .collect(),
    )
}

impl OwnerSignature {
    /// Observed call shape as written, e.g. `greet(name: &str) -> String`;
    /// methods are qualified by their self type and keep the receiver slot
    /// (`Bag::push(&mut self, value: i32) -> bool`), and `()`-returning
    /// functions omit the arrow. This is observed source data for drill-in
    /// surfaces, not a synthesized call: a typed `self` receiver, an `async`
    /// owner, unbound type/const generics, or an owner that cannot be named
    /// and called from a test (`OwnerContainer::Unsupported` / `GenericImpl`)
    /// decline with `None` (#7796, #8259). An `async fn` call yields a
    /// future, not the declared output; projecting `advance(input: u8) -> u8`
    /// would make explain/context look like a direct call returns `u8`.
    pub(crate) fn call_shape(&self) -> Option<String> {
        if self.receiver == Some(OwnerReceiver::Typed) || self.has_type_generics || self.is_async {
            return None;
        }
        let name = match &self.container {
            OwnerContainer::Free => self.name.clone(),
            OwnerContainer::Inherent { self_type } => format!("{self_type}::{}", self.name),
            OwnerContainer::TraitImpl { self_type, .. } => format!("{self_type}::{}", self.name),
            OwnerContainer::GenericImpl(_) | OwnerContainer::Unsupported(_) => return None,
        };
        let mut params: Vec<String> = Vec::new();
        if let Some(receiver) = &self.receiver {
            params.push(
                match receiver {
                    OwnerReceiver::Value => "self",
                    OwnerReceiver::Ref => "&self",
                    OwnerReceiver::RefMut => "&mut self",
                    OwnerReceiver::Typed => return None,
                }
                .to_string(),
            );
        }
        params.extend(self.params.iter().map(|param| match &param.name {
            Some(name) => format!("{name}: {}", param.ty),
            None => param.ty.clone(),
        }));
        match &self.return_type {
            Some(return_type) => Some(format!("{name}({}) -> {return_type}", params.join(", "))),
            None => Some(format!("{name}({})", params.join(", "))),
        }
    }
}

/// Signature of the innermost `fn` containing 1-based `line`, when the file
/// parses and a function covers that line. `None` when sibling functions
/// share the line (`fn a() {} fn b() {}` on one line): a line-only lookup
/// cannot tell which one owns the changed expression, and naming the wrong
/// owner is worse than declining (#7796 review).
pub(crate) fn owner_signature_at_line(source: &str, line: usize) -> Option<OwnerSignature> {
    let parse = parse_clean_source_file(source)?;
    let line_of = source_line_of(source);
    let covering: Vec<ast::Fn> = parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            let range = function.syntax().text_range();
            line_of(range.start()) <= line && line <= line_of(range.end())
        })
        .collect();
    // Sibling ambiguity: two covering functions whose ranges do not nest
    // cannot be told apart by line. Nested coverage (a function-local `fn`)
    // is fine — the innermost start wins, as `owner_signature_at` decides.
    let disjoint_siblings = covering.iter().any(|a| {
        covering.iter().any(|b| {
            a.syntax().text_range().end() <= b.syntax().text_range().start()
                || b.syntax().text_range().end() <= a.syntax().text_range().start()
        })
    });
    if disjoint_siblings {
        return None;
    }
    let innermost = covering
        .iter()
        .max_by_key(|function| function.syntax().text_range().start())?;
    let start_line = line_of(innermost.syntax().text_range().start());
    let start_offset = if start_line <= 1 {
        0
    } else {
        source
            .match_indices('\n')
            .nth(start_line - 2)
            .map(|(idx, _)| idx + 1)?
    };
    // Land on the line's first token: leading whitespace is outside the
    // parser's `fn` text range, so the raw line start could miss it.
    let line_text = source.get(start_offset..)?;
    let offset = start_offset + (line_text.len() - line_text.trim_start().len());
    owner_signature_at(source, offset)
}

/// Observed call shape of the `fn` owning 1-based `line` in `root`/`file`
/// (the context-packet/explain drill-in projection, #7796). `None` when the
/// source is missing or unparsed, no function covers the line, or the shape
/// is not honestly nameable. No assertion value is synthesized here.
///
/// The file is read through the index's [`rust_source_text`] boundary, so a
/// leading BOM does not fail the clean parse and a CRLF checkout does not
/// carry `\r` into a multi-line parameter or return type (#14230).
pub(crate) fn owner_call_shape_at_line(
    root: &std::path::Path,
    file: &std::path::Path,
    line: usize,
) -> Option<String> {
    let bytes = std::fs::read(root.join(file)).ok()?;
    let source = rust_source_text(&bytes);
    // rustc rejects a file that is not UTF-8; a lossy decode is not a shape
    // the user wrote, so it stays unnamed as before.
    if source.not_utf8 {
        return None;
    }
    owner_signature_at_line(&source.text, line)?.call_shape()
}

/// Whether the innermost struct-literal field at `byte_offset` belongs to the
/// value its owning `fn` returns directly: the struct literal is that
/// function's tail expression (through parentheses and nested block tails)
/// or the operand of a `return` outside any closure. A field nested inside
/// another literal, a call argument, a branch, or a `let` is not. `None`
/// when the file does not parse or no struct-literal field covers the
/// offset.
pub(crate) fn field_init_is_returned(source: &str, byte_offset: usize) -> Option<bool> {
    let parse = parse_clean_source_file(source)?;
    let offset = TextSize::try_from(byte_offset).ok()?;
    let tree = parse.tree();
    let field = tree
        .syntax()
        .descendants()
        .filter_map(ast::RecordExprField::cast)
        .filter(|field| field.syntax().text_range().contains_inclusive(offset))
        .max_by_key(|field| field.syntax().text_range().start())?;
    let record = field.syntax().ancestors().find_map(ast::RecordExpr::cast)?;
    let owner = field.syntax().ancestors().find_map(ast::Fn::cast)?;
    let mut node = record.syntax().clone();
    loop {
        let Some(parent) = node.parent() else {
            return Some(false);
        };
        if ast::ParenExpr::can_cast(parent.kind()) {
            node = parent;
            continue;
        }
        if ast::ReturnExpr::can_cast(parent.kind()) {
            let in_closure = parent
                .ancestors()
                .take_while(|ancestor| ancestor != owner.syntax())
                .any(|ancestor| {
                    // A closure, `async` block or `const` block scopes its
                    // own `return`.
                    ast::ClosureExpr::can_cast(ancestor.kind())
                        || ast::BlockExpr::cast(ancestor).is_some_and(|block| {
                            block.async_token().is_some() || block.const_token().is_some()
                        })
                });
            return Some(!in_closure);
        }
        let Some(list) = ast::StmtList::cast(parent) else {
            return Some(false);
        };
        if list.tail_expr().map(|tail| tail.syntax().clone()) != Some(node) {
            return Some(false);
        }
        // The tail of a plain (or `unsafe`) block is that block's value; an
        // `async` block yields a future and a labelled block can `break`
        // with another value, so neither passes the literal through.
        let Some(block) = list.syntax().parent().and_then(ast::BlockExpr::cast) else {
            return Some(false);
        };
        if block.async_token().is_some() || block.label().is_some() {
            return Some(false);
        }
        let Some(outer) = block.syntax().parent() else {
            return Some(false);
        };
        if ast::Fn::cast(outer.clone()).is_some_and(|function| function == owner) {
            return Some(true);
        }
        node = block.syntax().clone();
    }
}

fn signature_of(function: &ast::Fn) -> OwnerSignature {
    let name = function
        .name()
        .map(|name| name.text().to_string())
        .unwrap_or_default();
    let param_list = function.param_list();
    let receiver = param_list
        .as_ref()
        .and_then(|list| list.self_param())
        .map(|self_param| {
            if self_param.ty().is_some() {
                OwnerReceiver::Typed
            } else if self_param.amp_token().is_none() {
                OwnerReceiver::Value
            } else if self_param.mut_token().is_some() {
                OwnerReceiver::RefMut
            } else {
                OwnerReceiver::Ref
            }
        });
    let params = param_list
        .map(|list| {
            list.params()
                .map(|param| OwnerParam {
                    name: param.pat().and_then(|pat| match pat {
                        ast::Pat::IdentPat(ident) if ident.pat().is_none() => {
                            ident.name().map(|name| name.text().to_string())
                        }
                        _ => None,
                    }),
                    ty: param
                        .ty()
                        .map(|ty| ty.syntax().text().to_string())
                        .unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();
    let return_type = function
        .ret_type()
        .and_then(|ret| ret.ty())
        .map(|ty| ty.syntax().text().to_string())
        .filter(|ty| ty.trim() != "()");
    let has_type_generics = function.generic_param_list().is_some_and(|list| {
        list.generic_params()
            .any(|param| !matches!(param, ast::GenericParam::LifetimeParam(_)))
    });
    let mut parent_modules = function
        .syntax()
        .ancestors()
        .skip(1)
        .filter_map(ast::Module::cast)
        .filter(|module| !module_attributes_require_test(module))
        .filter_map(|module| module.name().map(|name| name.text().to_string()))
        .collect::<Vec<_>>();
    parent_modules.reverse();
    let container = container_of(function);
    let has_unnameable_parameter_projection = matches!(container, OwnerContainer::TraitImpl { .. })
        && !stub_parameter_projections_are_nameable(function);
    OwnerSignature {
        name,
        container,
        has_unnameable_parameter_projection,
        receiver,
        params,
        return_type,
        is_async: function.async_token().is_some(),
        is_unsafe: function.unsafe_token().is_some(),
        has_type_generics,
        parent_modules,
    }
}

/// A binding in this impl, or a declaration in the implemented trait itself,
/// establishes that `<T as Trait>::Name` names the same item as `Self::Name`.
/// A supertrait can supply that name too, and `<T as Trait>::Name` does not
/// reach a supertrait's member, so only those two sources count.
fn stub_parameter_projections_are_nameable(function: &ast::Fn) -> bool {
    let mut types = function
        .param_list()
        .into_iter()
        .flat_map(|params| params.params())
        .filter_map(|param| param.ty());
    let items = function
        .syntax()
        .parent()
        .and_then(ast::AssocItemList::cast);
    let owner_impl = items
        .as_ref()
        .and_then(|items| items.syntax().parent())
        .and_then(ast::Impl::cast);
    let trait_items = owner_impl.as_ref().and_then(implemented_trait_items);
    // `Some(is_const)` for an enabled member of that name in the impl or the
    // implemented trait.
    let member_kind = |name: &str| {
        items
            .iter()
            .chain(trait_items.iter())
            .flat_map(|items| items.assoc_items())
            .filter_map(|item| {
                // Array lengths and const arguments may also use `Self::NAME`.
                let (declared, mut attrs, is_const) = match item {
                    ast::AssocItem::TypeAlias(alias) => (alias.name(), alias.attrs(), false),
                    ast::AssocItem::Const(constant) => (constant.name(), constant.attrs(), true),
                    _ => return None,
                };
                (declared.is_some_and(|declared| {
                    rust_ident_name(declared.text()) == rust_ident_name(name)
                }) && attrs.all(|attr| {
                    attribute_test_build_availability(&attr.syntax().text().to_string())
                        == Some(true)
                }))
                .then_some(is_const)
            })
            .reduce(|left, right| left || right)
    };
    // `Self::NAME` prefers an inherent constant of the self type over the
    // trait's, while the stub spells `<T as Trait>::NAME`; associated types
    // have no stable inherent form, so only constants need this check.
    let defines_member = |name: &str| match member_kind(name) {
        Some(false) => true,
        Some(true) => owner_impl
            .as_ref()
            .is_some_and(|item| !inherent_const_may_shadow(item, rust_ident_name(name))),
        None => false,
    };
    types.all(|ty| {
        // Include projections inside type macros. Ignore comments and literals.
        let mut tokens = ty
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| !token.kind().is_trivia())
            .peekable();
        while let Some(token) = tokens.next() {
            if token.text() != "Self" {
                continue;
            }
            let Some(colons) = tokens
                .next_if(|token| matches!(token.kind(), SyntaxKind::COLON2 | SyntaxKind::COLON))
            else {
                continue;
            };
            // Macro token trees carry the two punctuation tokens separately.
            if colons.kind() == SyntaxKind::COLON
                && tokens
                    .next_if(|token| token.kind() == SyntaxKind::COLON)
                    .is_none()
            {
                continue;
            }
            let Some(name) = tokens.next() else {
                return false;
            };
            // The type renderer rewrites the literal prefix `Self::`.
            if token.text_range().end() != colons.text_range().start()
                || !defines_member(name.text())
            {
                return false;
            }
        }
        true
    })
}

/// Inherent associated constants of the primitive types on stable Rust.
const PRIMITIVE_INHERENT_CONSTS: &[&str] = &[
    "BITS",
    "DIGITS",
    "EPSILON",
    "INFINITY",
    "MANTISSA_DIGITS",
    "MAX",
    "MAX_10_EXP",
    "MAX_EXP",
    "MIN",
    "MIN_10_EXP",
    "MIN_EXP",
    "MIN_POSITIVE",
    "NAN",
    "NEG_INFINITY",
    "RADIX",
    "REPLACEMENT_CHARACTER",
    "UNICODE_VERSION",
];

const PRIMITIVE_TYPES: &[&str] = &[
    "bool", "char", "f32", "f64", "i8", "i16", "i32", "i64", "i128", "isize", "str", "u8", "u16",
    "u32", "u64", "u128", "usize",
];

/// Whether the impl's self type may have an inherent constant `name`, which
/// `Self::name` would reach instead of the trait's member (#17113 review).
///
/// A primitive's inherent constants are a known list. A type declared in the
/// impl's own module is checked against the inherent impls in this file,
/// including impls written through any type alias in the file. A file with a
/// `use … as` rename, a non-path inherent self type, an item-level or
/// impl-item macro call or a macro body that writes `impl` answers yes. An inherent impl in
/// another file, or one a statement-position macro call from another crate
/// expands to, remains outside this file-local read; that leaves a stub that
/// fails to compile, never one that passes wrongly.
/// Any other self type (from `std` or another module) has an unknown set of
/// inherent constants, so the answer stays yes and the stub is refused.
fn inherent_const_may_shadow(item: &ast::Impl, name: &str) -> bool {
    let Some(ast::Type::PathType(self_ty)) = item.self_ty() else {
        return true;
    };
    let Some(path) = self_ty.path() else {
        return true;
    };
    if path.qualifier().is_some() {
        return true;
    }
    let Some(type_name) = path
        .segment()
        .and_then(|segment| segment.name_ref())
        .map(|name_ref| rust_ident_name(name_ref.text()).to_string())
    else {
        return true;
    };
    if PRIMITIVE_TYPES.contains(&type_name.as_str()) {
        return PRIMITIVE_INHERENT_CONSTS.contains(&name);
    }
    let names_type = |node: &ra_ap_syntax::SyntaxNode| {
        let declared = ast::Struct::cast(node.clone())
            .and_then(|it| it.name())
            .or_else(|| ast::Enum::cast(node.clone()).and_then(|it| it.name()))
            .or_else(|| ast::Union::cast(node.clone()).and_then(|it| it.name()));
        declared.is_some_and(|declared| rust_ident_name(declared.text()) == type_name)
    };
    let declared_here = item
        .syntax()
        .parent()
        .is_some_and(|parent| parent.children().any(|child| names_type(&child)));
    if !declared_here {
        return true;
    }
    // Count every inherent impl in the file written under that name or under
    // any free type alias in the file (`type Alias = Meter; impl Alias {}`),
    // cfg-disabled ones included, so the check only errs toward refusal.
    let Some(root) = item.syntax().ancestors().last() else {
        return true;
    };
    // Spellings this file-local read cannot follow make the answer yes: a
    // `use … as X` rename, an inherent impl whose self type is not a plain
    // path (`impl (Meter) {}`), an item-level or impl-item macro call
    // (`impl Meter { consts!(); }`), or a macro body
    // that writes `impl`, since the parser does not see what it expands to.
    let unreadable = root.descendants().any(|node| {
        ast::Rename::can_cast(node.kind())
            || ast::Impl::cast(node.clone()).is_some_and(|other| {
                other.trait_().is_none() && !matches!(other.self_ty(), Some(ast::Type::PathType(_)))
            })
            || (ast::MacroCall::can_cast(node.kind())
                && node.parent().is_some_and(|parent| {
                    matches!(
                        parent.kind(),
                        SyntaxKind::SOURCE_FILE
                            | SyntaxKind::ITEM_LIST
                            | SyntaxKind::ASSOC_ITEM_LIST
                    )
                }))
            || ((ast::MacroRules::can_cast(node.kind()) || ast::MacroDef::can_cast(node.kind()))
                && node
                    .descendants_with_tokens()
                    .any(|element| element.kind() == SyntaxKind::IMPL_KW))
    });
    if unreadable {
        return true;
    }
    let mut spellings = vec![type_name];
    spellings.extend(
        root.descendants()
            .filter_map(ast::TypeAlias::cast)
            .filter(|alias| alias.ty().is_some())
            .filter_map(|alias| alias.name())
            .map(|alias| rust_ident_name(alias.text()).to_string()),
    );
    root.descendants()
        .filter_map(ast::Impl::cast)
        .filter(|other| other.trait_().is_none())
        .filter(|other| {
            matches!(other.self_ty(), Some(ast::Type::PathType(ty))
                if ty.path().and_then(|p| p.segment()).and_then(|s| s.name_ref())
                    .is_some_and(|n| spellings.iter().any(|spelled| rust_ident_name(n.text()) == spelled)))
        })
        .filter_map(|other| other.assoc_item_list())
        .flat_map(|list| list.assoc_items())
        .any(|member| {
            matches!(member, ast::AssocItem::Const(constant)
                if constant.name().is_some_and(|n| rust_ident_name(n.text()) == name))
        })
}

/// The items of the trait an impl implements, when that trait is declared in
/// the impl's own module under the bare name the impl writes.
///
/// A trait item in the same module is what a single-segment name resolves to:
/// a `use` of the same name in that module would not compile beside it, and a
/// glob import yields to it. A qualified path (`a::Trait`, `crate::a::Trait`)
/// stays unresolved here, because the same file can be mounted in more than one
/// target (`#[path]`), where `crate::` names a different module. A trait
/// imported from elsewhere, declared by a macro, or behind a cfg a plain test
/// build may not enable also stays unresolved, so its projections keep the
/// conservative refusal.
fn implemented_trait_items(item: &ast::Impl) -> Option<ast::AssocItemList> {
    let ast::Type::PathType(trait_ty) = item.trait_()? else {
        return None;
    };
    // Only a bare identifier: no qualifier, leading `::` or generic arguments.
    let written = trait_ty.syntax().text().to_string();
    let name = rust_ident_name(written.trim()).to_string();
    if name.is_empty() || !name.chars().all(|c| c == '_' || c.is_alphanumeric()) {
        return None;
    }
    let mut declared = item
        .syntax()
        .parent()?
        .children()
        .filter_map(ast::Trait::cast)
        .filter(|candidate| {
            candidate
                .name()
                .is_some_and(|declared| rust_ident_name(declared.text()) == name)
        });
    let candidate = declared.next()?;
    // Two same-named declarations only compile when cfgs choose between them;
    // do not guess which one a test build sees.
    if declared.next().is_some()
        || candidate.attrs().any(|attr| {
            attribute_test_build_availability(&attr.syntax().text().to_string()) != Some(true)
        })
    {
        return None;
    }
    candidate.assoc_item_list()
}

fn container_of(function: &ast::Fn) -> OwnerContainer {
    // A cfg on the owner, an enclosing module or the file (outer or inner
    // attribute) that a plain `cargo test` build may not enable would leave
    // the stub compiled out, so the printed run builds zero tests.
    let gated = function.syntax().ancestors().any(|node| {
        node.children().filter_map(ast::Attr::cast).any(|attr| {
            attribute_test_build_availability(&attr.syntax().text().to_string()) != Some(true)
        })
    });
    if gated {
        return OwnerContainer::Unsupported(
            "owner sits behind a cfg a plain test build may not enable",
        );
    }
    for ancestor in function.syntax().ancestors().skip(1) {
        if ast::Fn::can_cast(ancestor.kind()) {
            return OwnerContainer::Unsupported("owner is nested inside another function body");
        }
        if ast::Trait::can_cast(ancestor.kind()) {
            return OwnerContainer::Unsupported("owner is a trait default method");
        }
        if let Some(item) = ast::Impl::cast(ancestor.clone()) {
            // An impl inside a fn body or a `const _` block sees names a
            // test module cannot reach.
            let at_module_level = item.syntax().parent().is_some_and(|parent| {
                ast::SourceFile::can_cast(parent.kind())
                    || parent
                        .parent()
                        .is_some_and(|grand| ast::Module::can_cast(grand.kind()))
            });
            if !at_module_level {
                return OwnerContainer::Unsupported("owner impl is local to a block");
            }
            let has_generics = item.generic_param_list().is_some_and(|list| {
                list.generic_params()
                    .any(|param| !matches!(param, ast::GenericParam::LifetimeParam(_)))
            });
            if has_generics {
                return OwnerContainer::GenericImpl("owner impl declares type or const generics");
            }
            let Some(ast::Type::PathType(path)) = item.self_ty() else {
                return OwnerContainer::Unsupported("owner impl self type is not a plain path");
            };
            // Lifetime arguments (`Parser<'a>`, `Parser<'_>`) are inferred at
            // the call, so only type or const arguments block the stub.
            let non_lifetime_argument = path
                .syntax()
                .descendants()
                .filter_map(ast::GenericArgList::cast)
                .flat_map(|list| list.generic_args())
                .any(|arg| !matches!(arg, ast::GenericArg::LifetimeArg(_)));
            if non_lifetime_argument {
                return OwnerContainer::GenericImpl(
                    "owner impl self type has type or const generic arguments",
                );
            }
            let self_type = path.syntax().text().to_string();
            return match item.trait_() {
                Some(trait_ty) => OwnerContainer::TraitImpl {
                    self_type,
                    trait_path: match trait_ty {
                        ast::Type::PathType(trait_path) => {
                            Some(trait_path.syntax().text().to_string())
                        }
                        _ => None,
                    },
                },
                None => OwnerContainer::Inherent { self_type },
            };
        }
        if ast::Module::can_cast(ancestor.kind()) || ast::SourceFile::can_cast(ancestor.kind()) {
            return OwnerContainer::Free;
        }
    }
    OwnerContainer::Free
}

/// A top-level comparison `lhs op rhs` in a seam expression, as written.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ComparisonFact {
    pub(crate) lhs: String,
    pub(crate) op: String,
    pub(crate) rhs: String,
}

/// Parse `expression` and return its comparison when the whole expression
/// is exactly one `<`, `<=`, `>`, `>=`, `==`, or `!=` (an optional leading
/// `if` is ignored). Compound conditions return `None`.
pub(crate) fn single_comparison(expression: &str) -> Option<ComparisonFact> {
    let trimmed = expression.trim();
    let condition = trimmed.strip_prefix("if ").unwrap_or(trimmed).trim();
    let wrapped = format!("fn ripr_probe() {{ let _ = {condition}; }}");
    let parse = parse_clean_source_file(&wrapped)?;
    let let_stmt = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::LetStmt::cast)?;
    let ast::Expr::BinExpr(binary) = let_stmt.initializer()? else {
        return None;
    };
    let op = binary.op_token()?.text().to_string();
    if !matches!(op.as_str(), "<" | "<=" | ">" | ">=" | "==" | "!=") {
        return None;
    }
    Some(ComparisonFact {
        lhs: binary.lhs()?.syntax().text().to_string(),
        op,
        rhs: binary.rhs()?.syntax().text().to_string(),
    })
}

/// Parse `expression` and return its operands when the whole expression is
/// exactly one `&&` or `||` (an optional leading `if` is ignored). A chain
/// (`a && b && c`, `a || b && c`) returns `None`: which of its operators
/// changed is not recoverable from the text. Parenthesized operands are kept
/// whole.
pub(crate) fn single_logical(expression: &str) -> Option<ComparisonFact> {
    let trimmed = expression.trim();
    let condition = trimmed.strip_prefix("if ").unwrap_or(trimmed).trim();
    let wrapped = format!("fn ripr_probe() {{ let _ = {condition}; }}");
    let parse = parse_clean_source_file(&wrapped)?;
    let let_stmt = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::LetStmt::cast)?;
    // `if (in_stock || paid)` is the same connective behind parentheses.
    let mut initializer = let_stmt.initializer()?;
    while let ast::Expr::ParenExpr(paren) = initializer {
        initializer = paren.expr()?;
    }
    let ast::Expr::BinExpr(binary) = initializer else {
        return None;
    };
    let is_logical = |binary: &ast::BinExpr| {
        binary
            .op_token()
            .is_some_and(|token| matches!(token.text(), "&&" | "||"))
    };
    if !is_logical(&binary) {
        return None;
    }
    let (lhs, rhs) = (binary.lhs()?, binary.rhs()?);
    // A `let` operand (`if let Some(x) = y && z`) is a pattern binding, not a
    // free boolean, so "exactly one is true" would not describe it.
    if [&lhs, &rhs].iter().any(|operand| {
        matches!(operand, ast::Expr::LetExpr(_))
            || matches!(operand, ast::Expr::BinExpr(inner) if is_logical(inner))
    }) {
        return None;
    }
    Some(ComparisonFact {
        lhs: lhs.syntax().text().to_string(),
        op: binary.op_token()?.text().to_string(),
        rhs: rhs.syntax().text().to_string(),
    })
}

/// One argument of a call's argument list, as the parser split it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CallArgumentFact {
    pub(crate) text: String,
    /// The argument's value is produced by a function or method call
    /// (`big_order()`, `build::<Order>()`, `fixtures::order()`,
    /// `order.amount()`), possibly behind parentheses, a reference, `?`,
    /// or a field read (`big_order().amount`). Macros, literals, paths,
    /// operators, closures and blocks are not.
    pub(crate) built_by_call: bool,
}

/// Parse `contents`, the text between a call's parentheses, as one
/// argument list and classify each argument from the syntax tree. `None`
/// when the text is not exactly one clean argument list.
pub(crate) fn call_argument_facts(contents: &str) -> Option<Vec<CallArgumentFact>> {
    let wrapped = format!("fn ripr_probe() {{ ripr_call({contents}); }}");
    let parse = parse_clean_source_file(&wrapped)?;
    let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
    let body = function.body()?.stmt_list()?;
    let mut statements = body.statements();
    let ast::Stmt::ExprStmt(statement) = statements.next()? else {
        return None;
    };
    if statements.next().is_some() || body.tail_expr().is_some() {
        return None;
    }
    let ast::Expr::CallExpr(call) = statement.expr()? else {
        return None;
    };
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    if callee.syntax().text() != "ripr_call" {
        return None;
    }
    Some(
        call.arg_list()?
            .args()
            .map(|argument| CallArgumentFact {
                text: argument.syntax().text().to_string(),
                built_by_call: expression_built_by_call(&argument),
            })
            .collect(),
    )
}

/// The top-level argument texts of every direct call naming `callee` in
/// `text`, read from the clean syntax tree. Assertion macro arguments are
/// split by the parser's token tree and each argument expression is parsed in
/// turn, so commas inside brackets, braces, parentheses, strings, chars or
/// comments never divide a call, and non-ASCII text is preserved. `None` when
/// `text` does not parse cleanly or an assertion argument is not one
/// expression; callers treat that as unread and keep credit.
pub(crate) fn direct_call_argument_lists(text: &str, callee: &str) -> Option<Vec<Vec<String>>> {
    let wrapped = format!("fn ripr_probe() {{ {text} }}");
    let parse = parse_clean_source_file(&wrapped)?;
    let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
    let body = function.body()?.stmt_list()?;
    let mut calls = Vec::new();
    collect_direct_call_arguments(body.syntax(), callee, &mut calls)?;
    Some(calls)
}

fn collect_direct_call_arguments(
    node: &ra_ap_syntax::SyntaxNode,
    callee: &str,
    calls: &mut Vec<Vec<String>>,
) -> Option<()> {
    for expression in node.descendants().filter_map(ast::Expr::cast) {
        match expression {
            ast::Expr::CallExpr(call) => {
                if call_callee_name(&call).as_deref() != Some(callee) {
                    continue;
                }
                let arguments = call
                    .arg_list()?
                    .args()
                    .map(|argument| argument.syntax().text().to_string())
                    .collect::<Vec<_>>();
                calls.push(arguments);
            }
            ast::Expr::MacroExpr(macro_expression) => {
                let call = macro_expression.macro_call()?;
                let tree = call.token_tree()?;
                for argument in super::local_test_macros::top_level_argument_texts(&tree)? {
                    let parsed = parse_expression(&argument)?;
                    collect_direct_call_arguments(parsed.syntax(), callee, calls)?;
                }
            }
            _ => {}
        }
    }
    Some(())
}

fn call_callee_name(call: &ast::CallExpr) -> Option<String> {
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    let segment = callee.path()?.segments().last()?;
    segment
        .name_ref()
        .map(|name| name.text().trim_start_matches("r#").to_string())
}

fn parse_expression(text: &str) -> Option<ast::Expr> {
    let wrapped = format!("fn ripr_probe() {{ {text} }}");
    let parse = parse_clean_source_file(&wrapped)?;
    let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
    let body = function.body()?.stmt_list()?;
    if body.statements().next().is_some() {
        return None;
    }
    body.tail_expr()
}

fn expression_built_by_call(expression: &ast::Expr) -> bool {
    match expression {
        ast::Expr::CallExpr(_) | ast::Expr::MethodCallExpr(_) => true,
        ast::Expr::ParenExpr(inner) => inner.expr().is_some_and(|e| expression_built_by_call(&e)),
        ast::Expr::RefExpr(inner) => inner.expr().is_some_and(|e| expression_built_by_call(&e)),
        ast::Expr::TryExpr(inner) => inner.expr().is_some_and(|e| expression_built_by_call(&e)),
        ast::Expr::FieldExpr(inner) => inner.expr().is_some_and(|e| expression_built_by_call(&e)),
        _ => false,
    }
}

/// Start offsets of identifier tokens spelled `name`, read from the clean
/// parse so comments and string literals never count. Empty when the file
/// does not parse cleanly.
pub(crate) fn identifier_offsets(source: &str, name: &str) -> Vec<usize> {
    let Some(parse) = parse_clean_source_file(source) else {
        return Vec::new();
    };
    parse
        .tree()
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == SyntaxKind::IDENT && token.text() == name)
        .map(|token| usize::from(token.text_range().start()))
        .collect()
}

#[cfg(test)]
mod tests;
