//! What a path in the workspace names, read from the declarations that bind it
//! (#5334).
//!
//! The reader walks from a crate root down its `mod` items and follows `use`
//! items to one declaration that the asking module may see. A module that binds
//! a name explicitly binds it once per namespace, or it does not compile, so one
//! explicit, ungated, visible binding settles the name whatever macros, globs
//! and other files hold. A name without one is read through the module's globs
//! only when nothing else in those modules could make an item: no gated binding,
//! macro call, `extern` block, or attribute or derive macro that is not known.
//! Everything else is unknown.

use crate::analysis::diff::OldSources;
use crate::analysis::facts::cfg_predicates::cfg_attr_cannot_gate_item;
use crate::analysis::rust_index::{RustIndex, find_file_facts};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::ast::{HasAttrs, HasGenericParams, HasName, HasVisibility};
use ra_ap_syntax::{AstNode, SyntaxNode, ast};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Imports and aliases followed for one name.
pub(in crate::analysis::classify) const MAX_STEPS: usize = 12;

/// Item lists read for one call. A name that needs more is unknown.
const MAX_LOOKUPS: usize = 20_000;

/// The two namespaces a path can end in here.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::analysis::classify) enum Namespace {
    Type,
    Function,
}

/// One module of one crate, with the item list that holds its items.
pub(in crate::analysis::classify) struct Module {
    root: PathBuf,
    /// The names from the crate root down.
    segments: Vec<String>,
    file: PathBuf,
    /// The directory its out-of-line child modules load from.
    directory: PathBuf,
    items: SyntaxNode,
    /// Whether it or a module around it is `#[cfg(test)]` or called `tests`.
    test_only: bool,
    parent: Option<Rc<Module>>,
    bindings: OnceCell<Bindings>,
}

/// What the items of a module bind, read once.
struct Bindings {
    named: BTreeMap<String, Vec<Binding>>,
    globs: Vec<Glob>,
    /// A glob that is not in the build, or a `use` this reader does not follow.
    unread_glob: bool,
    unread_items: bool,
}

struct Binding {
    item: ast::Item,
    /// The path an import names.
    import: Option<Vec<String>>,
    /// `None` for both.
    namespace: Option<Namespace>,
    built: bool,
}

struct Glob {
    path: Vec<String>,
    item: ast::Item,
    /// Its place in [`Names::glob_targets`].
    id: usize,
}

impl Module {
    pub(in crate::analysis::classify) fn key(&self) -> ModuleKey {
        (self.root.clone(), self.segments.clone())
    }

    fn holds(&self, other: &Module) -> bool {
        self.root == other.root && other.segments.starts_with(&self.segments)
    }

    /// Whether something but an authored item may put a name in this module: a
    /// macro call (`include!` too), an `extern` block, or an attribute or derive
    /// macro other than the well-known ones, which add no free item.
    fn may_hold_unread_items(&self) -> bool {
        const DERIVES: [&str; 12] = [
            "Clone",
            "Copy",
            "Debug",
            "Default",
            "Deserialize",
            "Eq",
            "Error",
            "Hash",
            "Ord",
            "PartialEq",
            "PartialOrd",
            "Serialize",
        ];
        self.items.children().any(|item| {
            ast::MacroCall::can_cast(item.kind())
                || ast::ExternBlock::can_cast(item.kind())
                || attributes(&item).any(|attr| {
                    let text = spelled(&attr);
                    let derives = text.split("derive(").skip(1).any(|rest| {
                        let names = rest.split(')').next().unwrap_or(rest);
                        names.split(',').any(|name| {
                            let name = name.rsplit("::").next().unwrap_or(name);
                            !name.is_empty() && !DERIVES.contains(&name)
                        })
                    });
                    derives || !is_inert(&attr)
                })
        })
    }
}

/// A declaration, and the module whose names it spells.
#[derive(Clone)]
pub(in crate::analysis::classify) struct Declared {
    pub(in crate::analysis::classify) module: Rc<Module>,
    pub(in crate::analysis::classify) item: ast::Item,
}

impl PartialEq for Declared {
    fn eq(&self, other: &Self) -> bool {
        self.module.root == other.module.root
            && self.module.file == other.module.file
            && self.item.syntax().text_range() == other.item.syntax().text_range()
    }
}

impl Declared {
    /// Whether the header of an `impl` ends in this type's own name. An `impl`
    /// of a renamed type is not read.
    pub(in crate::analysis::classify) fn is_spelled(&self, self_ty: &str) -> bool {
        let last = self_ty.rsplit("::").next().unwrap_or(self_ty);
        declared_name(&self.item).is_some_and(|name| name == plain(last.trim()))
    }
}

#[derive(Clone)]
pub(in crate::analysis::classify) enum Target {
    Module(Rc<Module>),
    Item(Declared),
    /// A path of the standard library, from its crate name down.
    Standard(Vec<String>),
}

pub(in crate::analysis::classify) enum Lookup {
    Found(Target),
    /// Nothing in the module binds the name.
    Absent,
    Unknown,
}

/// The builds of the tests seen so far, by crate root.
#[derive(Default)]
pub(in crate::analysis::classify) struct Builds<'a> {
    by_root: BTreeMap<PathBuf, Rc<Names<'a>>>,
    /// The changed files as they were, for names before the diff.
    old_sources: Option<&'a OldSources>,
    after: Option<Rc<Names<'a>>>,
}

