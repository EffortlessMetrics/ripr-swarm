//! Which spelled `path::Type::name(..)` calls run an inherent owner that takes
//! no `self` (#19954).
//!
//! The caller already settled that the call names the owner's type name and
//! method name. This guard refuses the call only when something else could
//! answer it:
//!
//! - the path's root is another crate or module bound to the name the owner's
//!   crate has (`extern crate other as demo;`, a local `mod demo`),
//! - the owner is compiled out of the caller's build,
//! - a trait method of the same name could answer because the owner is not
//!   shown to be visible and compiled at the call, or
//! - the type name may be bound to another item (an alias, a rename, a second
//!   type whose method has the same name), and the path is not shown to reach
//!   the owner's type.
//!
//! Without such a rival the call would not compile unless it ran the owner.

use super::{
    CrateLayout, anchored_rest, collect_use_leaves, declaration_chain_reaches_file_for_caller,
    is_plain_integration_test, module_path_of, own_crate_names_of, package_key_in,
    package_remaps_owner_module_paths, under_tests_dir,
};
use crate::analysis::facts::{FunctionContainer, FunctionImplContext, FunctionSummary};
use crate::analysis::rust_index::{RustIndex, TestSummary};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode,
    ast::{self, HasAttrs, HasName, HasVisibility},
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// How many imports one path root is followed through.
const MAX_ROOT_IMPORTS: usize = 3;

/// Whether a type-path call of an inherent associated function may credit the
/// owner. Method-call syntax and free functions are unchanged.
pub(in crate::analysis) fn inherent_spelled_path_admits_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    qualifier: &Option<Vec<String>>,
    is_method: bool,
) -> bool {
    if is_method
        || owner.item.has_self_param
        || !matches!(owner.item.container, FunctionContainer::Inherent { .. })
    {
        return true;
    }
    // Only `path::Type::name(..)` with at least one module segment; bare
    // `Type::name(..)` keeps the prior settlement for same-crate unit tests.
    let Some([module @ .., path_type]) = qualifier.as_deref() else {
        return true;
    };
    if module.is_empty() {
        return true;
    }
    let FunctionImplContext::Impl { self_type } = &owner.impl_context else {
        return false;
    };
    if path_type != self_type {
        return false;
    }
    let external = spelled_path_strict_external_caller(index, owner, test);
    let caller = caller_context(index, test);
    let placed = match path_root(index, owner, test, caller.as_ref(), module) {
        PathRoot::Foreign => return false,
        PathRoot::Unplaced => None,
        PathRoot::Owner(placed) => Some(placed),
    };
    let owner_module = module_path_of(owner, true);
    // #19948: a call of another module's method that only forwards to the
    // owner. That reading proves the visibility, `cfg`s and module chain of
    // both methods itself.
    if placed.is_some()
        && placed != owner_module
        && placed.as_ref().is_some_and(|placed| {
            super::sibling_forward::sibling_method_forwards_to_owner(
                index, owner, placed, self_type,
            )
        })
    {
        return true;
    }
    let reading = owner_reading(index, owner, self_type);
    let declaration = reading.declaration.as_ref();
    let build = if external {
        Some(false)
    } else {
        caller.as_ref().map(|caller| caller.in_test_build)
    };
    if let (Some(declaration), Some(build)) = (declaration, build)
        && declaration.gates(build).contains(&Some(false))
    {
        return false;
    }
    let rivals = reading.rivals;
    if !rivals.trait_method && !rivals.type_name {
        return true;
    }
    let admissible = declaration.is_some_and(|declaration| {
        if external {
            external_caller_reaches(index, owner, declaration)
        } else {
            same_crate_caller_reaches(index, owner, test, caller.as_ref(), declaration)
        }
    });
    if !admissible {
        return false;
    }
    if !rivals.type_name {
        return true;
    }
    let (Some(placed), Some(owner_module)) = (placed, owner_module) else {
        return false;
    };
    !package_remaps_owner_module_paths(index, owner)
        && !declaration.is_none_or(|declaration| declaration.impl_spells_a_path)
        && (placed == owner_module
            || super::module_reexports_self_type(index, owner, &owner_module, &placed, self_type))
}