impl<'a> Builds<'a> {
    /// The builds of the code before the diff, with the tests as they are now.
    pub(in crate::analysis::classify) fn before(old_sources: &'a OldSources) -> Self {
        Self {
            by_root: BTreeMap::new(),
            old_sources: Some(old_sources),
            after: None,
        }
    }

    /// The build with the crate root of `names`.
    pub(in crate::analysis::classify) fn like(
        &mut self,
        index: &'a RustIndex,
        names: &Rc<Names<'a>>,
    ) -> Rc<Names<'a>> {
        self.after = Some(Rc::clone(names));
        self.of_root(index, &names.test_root, names.is_test_target)
    }

    /// The build that runs the tests of `test_file`; `None` when its crate is
    /// not established.
    pub(in crate::analysis::classify) fn of_test(
        &mut self,
        index: &'a RustIndex,
        test_file: &Path,
    ) -> Option<Rc<Names<'a>>> {
        let members = &index.member_crates;
        if members.is_plainly_built_test_root(test_file)
            || members.is_declared_test_target_entry(test_file, false)
        {
            return Some(self.of_root(index, test_file, true));
        }
        members.library_root_files()?.into_iter().find_map(|root| {
            test_file.strip_prefix(root.parent()?).ok()?;
            let names = self.of_root(index, &root, false);
            let module = names.module_below(&root, test_file)?;
            Some((!names.binary_mounts(&module)).then_some(names))
        })?
    }

    fn of_root(
        &mut self,
        index: &'a RustIndex,
        root: &Path,
        is_test_target: bool,
    ) -> Rc<Names<'a>> {
        let (old_sources, after) = (self.old_sources, self.after.clone());
        let names = self.by_root.entry(root.to_path_buf()).or_insert_with(|| {
            Rc::new(Names {
                index,
                old_sources,
                after,
                absent: Cell::new(false),
                passed_over: Cell::new(false),
                test_root: root.to_path_buf(),
                is_test_target,
                lookups: Cell::new(0),
                modules: RefCell::default(),
                globs: Cell::new(0),
                glob_targets: RefCell::default(),
                functions: RefCell::default(),
            })
        });
        Rc::clone(names)
    }
}

/// A crate root and the names from it down.
pub(in crate::analysis::classify) type ModuleKey = (PathBuf, Vec<String>);

/// Reads names for one build of tests.
pub(in crate::analysis::classify) struct Names<'a> {
    index: &'a RustIndex,
    old_sources: Option<&'a OldSources>,
    /// The same build after the diff, for names before it.
    after: Option<Rc<Names<'a>>>,
    /// Whether the path that failed last ended at a name that is certainly not
    /// there, or not to be named from there. A path that is found clears it. Only
    /// a path in test code can end so: other code compiled before the diff.
    absent: Cell<bool>,
    /// Whether the search that runs passed over a module it had been in. Who may
    /// see what is there can differ between two ways to it.
    passed_over: Cell<bool>,
    /// The root of the tests' crate, the only one built with `cfg(test)`.
    test_root: PathBuf,
    /// Whether that crate is a test target of its own, not a library.
    is_test_target: bool,
    lookups: Cell<usize>,
    /// The modules read so far, by crate root and path.
    modules: RefCell<BTreeMap<ModuleKey, Option<Rc<Module>>>>,
    /// The globs numbered so far.
    globs: Cell<usize>,
    /// What each glob read so far names. A module holds its parent, so a module
    /// that held these would keep itself alive.
    glob_targets: RefCell<BTreeMap<usize, Target>>,
    /// The functions of each file read so far, by name, with their lines.
    functions: RefCell<BTreeMap<PathBuf, FunctionsByName>>,
}

type FunctionsByName = BTreeMap<String, Vec<(usize, ast::Fn)>>;

impl Names<'_> {
    /// Allow the next call its own [`MAX_LOOKUPS`].
    pub(in crate::analysis::classify) fn restart(&self) {
        self.lookups.set(0);
        self.absent.set(false);
    }

    /// The one function of `file` named `name` whose name is on `lines`.
    pub(in crate::analysis::classify) fn function_at(
        &self,
        file: &Path,
        name: &str,
        lines: std::ops::RangeInclusive<usize>,
    ) -> Option<ast::Fn> {
        let mut read = self.functions.borrow_mut();
        if !read.contains_key(file) {
            let items = self.items_of(file)?;
            let source = items.text().to_string();
            // The functions come in the order of the text, so each line is
            // counted from the one before.
            let (mut line, mut counted) = (1, 0);
            let mut functions = FunctionsByName::new();
            for function in items.descendants().filter_map(ast::Fn::cast) {
                let Some(name) = function.name() else {
                    continue;
                };
                let at = usize::from(name.syntax().text_range().start());
                line += source.get(counted..at)?.matches('\n').count();
                counted = at;
                functions
                    .entry(name.text().to_string())
                    .or_default()
                    .push((line, function));
            }
            read.insert(file.to_path_buf(), functions);
        }
        let mut found = read
            .get(file)?
            .get(name)?
            .iter()
            .filter(|(line, _)| lines.contains(line));
        match (found.next(), found.next()) {
            (Some((_, function)), None) => Some(function.clone()),
            _ => None,
        }
    }

    /// Whether the `main.rs` beside the library declares the test's top module
    /// too: the test may then run in the binary, where names differ.
    fn binary_mounts(&self, module: &Module) -> bool {
        let Some(top) = module.segments.first() else {
            return false;
        };
        let main = self.test_root.with_file_name("main.rs");
        self.has_file(&main)
            && self.items_of(&main).is_none_or(|items| {
                items
                    .descendants()
                    .filter_map(ast::Module::cast)
                    .any(|own| own.name().is_none_or(|name| plain(name.text()) == *top))
            })
    }

    /// The module whose item list is `items`, a node of `file`. `None` unless
    /// every `mod` from a crate root down to it is in the test's build.
    pub(in crate::analysis::classify) fn module_of(
        &self,
        file: &Path,
        items: &SyntaxNode,
    ) -> Option<Rc<Module>> {
        let mut inline: Vec<String> = items
            .ancestors()
            .filter_map(ast::Module::cast)
            .map(|module| Some(plain(module.name()?.text())))
            .collect::<Option<_>>()?;
        inline.reverse();
        let mut module = self.file_module(file)?;
        for name in inline {
            module = self.child(&module, &name)?;
        }
        // An item list inside a block is no module's.
        (module.file == file && module.items.text_range() == items.text_range()).then_some(module)
    }

    fn file_module(&self, file: &Path) -> Option<Rc<Module>> {
        let mut roots = vec![self.test_root.clone()];
        if file != self.test_root {
            roots.extend(self.index.member_crates.library_root_files()?);
        }
        roots
            .into_iter()
            .find_map(|root| self.module_below(&root, file))
    }

    /// The module `file` is in the crate at `root`.
    fn module_below(&self, root: &Path, file: &Path) -> Option<Rc<Module>> {
        let mut module = self.root_module(root)?;
        if file == root {
            return Some(module);
        }
        let below = file.strip_prefix(root.parent()?).ok()?.with_extension("");
        let mut segments: Vec<&str> = below
            .components()
            .map(|part| part.as_os_str().to_str())
            .collect::<Option<_>>()?;
        if segments.last() == Some(&"mod") {
            segments.pop();
        }
        for segment in segments {
            module = self.child(&module, segment)?;
        }
        (module.file == file).then_some(module)
    }

    fn remembered(
        &self,
        root: &Path,
        segments: Vec<String>,
        read: impl FnOnce(&[String]) -> Option<Rc<Module>>,
    ) -> Option<Rc<Module>> {
        let key = (root.to_path_buf(), segments);
        if let Some(known) = self.modules.borrow().get(&key) {
            return known.clone();
        }
        let module = read(&key.1);
        self.modules.borrow_mut().insert(key, module.clone());
        module
    }

    fn root_module(&self, root: &Path) -> Option<Rc<Module>> {
        self.remembered(root, Vec::new(), |_| self.read_root(root))
    }

    /// The module an ungated `mod name;` or `mod name { .. }` of `parent`
    /// declares.
    fn child(&self, parent: &Rc<Module>, name: &str) -> Option<Rc<Module>> {
        let mut segments = parent.segments.clone();
        segments.push(name.to_string());
        self.remembered(&parent.root, segments, |segments| {
            self.read_child(parent, name, segments)
        })
    }

    fn read_root(&self, root: &Path) -> Option<Rc<Module>> {
        // Edition 2015 reads an import from the crate root.
        let edition = self.index.member_crates.foreign_dependency_names(root);
        let items = self.items_of(root)?;
        (edition.extern_prelude_paths && self.attributes_admit(&items, root)).then(|| {
            Rc::new(Module {
                root: root.to_path_buf(),
                segments: Vec::new(),
                file: root.to_path_buf(),
                directory: root.parent().map(Path::to_path_buf).unwrap_or_default(),
                items,
                test_only: false,
                parent: None,
                bindings: OnceCell::new(),
            })
        })
    }

    fn has_file(&self, file: &Path) -> bool {
        match self.old_sources.and_then(|old| old.get(file)) {
            Some(source) => source.is_some(),
            None => self.index.files().get(file).is_some(),
        }
    }

    /// The module of this build with the root and the names of `module`.
    pub(in crate::analysis::classify) fn module_like(&self, module: &Module) -> Option<Rc<Module>> {
        let mut found = self.root_module(&module.root)?;
        for name in &module.segments {
            found = self.child(&found, name)?;
        }
        Some(found)
    }

    /// Whether `module` holds only test code. The rest compiled before the diff.
    pub(in crate::analysis::classify) fn is_test_code(&self, module: &Module) -> bool {
        module.test_only || self.is_test_target && module.root == self.test_root
    }

    /// Whether the last path was not found because a name on it is not there, or
    /// is private. Code that names it does not compile. `false` when the path
    /// stopped at something this reader does not follow.
    pub(in crate::analysis::classify) fn found_nothing(&self) -> bool {
        self.absent.get()
    }

    fn items_of(&self, file: &Path) -> Option<SyntaxNode> {
        if let Some(source) = self.old_sources.and_then(|old| old.get(file)) {
            let parse = parse_clean_source_file(source.as_ref()?)?;
            return Some(parse.tree().syntax().clone());
        }
        if find_file_facts(self.index, file)?.used_lexical_fallback {
            return None;
        }
        let tree = self.index.source_syntax.get(self.index, file)?.tree()?;
        Some(tree.syntax().clone())
    }

    fn read_child(
        &self,
        parent: &Rc<Module>,
        name: &str,
        segments: &[String],
    ) -> Option<Rc<Module>> {
        // The unit tests of the diff run against its old code as they are now.
        if let Some(after) = &self.after {
            let twin = after
                .module_like(parent)
                .and_then(|parent| after.child(&parent, name))
                .filter(|twin| twin.test_only);
            if let Some(twin) = twin {
                return Some(Rc::new(Module {
                    root: twin.root.clone(),
                    segments: segments.to_vec(),
                    file: twin.file.clone(),
                    directory: twin.directory.clone(),
                    items: twin.items.clone(),
                    test_only: true,
                    parent: Some(Rc::clone(parent)),
                    bindings: OnceCell::new(),
                }));
            }
        }
        let mut declared = parent
            .items
            .children()
            .filter_map(ast::Module::cast)
            .filter(|module| module.name().is_some_and(|own| plain(own.text()) == name))
            .filter(|module| self.is_built(module, &parent.root));
        let (Some(declaration), None) = (declared.next(), declared.next()) else {
            return None;
        };
        let directory = parent.directory.join(name);
        let (file, items) = match declaration.item_list() {
            Some(list) => (parent.file.clone(), list.syntax().clone()),
            None => {
                let files = [directory.with_extension("rs"), directory.join("mod.rs")];
                let mut present = files.into_iter().filter(|file| self.has_file(file));
                let (Some(file), None) = (present.next(), present.next()) else {
                    return None;
                };
                let items = self.items_of(&file)?;
                (file, items)
            }
        };
        let is_gated =
            |node: &SyntaxNode| attributes(node).any(|attr| spelled(&attr) == "cfg(test)");
        let test_only = parent.test_only
            || name == "tests"
            || is_gated(declaration.syntax())
            || is_gated(&items);
        self.attributes_admit(&items, &parent.root).then(|| {
            Rc::new(Module {
                root: parent.root.clone(),
                segments: segments.to_vec(),
                file,
                directory,
                items,
                test_only,
                parent: Some(Rc::clone(parent)),
                bindings: OnceCell::new(),
            })
        })
    }

    /// Whether `item` is in the build of the crate at `root` as it is written:
    /// no attribute may leave it out or rewrite it.
    pub(in crate::analysis::classify) fn is_built(
        &self,
        item: &impl HasAttrs,
        root: &Path,
    ) -> bool {
        self.attributes_admit(item.syntax(), root)
    }

    pub(in crate::analysis::classify) fn is_built_in(
        &self,
        item: &impl HasAttrs,
        module: &Module,
    ) -> bool {
        self.is_built(item, &module.root)
    }

    fn attributes_admit(&self, node: &SyntaxNode, root: &Path) -> bool {
        attributes(node).all(|attr| {
            let text = spelled(&attr);
            if text == "cfg(test)" {
                root == self.test_root
            } else {
                !text.starts_with("cfg(") && is_inert(&attr)
            }
        })
    }

    /// What the path `segments` names in `module`.
    pub(in crate::analysis::classify) fn path(
        &self,
        module: &Rc<Module>,
        segments: &[String],
        namespace: Namespace,
    ) -> Option<Target> {
        self.path_in(module, segments, namespace, Spelled::Path, MAX_STEPS)
    }

    fn path_in(
        &self,
        module: &Rc<Module>,
        segments: &[String],
        namespace: Namespace,
        spelled: Spelled,
        steps: usize,
    ) -> Option<Target> {
        self.absent.set(false);
        let steps = steps.checked_sub(1)?;
        let through_globs = spelled != Spelled::Glob;
        let (first, mut rest) = segments.split_first()?;
        let mut target = match first.as_str() {
            "crate" => {
                let mut root = Rc::clone(module);
                while let Some(parent) = &root.parent {
                    root = Rc::clone(parent);
                }
                Target::Module(root)
            }
            "self" => Target::Module(Rc::clone(module)),
            "super" => {
                let mut up = Rc::clone(module.parent.as_ref()?);
                while let Some(("super", after)) = rest
                    .split_first()
                    .map(|(next, after)| (next.as_str(), after))
                {
                    up = Rc::clone(up.parent.as_ref()?);
                    rest = after;
                }
                Target::Module(up)
            }
            // `use ::name::..;`
            "::" => {
                let (name, after) = rest.split_first()?;
                rest = after;
                self.crate_named(module, name)?
            }
            name => {
                let own = if rest.is_empty() {
                    namespace
                } else {
                    Namespace::Type
                };
                let meant = self.lookup(module, name, own, through_globs, steps);
                let absent = matches!(meant, Lookup::Absent);
                match meant {
                    Lookup::Found(target) => target,
                    // In an import, a crate and a binding this reader cannot
                    // see are an ambiguity error; in any other path the
                    // binding would win.
                    Lookup::Unknown if spelled == Spelled::Path || self.binds(module, name) => {
                        self.absent
                            .set(self.absent.get() && self.is_test_code(module));
                        return None;
                    }
                    Lookup::Unknown | Lookup::Absent => {
                        // `use name::*;` is the only crate named alone.
                        if rest.is_empty() && spelled != Spelled::Glob {
                            self.absent.set(absent && self.is_test_code(module));
                            return None;
                        }
                        // It may be a crate outside the workspace.
                        self.absent.set(false);
                        self.crate_named(module, name)?
                    }
                }
            }
        };
        self.absent.set(false);
        while let Some((name, after)) = rest.split_first() {
            let own = if after.is_empty() {
                namespace
            } else {
                Namespace::Type
            };
            target = match target {
                Target::Module(inner) => {
                    let viewers = &[module.as_ref()];
                    match self.seen(&inner, name, own, viewers, through_globs, steps) {
                        Lookup::Found(target) => {
                            self.absent.set(false);
                            target
                        }
                        Lookup::Absent => {
                            self.absent.set(self.is_test_code(module));
                            return None;
                        }
                        Lookup::Unknown => {
                            self.absent
                                .set(self.absent.get() && self.is_test_code(module));
                            return None;
                        }
                    }
                }
                Target::Standard(mut path) => {
                    path.push(name.clone());
                    Target::Standard(path)
                }
                Target::Item(_) => return None,
            };
            rest = after;
        }
        Some(target)
    }

    /// The crate `name` in the extern prelude of `module`'s crate.
    fn crate_named(&self, module: &Module, name: &str) -> Option<Target> {
        // `extern crate other as name;` at the root names it in every module.
        let mut root = module;
        while let Some(parent) = &root.parent {
            root = parent;
        }
        if root
            .items
            .children()
            .filter_map(ast::ExternCrate::cast)
            .any(|item| {
                item.rename()
                    .and_then(|rename| rename.name())
                    .is_some_and(|own| plain(own.text()) == name)
            })
        {
            return None;
        }
        let members = &self.index.member_crates;
        if matches!(name, "std" | "core" | "alloc") {
            let declared = &members.foreign_dependency_names(&module.root).declared;
            return (!declared.contains(name)).then(|| Target::Standard(vec![name.to_string()]));
        }
        let in_test_target = module.root == self.test_root && self.is_test_target;
        let mut named = members.library_root_files()?.into_iter().filter(|root| {
            if in_test_target {
                members
                    .import_names(&self.test_root, root)
                    .iter()
                    .any(|own| own == name)
            } else {
                members
                    .library_dependency_name(&module.root, root)
                    .is_some_and(|own| own == name)
            }
        });
        let (Some(root), None) = (named.next(), named.next()) else {
            return None;
        };
        // Another crate links the library without `cfg(test)`.
        if root == self.test_root {
            return None;
        }
        self.root_module(&root).map(Target::Module)
    }

    /// What `name` means among the items of `module`, in that module.
    pub(in crate::analysis::classify) fn lookup(
        &self,
        module: &Rc<Module>,
        name: &str,
        namespace: Namespace,
        through_globs: bool,
        steps: usize,
    ) -> Lookup {
        self.seen(
            module,
            name,
            namespace,
            &[module.as_ref()],
            through_globs,
            steps,
        )
    }

    /// What `name` means among the items of `module`, for a path that each of
    /// `viewers` must be allowed to follow.
    fn seen(
        &self,
        module: &Rc<Module>,
        name: &str,
        namespace: Namespace,
        viewers: &[&Module],
        through_globs: bool,
        steps: usize,
    ) -> Lookup {
        let mut visited = Vec::new();
        let around = self.passed_over.replace(false);
        let meant = self.search(
            module,
            &Wanted {
                name,
                namespace,
                through_globs,
                steps,
            },
            viewers,
            true,
            &mut visited,
        );
        self.passed_over.set(around);
        meant
    }

    /// `open` while every glob on the way re-exports to all of `viewers`.
    fn search(
        &self,
        module: &Rc<Module>,
        wanted: &Wanted,
        viewers: &[&Module],
        open: bool,
        visited: &mut Vec<(Rc<Module>, bool)>,
    ) -> Lookup {
        let Wanted {
            name, namespace, ..
        } = *wanted;
        let Some(steps) = wanted.steps.checked_sub(1) else {
            return Lookup::Unknown;
        };
        self.lookups.set(self.lookups.get() + 1);
        if self.lookups.get() > MAX_LOOKUPS {
            return Lookup::Unknown;
        }
        let visible = |item: &ast::Item| {
            ast::AnyHasVisibility::cast(item.syntax().clone()).is_some_and(|item| {
                viewers
                    .iter()
                    .all(|viewer| visible_from(&item, module, viewer))
            })
        };
        let bindings = self.bindings(module);
        let mut items = Vec::new();
        let mut imports = Vec::new();
        let mut gated = bindings.unread_glob;
        for binding in bindings.named.get(name).into_iter().flatten() {
            if binding.namespace.is_some_and(|own| own != namespace) {
                continue;
            }
            match &binding.import {
                _ if !binding.built => gated = true,
                Some(path) => imports.push((path, &binding.item)),
                None => items.push(&binding.item),
            }
        }
        let found = match (items.as_slice(), imports.as_slice()) {
            // An import of the same name can only be of the other namespace.
            ([item], _) if visible(item) => match item {
                ast::Item::Module(_) => self.child(module, name).map(Target::Module),
                ast::Item::ExternCrate(item) if item.rename().is_none() => {
                    self.crate_named(module, name)
                }
                ast::Item::ExternCrate(_) => None,
                item => Some(Target::Item(Declared {
                    module: Rc::clone(module),
                    item: (*item).clone(),
                })),
            },
            ([], [(path, item)]) if visible(item) => {
                self.path_in(module, path, namespace, Spelled::Import, steps)
            }
            ([], []) => {
                let unread_globs = !wanted.through_globs && !bindings.globs.is_empty();
                if gated || unread_globs || bindings.unread_items {
                    return Lookup::Unknown;
                }
                visited.push((Rc::clone(module), open));
                return self.search_globs(module, &bindings.globs, wanted, viewers, open, visited);
            }
            ([item], _) | ([], [(_, item)]) => {
                // An import may be of the other namespace only.
                let is_this = match imports.as_slice() {
                    [(path, _)] if items.is_empty() => self
                        .path_in(module, path, namespace, Spelled::Import, steps)
                        .is_some(),
                    _ => true,
                };
                self.absent
                    .set(is_private(item.syntax()) && is_this && !gated);
                None
            }
            _ => None,
        };
        found.map_or(Lookup::Unknown, Lookup::Found)
    }

    fn bindings<'m>(&self, module: &'m Module) -> &'m Bindings {
        module.bindings.get_or_init(|| {
            let mut read = Bindings {
                named: BTreeMap::new(),
                globs: Vec::new(),
                unread_glob: false,
                unread_items: module.may_hold_unread_items(),
            };
            for item in module.items.children().filter_map(ast::Item::cast) {
                let built = self.is_built(&item, &module.root);
                let ast::Item::Use(import) = &item else {
                    if let Some(name) = declared_name(&item) {
                        read.named.entry(name).or_default().push(Binding {
                            namespace: namespace_of(&item),
                            item,
                            import: None,
                            built,
                        });
                    }
                    continue;
                };
                let Some(leaves) = leaves(import) else {
                    read.unread_glob = true;
                    continue;
                };
                for leaf in leaves {
                    match leaf.name {
                        Some(name) => read.named.entry(name).or_default().push(Binding {
                            item: item.clone(),
                            import: Some(leaf.path),
                            namespace: leaf.module_only.then_some(Namespace::Type),
                            built,
                        }),
                        None if built => {
                            self.globs.set(self.globs.get() + 1);
                            read.globs.push(Glob {
                                path: leaf.path,
                                item: item.clone(),
                                id: self.globs.get(),
                            });
                        }
                        // An unbuilt glob may bind anything.
                        None => read.unread_glob = true,
                    }
                }
            }
            read
        })
    }

    /// Whether an item or import of `module`, gated or not, binds `name`.
    fn binds(&self, module: &Module, name: &str) -> bool {
        self.bindings(module).named.contains_key(name)
    }

    /// Two globs that give one name different meanings do not compile, so the
    /// first that settles the name does; a module reached twice adds nothing.
    fn search_globs(
        &self,
        module: &Rc<Module>,
        globs: &[Glob],
        wanted: &Wanted,
        viewers: &[&Module],
        open: bool,
        visited: &mut Vec<(Rc<Module>, bool)>,
    ) -> Lookup {
        let mut unknown = false;
        // Whether each glob that gave no answer is certain not to give the name.
        let mut certain = true;
        for glob in globs {
            self.absent.set(false);
            // Reading the path may come back to this glob, so nothing holds the
            // map while it runs; an answer cut short by `steps` is not kept.
            let known = self.glob_targets.borrow().get(&glob.id).cloned();
            let target = known.or_else(|| {
                let target = self.path_in(
                    module,
                    &glob.path,
                    Namespace::Type,
                    Spelled::Glob,
                    wanted.steps,
                )?;
                let mut targets = self.glob_targets.borrow_mut();
                Some(targets.entry(glob.id).or_insert(target).clone())
            });
            let inner = match target {
                Some(Target::Module(inner)) => inner,
                Some(Target::Standard(path)) if path.iter().any(|part| part == "prelude") => {
                    continue;
                }
                _ => {
                    unknown = true;
                    certain &= self.absent.get();
                    continue;
                }
            };
            self.absent.set(false);
            let reexported =
                ast::AnyHasVisibility::cast(glob.item.syntax().clone()).is_some_and(|item| {
                    viewers
                        .iter()
                        .all(|viewer| visible_from(&item, module, viewer))
                });
            // A visit behind a private glob found nothing for a public one.
            let open = open && reexported;
            if visited
                .iter()
                .any(|(earlier, was_open)| Rc::ptr_eq(earlier, &inner) && (*was_open || !open))
            {
                self.passed_over.set(true);
                continue;
            }
            let through: Vec<&Module> = viewers.iter().copied().chain([module.as_ref()]).collect();
            match self.search(&inner, wanted, &through, open, visited) {
                Lookup::Found(target) if reexported => return Lookup::Found(target),
                Lookup::Absent => {}
                Lookup::Found(_) => {
                    unknown = true;
                    certain &= is_private(glob.item.syntax());
                }
                Lookup::Unknown => {
                    unknown = true;
                    certain &= self.absent.get();
                }
            }
        }
        if unknown {
            self.absent.set(certain && !self.passed_over.get());
            Lookup::Unknown
        } else {
            Lookup::Absent
        }
    }

    /// Whether `item` implements the standard trait `path`, below `std` or `core`.
    pub(in crate::analysis::classify) fn is_standard(
        &self,
        item: &ast::Impl,
        module: &Rc<Module>,
        path: &[&str],
    ) -> bool {
        let named = item
            .trait_()
            .and_then(|ty| type_path(&ty))
            .and_then(|spelled| self.path(module, &spelled, Namespace::Type));
        matches!(named, Some(Target::Standard(named))
            if matches!(named.first().map(String::as_str), Some("std" | "core"))
                && named.iter().skip(1).eq(path.iter().copied()))
    }

    /// The type the path `segments` names in `module`, through plain aliases.
    pub(in crate::analysis::classify) fn type_named(
        &self,
        module: &Rc<Module>,
        segments: &[String],
    ) -> Option<Declared> {
        let mut module = Rc::clone(module);
        let mut segments = segments.to_vec();
        for _ in 0..MAX_STEPS {
            let Target::Item(declared) = self.path(&module, &segments, Namespace::Type)? else {
                return None;
            };
            match &declared.item {
                ast::Item::Struct(_) | ast::Item::Enum(_) | ast::Item::Union(_) => {
                    return Some(declared);
                }
                ast::Item::TypeAlias(alias) if alias.generic_param_list().is_none() => {
                    segments = type_path(&alias.ty()?)?;
                    module = Rc::clone(&declared.module);
                }
                _ => return None,
            }
        }
        None
    }
}