/// What else in the workspace could answer `Type::name(..)`.
#[derive(Clone, Copy)]
struct Rivals {
    /// A trait default, or a trait impl for the owner's type name or for a
    /// self type that is not a plain name, defines the method name.
    trait_method: bool,
    /// The type name may name another type that has the method.
    type_name: bool,
}

/// What the guard reads of one owner, once per index however many calls ask.
pub(super) struct OwnerReading {
    rivals: Rivals,
    /// `None` when the owner's declaration is not found.
    declaration: Option<DeclarationReading>,
}

/// What the owner's declaration says, without its syntax tree.
struct DeclarationReading {
    /// The visibility as written, without whitespace.
    visibility: Option<String>,
    gates_in_test_build: Vec<Option<bool>>,
    gates_outside_tests: Vec<Option<bool>>,
    impl_spells_a_path: bool,
}

impl DeclarationReading {
    fn of(declaration: &ast::Fn) -> Self {
        Self {
            visibility: declaration.visibility().map(|visibility| {
                visibility
                    .syntax()
                    .text()
                    .to_string()
                    .chars()
                    .filter(|ch| !ch.is_whitespace())
                    .collect()
            }),
            gates_in_test_build: gate_readings(declaration, true),
            gates_outside_tests: gate_readings(declaration, false),
            impl_spells_a_path: impl_spells_a_path(declaration),
        }
    }

    /// How each attribute around the owner reads for the build.
    fn gates(&self, in_test_build: bool) -> &[Option<bool>] {
        if in_test_build {
            &self.gates_in_test_build
        } else {
            &self.gates_outside_tests
        }
    }

    /// Whether every `cfg` around the owner is established for the build.
    fn gates_are_open(&self, in_test_build: bool) -> bool {
        self.gates(in_test_build)
            .iter()
            .all(|reading| *reading == Some(true))
    }
}

fn owner_reading(index: &RustIndex, owner: &FunctionSummary, self_type: &str) -> Arc<OwnerReading> {
    index
        .call_identity_memos
        .spelled_owner_readings
        .get_or_build(&owner.id.0, || OwnerReading {
            rivals: rivals_of(index, owner, self_type),
            declaration: crate::analysis::classify::transitive_reach::indexed_declaration(
                index, owner,
            )
            .as_ref()
            .map(DeclarationReading::of),
        })
}

/// A trait, impl or type that a macro or an unindexed dependency supplies is
/// not seen.
fn rivals_of(index: &RustIndex, owner: &FunctionSummary, self_type: &str) -> Rivals {
    let (mut trait_method, mut same_type_name) = (false, false);
    for other in index.functions().iter() {
        if other.name != owner.name || other.id == owner.id {
            continue;
        }
        let names_type = matches!(&other.impl_context,
            FunctionImplContext::Impl { self_type: own } if own == self_type);
        same_type_name |= names_type;
        trait_method |= match &other.item.container {
            FunctionContainer::Trait { .. } => other.item.has_body,
            FunctionContainer::TraitImpl { .. } => {
                names_type || other.impl_context == FunctionImplContext::Unknown
            }
            FunctionContainer::Unknown => true,
            FunctionContainer::Free
            | FunctionContainer::Local
            | FunctionContainer::Inherent { .. } => false,
        };
    }
    let named = type_name_bindings(index, owner, self_type);
    Rivals {
        trait_method,
        type_name: same_type_name || named.rebound || (trait_method && named.definitions > 1),
    }
}

#[derive(Default)]
struct TypeNameBindings {
    /// `struct`, `enum` and `union` items of the name.
    definitions: usize,
    /// A `type` alias, a rename or an import from another crate binds it.
    rebound: bool,
}