/// How a path is spelled: outside an import, in one, or before its `::*`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Spelled {
    Path,
    Import,
    Glob,
}

/// The name one search looks for.
struct Wanted<'n> {
    name: &'n str,
    namespace: Namespace,
    /// Whether globs are followed. The path before a glob's own `::*` is not
    /// read through other globs.
    through_globs: bool,
    steps: usize,
}

/// The attributes of an item, those inside its body too.
fn attributes(node: &SyntaxNode) -> impl Iterator<Item = ast::Attr> {
    let inner = ast::Impl::cast(node.clone())
        .and_then(|item| item.assoc_item_list())
        .map(|list| list.syntax().clone())
        .or_else(|| {
            let body = ast::Fn::cast(node.clone())?.body()?;
            Some(body.stmt_list()?.syntax().clone())
        });
    node.children()
        .chain(inner.into_iter().flat_map(|list| list.children()))
        .filter_map(ast::Attr::cast)
}

/// The attribute without its brackets, blanks and comments.
pub(in crate::analysis::classify) fn spelled(attr: &ast::Attr) -> String {
    let text: String = attr
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .map(|token| token.text().to_string())
        .collect();
    let text = text.trim_start_matches(['#', '!']);
    text.strip_prefix('[')
        .and_then(|text| text.strip_suffix(']'))
        .unwrap_or(text)
        .to_string()
}