/// How the owner's package binds `name` in its type namespace.
fn type_name_bindings(index: &RustIndex, owner: &FunctionSummary, name: &str) -> TypeNameBindings {
    let package = package_key_in(index, &owner.file);
    let mut found = TypeNameBindings::default();
    for (file, facts) in index.files().iter() {
        if !super::mentions_word(&facts.data().source, name)
            || package_key_in(index, file) != package
        {
            continue;
        }
        let Some(parse) = parse_clean_source_file(&facts.data().source) else {
            found.rebound = true;
            continue;
        };
        let tree = parse.tree();
        let is_name = |item: &dyn HasName| {
            item.name()
                .is_some_and(|ident| ident.text().trim_start_matches("r#") == name)
        };
        for node in tree.syntax().descendants() {
            if let Some(alias) = ast::TypeAlias::cast(node.clone()) {
                // An associated type is no item a module path names.
                found.rebound |= is_name(&alias)
                    && !node
                        .parent()
                        .is_some_and(|parent| ast::AssocItemList::can_cast(parent.kind()));
            } else if ast::Struct::cast(node.clone()).is_some_and(|item| is_name(&item))
                || ast::Enum::cast(node.clone()).is_some_and(|item| is_name(&item))
                || ast::Union::cast(node.clone()).is_some_and(|item| is_name(&item))
            {
                found.definitions += 1;
            }
        }
        let imports = imports_of(tree.syntax());
        let modules = declared_modules(tree.syntax());
        found.rebound |= imports.unreadable
            || imports.binding(name).any(|leaf| {
                leaf.path.last().map(String::as_str) != Some(name)
                    || leaf.path.len() > 1
                        && !under_tests_dir(file)
                        && !root_is_in_file(&modules, &imports, &leaf.path[0])
            });
    }
    found
}

/// Whether an import path's first segment stays in the crate: a path keyword,
/// or a module or import of this file.
fn root_is_in_file(modules: &BTreeSet<String>, imports: &Imports, first: &str) -> bool {
    matches!(first, "crate" | "self" | "super")
        || modules.contains(first)
        || imports.binding(first).next().is_some()
}

struct ImportLeaf {
    path: Vec<String>,
    glob: bool,
    /// The name it binds, `None` for a glob.
    name: Option<String>,
}

struct Imports {
    leaves: Vec<ImportLeaf>,
    unreadable: bool,
}

impl Imports {
    fn binding<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a ImportLeaf> {
        self.leaves
            .iter()
            .filter(move |leaf| leaf.name.as_deref() == Some(name))
    }
}

/// Every `use` and `extern crate` leaf of the file, at any depth.
/// `extern crate a as b;` reads as `use a as b;`.
fn imports_of(tree: &SyntaxNode) -> Imports {
    let mut spelled = Vec::new();
    let mut unreadable = false;
    for node in tree.descendants() {
        if let Some(tree) = ast::Use::cast(node.clone()).and_then(|item| item.use_tree()) {
            collect_use_leaves(&tree, &[], &mut spelled, &mut unreadable);
        } else if let Some(item) = ast::ExternCrate::cast(node)
            && let Some(target) = item.name_ref()
        {
            let target = target.text().trim_start_matches("r#").to_string();
            let rename = item
                .rename()
                .and_then(|rename| rename.name())
                .map(|name| name.text().trim_start_matches("r#").to_string());
            spelled.push((vec![target], false, rename));
        }
    }
    let leaves = spelled
        .into_iter()
        .map(|(mut path, glob, rename)| {
            if !glob && path.len() > 1 && path.last().is_some_and(|last| last == "self") {
                path.pop();
            }
            let name = if glob {
                None
            } else {
                rename.or_else(|| path.last().cloned())
            };
            ImportLeaf { path, glob, name }
        })
        .collect();
    Imports { leaves, unreadable }
}

/// The name of every module the file declares, at any depth.
fn declared_modules(tree: &SyntaxNode) -> BTreeSet<String> {
    tree.descendants()
        .filter_map(ast::Module::cast)
        .filter_map(|module| module.name())
        .map(|ident| ident.text().trim_start_matches("r#").to_string())
        .collect()
}

/// The names a macro in the file may bind, `None` when it may bind any:
/// `include!` splices unread items, and a macro handed or holding a bare name
/// (`module!(demo)`) may declare it. The name before `::` only reads it.
fn macro_bound_names(tree: &SyntaxNode) -> Option<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    for node in tree.descendants() {
        let is_include = ast::MacroCall::cast(node.clone()).is_some_and(|call| {
            call.path()
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref())
                .is_none_or(|ident| ident.text().trim_start_matches("r#") == "include")
        });
        if is_include {
            return None;
        }
        if !(ast::MacroCall::can_cast(node.kind())
            || ast::MacroRules::can_cast(node.kind())
            || ast::MacroDef::can_cast(node.kind()))
        {
            continue;
        }
        let tokens: Vec<_> = node
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| !token.kind().is_trivia())
            .collect();
        for (at, token) in tokens.iter().enumerate() {
            if token.kind() == SyntaxKind::IDENT
                && !tokens.get(at + 1).is_some_and(|next| {
                    matches!(next.kind(), SyntaxKind::COLON | SyntaxKind::COLON2)
                })
            {
                names.insert(token.text().trim_start_matches("r#").to_string());
            }
        }
    }
    Some(names)
}

/// What a source binds at the first segment of a path.
struct RootFacts {
    imports: Imports,
    modules: BTreeSet<String>,
    /// `None` when a macro may bind any name.
    macro_names: Option<BTreeSet<String>>,
}

impl RootFacts {
    fn of(tree: &SyntaxNode) -> Self {
        Self {
            imports: imports_of(tree),
            modules: declared_modules(tree),
            macro_names: macro_bound_names(tree),
        }
    }

    fn macro_may_bind(&self, name: &str) -> bool {
        self.macro_names
            .as_ref()
            .is_none_or(|names| names.contains(name))
    }
}

/// One test file as this guard reads it, parsed once per index: a file with
/// many tests asks the same questions for each of their calls.
pub(super) struct TestFileReading {
    /// `None` when the file does not parse.
    roots: Option<RootFacts>,
    /// Where each function sits, by name and `fn` line. `None` for one in a
    /// function body, and for two that share a name and a line.
    callers: BTreeMap<(String, usize), Option<CallerContext>>,
}

pub(super) fn test_file_reading(index: &RustIndex, file: &Path) -> Option<Arc<TestFileReading>> {
    let facts = index.files().get(file)?;
    Some(
        index
            .call_identity_memos
            .spelled_caller_files
            .get_or_build(&file.to_path_buf(), || {
                let Some(parse) = parse_clean_source_file(&facts.source) else {
                    return TestFileReading {
                        roots: None,
                        callers: BTreeMap::new(),
                    };
                };
                let tree = parse.tree();
                TestFileReading {
                    roots: Some(RootFacts::of(tree.syntax())),
                    callers: callers_of(file, &facts.source, tree.syntax()),
                }
            }),
    )
}

/// What the first segment of a call's module path names.
enum PathRoot {
    /// The owner's crate, with the module path below its root.
    Owner(Vec<String>),
    /// Something of this workspace whose module path is not read.
    Unplaced,
    /// Another crate, or a name the test file binds itself.
    Foreign,
}

fn path_root(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    caller: Option<&CallerContext>,
    module: &[String],
) -> PathRoot {
    let doctest = index.doctest_source(test);
    let (example, file);
    let roots = if let Some(source) = &doctest {
        example = parse_clean_source_file(source).map(|parse| RootFacts::of(parse.tree().syntax()));
        example.as_ref()
    } else {
        file = test_file_reading(index, &test.file);
        file.as_ref().and_then(|file| file.roots.as_ref())
    };
    let Some(roots) = roots else {
        return PathRoot::Foreign;
    };
    let reader = RootReader {
        index,
        owner,
        test,
        caller,
        is_doctest: doctest.is_some(),
        roots,
    };
    reader.read(module, MAX_ROOT_IMPORTS)
}

struct RootReader<'a> {
    index: &'a RustIndex,
    owner: &'a FunctionSummary,
    test: &'a TestSummary,
    caller: Option<&'a CallerContext>,
    is_doctest: bool,
    roots: &'a RootFacts,
}