/// Whether the attribute leaves its item as written. A plain `cfg` is inert
/// here: the caller decides whether it holds.
pub(in crate::analysis::classify) fn is_inert(attr: &ast::Attr) -> bool {
    let holder = attr.syntax().parent();
    // No attribute macro may sit on a variant or a field.
    if holder.as_ref().is_some_and(|node| {
        ast::Variant::can_cast(node.kind())
            || ast::RecordField::can_cast(node.kind())
            || ast::TupleField::can_cast(node.kind())
    }) {
        return true;
    }
    // On a type, a helper belongs to its derive; elsewhere the name is an
    // attribute macro's.
    let derives: String = holder
        .filter(|node| ast::Adt::can_cast(node.kind()))
        .map(|node| {
            attributes(&node)
                .map(|attr| spelled(&attr))
                .filter(|text| text.contains("derive("))
                .collect()
        })
        .unwrap_or_default();
    let text = attr.syntax().text().to_string();
    super::super::attributes_inert(&text)
        || cfg_attr_cannot_gate_item(&text)
        || attr.meta().is_some_and(|meta| match meta {
            ast::Meta::CfgAttrMeta(gated) => gated.metas().all(|meta| adds_inert(&meta, &derives)),
            meta => is_derive_helper(&meta, &derives),
        })
}