impl RootReader<'_> {
    fn read(&self, module: &[String], imports_left: usize) -> PathRoot {
        let Some((first, rest)) = module.split_first() else {
            return PathRoot::Foreign;
        };
        match first.as_str() {
            // `crate` in a doc example or a test target names that crate.
            "crate" if self.is_doctest || under_tests_dir(&self.test.file) => PathRoot::Foreign,
            "crate" => self.anchored(module),
            "self" | "super" => self.relative(module, imports_left),
            _ if self.own_names().contains(first) => {
                let rebound = self.roots.modules.contains(first)
                    || self.roots.macro_may_bind(first)
                    || self
                        .roots
                        .imports
                        .binding(first)
                        .any(|leaf| leaf.path[..] != [first.clone()]);
                if rebound {
                    PathRoot::Foreign
                } else {
                    self.anchored(module)
                }
            }
            _ => self.imported(first, rest, imports_left),
        }
    }

    fn own_names(&self) -> BTreeSet<String> {
        let package = package_key_in(self.index, &self.owner.file);
        let layout = CrateLayout::new(self.index, package.as_deref());
        own_crate_names_of(
            &self.owner.file,
            package.as_deref(),
            layout.class(self.index, &self.owner.file).as_deref(),
            self.test,
            self.index,
        )
    }

    fn anchored(&self, module: &[String]) -> PathRoot {
        anchored_rest(self.index, self.owner, self.test, module)
            .map_or(PathRoot::Unplaced, |rest| PathRoot::Owner(rest.to_vec()))
    }

    /// `self::..` and `super::..`, from the module that holds the test.
    fn relative(&self, module: &[String], imports_left: usize) -> PathRoot {
        let steps = module
            .iter()
            .take_while(|segment| matches!(segment.as_str(), "self" | "super"))
            .count();
        let rest = &module[steps..];
        // In a test target the path stays in the test's own file, where the
        // next segment is a module or an import.
        if self.is_doctest || under_tests_dir(&self.test.file) {
            return if rest.is_empty() {
                PathRoot::Unplaced
            } else {
                self.read(rest, imports_left)
            };
        }
        let Some(caller) = self.caller else {
            return PathRoot::Unplaced;
        };
        let mut path = vec!["crate".to_string()];
        path.extend(caller.module.iter().cloned());
        for segment in &module[..steps] {
            if segment == "super" {
                if path.len() == 1 {
                    return PathRoot::Unplaced;
                }
                path.pop();
            }
        }
        path.extend(rest.iter().cloned());
        self.anchored(&path)
    }

    /// A root that an import or a module of the test's file binds.
    fn imported(&self, first: &str, rest: &[String], imports_left: usize) -> PathRoot {
        if imports_left == 0 {
            return PathRoot::Unplaced;
        }
        let mut read: Option<PathRoot> = None;
        for leaf in self.roots.imports.binding(first) {
            if leaf.path[..] == [first.to_string()] {
                return PathRoot::Foreign;
            }
            let path: Vec<String> = leaf.path.iter().chain(rest).cloned().collect();
            read = Some(match (read, self.read(&path, imports_left - 1)) {
                (_, PathRoot::Foreign) => return PathRoot::Foreign,
                (None, only) => only,
                (Some(PathRoot::Owner(one)), PathRoot::Owner(other)) if one == other => {
                    PathRoot::Owner(one)
                }
                _ => PathRoot::Unplaced,
            });
        }
        if let Some(read) = read {
            return read;
        }
        let local_glob = self.roots.imports.leaves.iter().any(|leaf| {
            leaf.glob
                && leaf.path.first().is_some_and(|root| {
                    matches!(root.as_str(), "crate" | "self" | "super")
                        || self.own_names().contains(root)
                })
        });
        if local_glob || self.roots.modules.contains(first) {
            PathRoot::Unplaced
        } else {
            PathRoot::Foreign
        }
    }
}

/// Integration tests, doctests, and other crates; not `#[cfg(test)]` modules in
/// the owner's package `src/`.
fn spelled_path_strict_external_caller(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    if is_plain_integration_test(index, test) || index.doctest_source(test).is_some() {
        return true;
    }
    if under_tests_dir(&test.file) {
        return true;
    }
    package_key_in(index, &test.file) != package_key_in(index, &owner.file)
}

fn external_caller_reaches(
    index: &RustIndex,
    owner: &FunctionSummary,
    declaration: &DeclarationReading,
) -> bool {
    declaration.visibility.as_deref() == Some("pub")
        && declaration.gates_are_open(false)
        && super::owner_module_chain_is_ungated(index, &owner.file)
}