/// Whether `meta`, added by a `cfg_attr`, leaves the item as written. A derive
/// only adds items beside it, so any derive does; what those items are is not
/// read.
fn adds_inert(meta: &ast::Meta, derives: &str) -> bool {
    match meta {
        ast::Meta::CfgAttrMeta(gated) => gated.metas().all(|meta| adds_inert(&meta, derives)),
        meta => {
            names_attribute(meta, &["derive"])
                || is_derive_helper(meta, derives)
                || cfg_attr_cannot_gate_item(&format!("#[cfg_attr(test, {})]", meta.syntax()))
        }
    }
}

/// Helpers of the serde and thiserror derives, on a type with that derive.
fn is_derive_helper(meta: &ast::Meta, derives: &str) -> bool {
    (names_attribute(meta, &["serde"])
        && (derives.contains("Serialize") || derives.contains("Deserialize")))
        || (names_attribute(meta, &["error"]) && derives.contains("Error"))
}

fn names_attribute(meta: &ast::Meta, names: &[&str]) -> bool {
    let path = match meta {
        ast::Meta::TokenTreeMeta(meta) => meta.path(),
        ast::Meta::PathMeta(meta) => meta.path(),
        _ => None,
    };
    path.is_some_and(|path| names.contains(&path.syntax().text().to_string().as_str()))
}

/// `pub`, or `pub(crate)` for another module of the same crate.
pub(in crate::analysis::classify) fn visible_outside(
    item: &impl HasVisibility,
    same_crate: bool,
) -> bool {
    item.visibility().is_some_and(|visibility| {
        let text: String = visibility
            .syntax()
            .text()
            .to_string()
            .split_whitespace()
            .collect();
        text == "pub" || (same_crate && text == "pub(crate)")
    })
}

/// Whether `item` of `module` can be named from `from`.
pub(in crate::analysis::classify) fn visible_from(
    item: &impl HasVisibility,
    module: &Module,
    from: &Module,
) -> bool {
    module.holds(from) || visible_outside(item, module.root == from.root)
}

/// Whether an item that [`visible_from`] refuses is certainly not visible:
/// `pub(in path)` and `pub(super)` are not followed.
fn is_private(item: &SyntaxNode) -> bool {
    ast::AnyHasVisibility::cast(item.clone())
        .and_then(|item| item.visibility())
        .is_none_or(|visibility| visibility.syntax().text() == "pub(crate)")
}

/// `r#name` and `name` are one name.
pub(in crate::analysis::classify) fn plain(name: impl AsRef<str>) -> String {
    name.as_ref().trim_start_matches("r#").to_string()
}

fn declared_name(item: &ast::Item) -> Option<String> {
    let name = match item {
        // A macro's name is in a namespace of its own.
        ast::Item::MacroRules(_) | ast::Item::MacroDef(_) | ast::Item::MacroCall(_) => return None,
        ast::Item::ExternCrate(item) => match item.rename() {
            Some(rename) => rename.name()?.text().to_string(),
            None => item.name_ref()?.text().to_string(),
        },
        item => ast::AnyHasName::cast(item.syntax().clone())?
            .name()?
            .text()
            .to_string(),
    };
    Some(plain(name))
}