/// Same-crate caller variant (#19954 review): a `#[cfg(test)]` unit test in
/// a sibling module is not an external caller, but it also cannot see a
/// private inherent fn in that sibling, and a `#[cfg(not(test))]` (or other
/// non-test) impl is not compiled for it. Admit only when the fn's
/// visibility reaches the caller's module and every `cfg` on the fn, its
/// impl and enclosing modules is established for the caller's build
/// (`cfg(test)` for a unit-test caller, non-test otherwise). Unknown
/// callers, visibilities and cfg predicates fail closed.
fn same_crate_caller_reaches(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    caller: Option<&CallerContext>,
    declaration: &DeclarationReading,
) -> bool {
    let (Some(caller), Some(owner_module)) = (caller, module_path_of(owner, true)) else {
        return false;
    };
    let same_crate = {
        let owner_package = package_key_in(index, &owner.file);
        let layout = CrateLayout::new(index, owner_package.as_deref());
        package_key_in(index, &test.file) == owner_package
            && layout.class(index, &test.file).is_some()
            && layout.class(index, &test.file) == layout.class(index, &owner.file)
    };
    visibility_admits(
        declaration.visibility.as_deref(),
        &owner_module,
        &caller.module,
        same_crate,
    ) && declaration.gates_are_open(caller.in_test_build)
        && owner_module_chain_is_available(index, &owner.file, caller.in_test_build)
}

fn visibility_admits(
    visibility: Option<&str>,
    owner_module: &[String],
    caller_module: &[String],
    same_crate: bool,
) -> bool {
    let descendant_or_equal =
        |base: &[String]| caller_module.len() >= base.len() && caller_module[..base.len()] == *base;
    let Some(visibility) = visibility else {
        return descendant_or_equal(owner_module);
    };
    match visibility {
        "pub" => true,
        "pub(crate)" => same_crate,
        "pub(self)" => descendant_or_equal(owner_module),
        "pub(super)" => descendant_or_equal(&owner_module[..owner_module.len().saturating_sub(1)]),
        _ => {
            let Some(path) = visibility
                .strip_prefix("pub(in")
                .and_then(|rest| rest.strip_suffix(')'))
            else {
                return false;
            };
            let mut resolved: Vec<String> = Vec::new();
            for (at, segment) in path.split("::").filter(|s| !s.is_empty()).enumerate() {
                let segment = segment.trim_start_matches("r#");
                match (at, segment) {
                    (0, "crate") => {}
                    (0, "self") => resolved = owner_module.to_vec(),
                    (0, "super") => {
                        resolved = owner_module[..owner_module.len().saturating_sub(1)].to_vec();
                    }
                    (_, "super") => {
                        resolved.pop();
                    }
                    (_, "self") => {}
                    (_, name) => resolved.push(name.to_string()),
                }
            }
            descendant_or_equal(&resolved)
        }
    }
}

/// How each attribute of the owner, its `impl`, its inline modules and its
/// file reads for the build. An owner that is no module-level `impl` item
/// adds an unknown reading.
fn gate_readings(declaration: &ast::Fn, in_test_build: bool) -> Vec<Option<bool>> {
    let mut readings = Vec::new();
    let mut read = |item: &dyn HasAttrs| {
        readings.extend(ast::attrs_including_inner(item).map(|attr| {
            crate::analysis::facts::cfg_predicates::attribute_build_availability(
                &attr.syntax().text().to_string(),
                in_test_build,
            )
        }));
    };
    read(declaration);
    let impl_item = owner_impl(declaration);
    let mut parent = impl_item.as_ref().and_then(|item| item.syntax().parent());
    if let Some(impl_item) = &impl_item {
        read(impl_item);
    }
    let mut placed = false;
    while let Some(node) = parent {
        if let Some(file) = ast::SourceFile::cast(node.clone()) {
            read(&file);
            placed = true;
            break;
        }
        let Some(module) = ast::ItemList::cast(node)
            .and_then(|list| list.syntax().parent())
            .and_then(ast::Module::cast)
        else {
            break;
        };
        read(&module);
        parent = module.syntax().parent();
    }
    if !placed {
        readings.push(None);
    }
    readings
}

fn owner_impl(declaration: &ast::Fn) -> Option<ast::Impl> {
    declaration
        .syntax()
        .parent()
        .filter(|parent| ast::AssocItemList::can_cast(parent.kind()))
        .and_then(|list| list.parent())
        .and_then(ast::Impl::cast)
}

/// Shape A: `impl crate::model::C` in a module that re-exports another `C`,
/// so the module's `C` is not the owner's type.
fn impl_spells_a_path(declaration: &ast::Fn) -> bool {
    owner_impl(declaration)
        .and_then(|item| item.self_ty())
        .is_none_or(|ty| ty.syntax().text().to_string().contains("::"))
}

#[derive(Clone)]
struct CallerContext {
    module: Vec<String>,
    in_test_build: bool,
}