/// The namespace an item binds its name in; `None` for one that binds both or
/// is not read.
fn namespace_of(item: &ast::Item) -> Option<Namespace> {
    match item {
        ast::Item::Enum(_)
        | ast::Item::Union(_)
        | ast::Item::TypeAlias(_)
        | ast::Item::Trait(_)
        | ast::Item::Module(_)
        | ast::Item::ExternCrate(_) => Some(Namespace::Type),
        ast::Item::Fn(_) | ast::Item::Const(_) | ast::Item::Static(_) => Some(Namespace::Function),
        ast::Item::Struct(item) => match item.kind() {
            ast::StructKind::Record(_) => Some(Namespace::Type),
            _ => None,
        },
        _ => None,
    }
}

/// One name a `use` binds, or a glob.
struct Leaf {
    path: Vec<String>,
    /// `None` for `*`.
    name: Option<String>,
    /// `name::{self}` binds the module alone.
    module_only: bool,
}

/// What `import` binds; `None` for a form this reader does not follow.
fn leaves(import: &ast::Use) -> Option<Vec<Leaf>> {
    fn visit(tree: &ast::UseTree, prefix: &[String], found: &mut Vec<Leaf>) -> Option<()> {
        let mut path = prefix.to_vec();
        if let Some(own) = tree.path() {
            let mut first = own.clone();
            while let Some(before) = first.qualifier() {
                first = before;
            }
            let global = first
                .segment()
                .is_some_and(|segment| segment.coloncolon_token().is_some());
            if global {
                path.push("::".to_string());
            }
            path.extend(plain_segments(&own)?);
        }
        if let Some(list) = tree.use_tree_list() {
            return list
                .use_trees()
                .try_for_each(|tree| visit(&tree, &path, found));
        }
        if tree.star_token().is_some() {
            found.push(Leaf {
                path,
                name: None,
                module_only: false,
            });
            return Some(());
        }
        // `{self}` names the module before it.
        let module_only = path.len() > 1 && path.last().is_some_and(|last| last == "self");
        if module_only {
            path.pop();
        }
        let name = match tree.rename() {
            Some(rename) if rename.underscore_token().is_some() => return Some(()),
            Some(rename) => plain(rename.name()?.text()),
            None => path.last()?.clone(),
        };
        found.push(Leaf {
            path,
            name: Some(name),
            module_only,
        });
        Some(())
    }
    let mut found = Vec::new();
    visit(&import.use_tree()?, &[], &mut found)?;
    Some(found)
}

/// The plain names of a path without generic arguments. `::name` is refused.
pub(in crate::analysis::classify) fn segments(path: &ast::Path) -> Option<Vec<String>> {
    let global = path
        .syntax()
        .descendants()
        .filter_map(ast::PathSegment::cast)
        .any(|segment| segment.coloncolon_token().is_some());
    (!global).then(|| plain_segments(path))?
}

fn plain_segments(path: &ast::Path) -> Option<Vec<String>> {
    let mut names = match path.qualifier() {
        Some(qualifier) => plain_segments(&qualifier)?,
        None => Vec::new(),
    };
    let segment = path.segment()?;
    if segment.syntax().children().count() != 1 {
        return None;
    }
    names.push(plain(segment.name_ref()?.text()));
    Some(names)
}

/// The path of a type spelled without generic arguments.
pub(in crate::analysis::classify) fn type_path(ty: &ast::Type) -> Option<Vec<String>> {
    match ty {
        ast::Type::PathType(path) => segments(&path.path()?),
        _ => None,
    }
}

/// The item list that holds `item` when it is a module's or a file's.
pub(in crate::analysis::classify) fn item_list(item: &SyntaxNode) -> Option<SyntaxNode> {
    item.parent().filter(|parent| {
        ast::SourceFile::can_cast(parent.kind()) || ast::ItemList::can_cast(parent.kind())
    })
}

/// Whether a block of `function` may bind `name`: a pattern, an item, an import, or a call
/// of a macro that is not a well-known one.
pub(in crate::analysis::classify) fn block_may_bind(function: &ast::Fn, name: &str) -> bool {
    const KNOWN: [&str; 14] = [
        "assert",
        "assert_eq",
        "assert_ne",
        "debug_assert",
        "debug_assert_eq",
        "debug_assert_ne",
        "dbg",
        "eprintln",
        "format",
        "matches",
        "panic",
        "print",
        "println",
        "vec",
    ];
    let Some(body) = function.body() else {
        return true;
    };
    body.syntax().descendants().any(|node| {
        if let Some(import) = ast::Use::cast(node.clone()) {
            return leaves(&import).is_none_or(|leaves| {
                leaves
                    .iter()
                    .any(|leaf| leaf.name.as_deref().is_none_or(|own| own == name))
            });
        }
        if let Some(call) = ast::MacroCall::cast(node.clone()) {
            return call
                .path()
                .is_none_or(|path| !KNOWN.contains(&path.syntax().text().to_string().as_str()));
        }
        // `let parse = |..| ..;` is called before a function of that name.
        if let Some(pattern) = ast::IdentPat::cast(node.clone()) {
            return pattern.name().is_none_or(|own| plain(own.text()) == name);
        }
        ast::Item::cast(node).is_some_and(|item| declared_name(&item).as_deref() == Some(name))
    })
}