fn caller_context(index: &RustIndex, test: &TestSummary) -> Option<CallerContext> {
    let name = test.name.trim_start_matches("r#").to_string();
    let mut caller = test_file_reading(index, &test.file)?
        .callers
        .get(&(name, test.start_line))?
        .clone()?;
    caller.in_test_build |= test
        .attrs
        .iter()
        .any(|attr| attr.trim().trim_start_matches('#').contains("test"));
    Some(caller)
}

fn callers_of(
    file: &Path,
    source: &str,
    tree: &SyntaxNode,
) -> BTreeMap<(String, usize), Option<CallerContext>> {
    let mut callers = BTreeMap::new();
    let Some(file_module) = super::file_module_segments(file) else {
        return callers;
    };
    let newlines: Vec<usize> = source
        .bytes()
        .enumerate()
        .filter_map(|(at, byte)| (byte == b'\n').then_some(at))
        .collect();
    for function in tree.descendants().filter_map(ast::Fn::cast) {
        let (Some(name), Some(token)) = (function.name(), function.fn_token()) else {
            continue;
        };
        let start = usize::from(token.text_range().start());
        let line = 1 + newlines.partition_point(|newline| *newline < start);
        let name = name.text().trim_start_matches("r#").to_string();
        callers
            .entry((name, line))
            .and_modify(|twice| *twice = None)
            .or_insert_with(|| placed_caller(&file_module, &function));
    }
    callers
}

/// The module that holds the function, and whether an attribute on it or
/// around it builds it only for tests.
fn placed_caller(file_module: &[String], function: &ast::Fn) -> Option<CallerContext> {
    let is_test_gate = |attr: ast::Attr| {
        crate::analysis::facts::cfg_predicates::attribute_is_plain_test_gate(
            &attr.syntax().text().to_string(),
        )
    };
    let mut inline: Vec<String> = Vec::new();
    let mut in_test_build = function.attrs().any(|attr| {
        attr.path()
            .and_then(|path| path.segment())
            .is_some_and(|segment| {
                segment.syntax().text().to_string().trim_start_matches("r#") == "test"
            })
            || is_test_gate(attr)
    });
    for ancestor in function.syntax().ancestors().skip(1) {
        if ast::BlockExpr::can_cast(ancestor.kind()) || ast::Fn::can_cast(ancestor.kind()) {
            return None;
        }
        if let Some(file) = ast::SourceFile::cast(ancestor.clone()) {
            in_test_build |= file.attrs().any(is_test_gate);
        }
        if let Some(module) = ast::Module::cast(ancestor) {
            in_test_build |= module.attrs().any(is_test_gate);
            let name = module.name()?;
            inline.push(name.text().trim_start_matches("r#").to_string());
        }
    }
    inline.reverse();
    let mut module = file_module.to_vec();
    module.extend(inline);
    Some(CallerContext {
        module,
        in_test_build,
    })
}

/// The crate root `file` composes under, or `src/lib.rs` when composition
/// is not established (the reading the chain walk had before #19954 review).
fn owner_crate_root(index: &RustIndex, file: &Path) -> PathBuf {
    crate::analysis::classify::owner_pin::target_root(file, index, &BTreeSet::new())
        .unwrap_or_else(|| PathBuf::from("src/lib.rs"))
}

fn owner_chain_refused(index: &RustIndex, file: &Path) -> bool {
    super::mounted_flat_bin(index, file).is_some()
        || !matches!(
            super::custom_lib_root_reading(index, file),
            super::CustomRootReading::NotBelowRoot
        )
}

/// The chain reading for a same-crate caller: a `cfg` on an out-of-line
/// module declaration that is established for the caller's build (for
/// example `#[cfg(all())]`) does not gate the chain for it, so the answer is
/// keyed by that build. Unknown or known-off predicates still refuse.
fn owner_module_chain_is_available(index: &RustIndex, file: &Path, in_test_build: bool) -> bool {
    *index
        .call_identity_memos
        .owner_module_chains_for_build
        .get_or_build(&(file.to_path_buf(), in_test_build), || {
            if owner_chain_refused(index, file) {
                false
            } else {
                declaration_chain_reaches_file_for_caller(
                    index,
                    file,
                    &owner_crate_root(index, file),
                    in_test_build,
                )
            }
        })
}
