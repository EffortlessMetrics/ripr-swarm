//! Whether the code before the diff builds and compares a receiver the way the
//! code after it does (#20375, RIPR-SPEC-0158).
//!
//! The receiver readers know the new code only. This one puts the owner's file
//! back to its old text and sets the two syntax trees against each other. It
//! compares declarations rather than changed lines: a diff that adds an item
//! below the owner marks the owner's own closing brace as added, and a deleted
//! declaration has no line in the new file at all.
//!
//! What counts is the value the receiver stores, the boundary, and that the call
//! runs the owner, and every constant and re-export the test names. What else an
//! expected value depends on (a function the test calls, a constant behind a name
//! that did not change) is not looked at, here as for any other owner (#20854).

use super::RustIndex;
use super::record::attribute_keeps_fields;
use crate::analysis::diff::{ChangedFile, reconstruct_old_source};
use crate::analysis::facts::cfg_predicates::{
    attribute_is_plain_test_gate, attribute_requires_test,
};
use crate::analysis::facts::{FunctionContainer, FunctionSummary};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode, SyntaxToken,
    ast::{self, HasGenericParams, HasModuleItem, HasName, HasVisibility},
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

type Names = BTreeSet<String>;

/// The files a diff changes, for a constructor whose old text is not read.
#[derive(Clone, Debug, Default)]
pub(in crate::analysis) struct ChangedRustFiles {
    paths: BTreeSet<PathBuf>,
    /// The functions a removed line declares. An untouched file may stand in for
    /// the one the old code had such a function in.
    removed_functions: Names,
    /// A file may have left the build: a `mod name;` line or a `#[path]` went or
    /// changed, or a new gate, path or comment may sit on one. The text of a
    /// deleted file is not part of the diff read here.
    module_unmounted: bool,
    /// Every changed file. One that loses a line may hold a part of an old type.
    changed: Vec<ChangedFile>,
    /// The methods taking `self` by value that a removed line declares.
    removed_by_value: BTreeSet<(PathBuf, String)>,
}

impl ChangedRustFiles {
    pub(in crate::analysis) fn from_changed_files(files: &[ChangedFile]) -> Self {
        let declared = |text: &str| {
            let mut words = text
                .split(|ch: char| !ch.is_alphanumeric() && ch != '_')
                .skip_while(|word| *word != "fn")
                .skip(1)
                .skip_while(|word| word.is_empty() || *word == "r");
            words.next().map(str::to_string)
        };
        let unmounts = |text: &str| {
            let text = text.split("//").next().unwrap_or_default().trim();
            text.starts_with("#[path")
                || text.ends_with(';')
                    && text
                        .rsplit_once(' ')
                        .is_some_and(|(head, _)| head.split([' ', ']']).next_back() == Some("mod"))
        };
        let gates = |text: &str| {
            let text = text.trim();
            text.starts_with("#[path")
                || text.starts_with("#[cfg") && !attribute_is_plain_test_gate(text)
                || text.starts_with("#![cfg")
                || text.starts_with("/*") && !text.starts_with("/**")
        };
        Self {
            module_unmounted: files.iter().any(|file| {
                file.removed_lines.iter().any(|line| unmounts(&line.text))
                    || file.added_lines.iter().any(|line| gates(&line.text))
            }),
            paths: files.iter().map(|file| file.path.clone()).collect(),
            changed: files.to_vec(),
            removed_by_value: files
                .iter()
                .flat_map(|file| file.removed_lines.iter().map(move |line| (file, line)))
                .filter(|(_, line)| line.text.contains("(self") || line.text.contains("(mut self"))
                .filter_map(|(file, line)| Some((file.path.clone(), declared(&line.text)?)))
                .collect(),
            removed_functions: files
                .iter()
                .flat_map(|file| &file.removed_lines)
                .filter_map(|line| declared(&line.text))
                .collect(),
        }
    }

    /// Whether the file may differ on the old side, or have been another one.
    pub(in crate::analysis) fn may_change_file(&self, path: &Path) -> bool {
        self.module_unmounted || self.paths.contains(path)
    }

    pub(in crate::analysis) fn changed(&self) -> &[ChangedFile] {
        &self.changed
    }

    /// The old text of the files, other than the owner's, that may have given a
    /// type another trait. `None` when a file on disk is not the one in the diff.
    fn old_sources(&self, index: &RustIndex, owner: &FunctionSummary) -> Option<Vec<String>> {
        self.changed
            .iter()
            .filter(|changed| !changed.removed_lines.is_empty() && changed.path != owner.file)
            .filter_map(|changed| Some((index.files().get(&changed.path)?, changed)))
            .map(|(facts, changed)| reconstruct_old_source(&facts.source, changed))
            .collect()
    }

    /// Whether another file loses a method that went before the owner.
    fn removes_a_rival_of(&self, owner: &FunctionSummary) -> bool {
        self.removed_by_value
            .iter()
            .any(|(path, name)| *path != owner.file && *name == owner.name)
    }

    fn may_change(&self, function: &FunctionSummary) -> bool {
        self.module_unmounted
            || self.paths.contains(&function.file)
            || self.removed_functions.contains(&function.name)
    }
}

/// What the owner's file declares after and before the diff, once the owner
/// itself is known to differ only in its comparison.
pub(in crate::analysis::classify) struct ReceiverSides {
    new: Side,
    old: Side,
    /// The names the type and the owner use in either version.
    names: Names,
    owner: String,
    /// The type's functions without a receiver, in either version.
    constructors: Names,
    /// The type's constructors in another file whose old text may differ. It is
    /// not read.
    changed_elsewhere: Names,
    /// The constants and re-exports only one of the two files declares.
    changed_constants: Names,
    /// The answer for each set of constructors a test names.
    answers: BTreeMap<Names, bool>,
    /// The names of the [`OutsideTraits`] in either version.
    outside_traits: Names,
    /// The answer of [`Self::owner_is_called_from`] for each test file.
    callers: BTreeMap<PathBuf, bool>,
}

struct Side {
    declarations: Vec<Declaration>,
    file_attributes: Vec<String>,
}

impl ReceiverSides {
    /// `None` when the owner is not an inherent method, one of the two texts
    /// cannot be read, or the diff changes more of the owner than the one
    /// comparison that is its body. `before` is the old text of `line`, and
    /// `changed_files` is every file of the diff.
    pub(in crate::analysis::classify) fn read(
        index: &RustIndex,
        owner: &FunctionSummary,
        changed: &ChangedFile,
        changed_files: &ChangedRustFiles,
        line: usize,
        before: &str,
    ) -> Option<Self> {
        let FunctionContainer::Inherent { self_ty } = &owner.item.container else {
            return None;
        };
        let source = &index.files().get(&owner.file)?.source;
        let old_source = reconstruct_old_source(source, changed)?;
        let new = parse_clean_source_file(source)?.tree();
        let old = parse_clean_source_file(&old_source)?.tree();

        let line_of = |at: ra_ap_syntax::TextSize| {
            source
                .get(..usize::from(at))
                .map_or(0, |before| before.matches('\n').count() + 1)
        };
        let new_owner = methods(&new, self_ty, &owner.name).find(|function| {
            let range = function.syntax().text_range();
            (line_of(range.start())..=line_of(range.end())).contains(&line)
        })?;
        let heading = |function: &ast::Fn| (path_of(function.syntax()), head_of(function.syntax()));
        let new_heading = heading(&new_owner);
        let mut old_owners =
            methods(&old, self_ty, &owner.name).filter(|function| heading(function) == new_heading);
        let old_owner = old_owners.next()?;
        if old_owners.next().is_some() {
            return None;
        }
        only_comparison(&new_owner)?;
        let compact = |text: &str| text.split_whitespace().collect::<String>();
        let old_comparison = compact(&tokens(only_comparison(&old_owner)?.syntax()));
        if !compact(before).contains(&old_comparison) {
            return None;
        }

        if changed_files.removes_a_rival_of(owner) {
            return None;
        }
        let mut old_sources = changed_files.old_sources(index, owner)?;
        old_sources.push(old_source);
        let files: Vec<_> = index.files().values().collect();
        let sources: Vec<&str> = files.iter().map(|facts| &*facts.source).collect();
        let old_sources: Vec<&str> = old_sources.iter().map(String::as_str).collect();
        let now = OutsideTraits::read(&sources, Names::new(), index, self_ty, &owner.name);
        let before = OutsideTraits::read(&old_sources, now.aliases, index, self_ty, &owner.name);
        // A derive may give a trait of any name. One that stays is a known limit:
        // counting it would lose the credit of every type with one.
        if !before.derived.is_subset(&now.derived) {
            return None;
        }
        let mut outside_traits = now.implemented;
        outside_traits.extend(before.implemented);
        add_renamed(&mut outside_traits, &sources);

        let mut names = Names::from([self_ty.clone()]);
        names.extend(identifiers(new_owner.syntax()));
        names.extend(identifiers(old_owner.syntax()));
        let constructors = [&new, &old]
            .into_iter()
            .flat_map(|file| file.syntax().descendants().filter_map(ast::Fn::cast))
            .filter(|function| builds(function, self_ty))
            .filter_map(|function| name_of(&function))
            .collect();
        let changed_elsewhere = index
            .functions()
            .iter()
            .filter(|function| {
                function.file != owner.file
                    && !function.item.has_self_param
                    && changed_files.may_change(function)
                    && matches!(&function.item.container,
                        FunctionContainer::Inherent { self_ty: of } if of == self_ty)
            })
            .map(|function| function.name.clone())
            .collect();
        let owner_path = path_of(new_owner.syntax());
        let benign_reexport_skip =
            benign_added_reexport_skip_keys(&new, &old, &owner_path, self_ty);
        Some(Self {
            new: Side::read(&new, &new_owner, self_ty, index, &benign_reexport_skip),
            old: Side::read(&old, &old_owner, self_ty, index, &BTreeSet::new()),
            outside_traits,
            names,
            owner: owner.name.clone(),
            constructors,
            changed_elsewhere,
            changed_constants: changed_constants(&new, &old, &owner_path, self_ty),
            answers: BTreeMap::new(),
            callers: BTreeMap::new(),
        })
    }

    /// Whether `value.owner()` in the test file `path` runs the owner. A trait's
    /// method that takes the value itself goes before one that takes `&self`, so
    /// a trait of another crate that the type implements and the file has in
    /// scope may answer instead.
    pub(in crate::analysis::classify) fn owner_is_called_from(
        &mut self,
        index: &RustIndex,
        path: &Path,
    ) -> bool {
        if self.outside_traits.is_empty() {
            return true;
        }
        if let Some(answer) = self.callers.get(path) {
            return *answer;
        }
        let answer = !may_bring_an_outside_trait(&self.outside_traits, index, path);
        self.callers.insert(path.to_path_buf(), answer);
        answer
    }

    /// Whether the two versions give `test_body` the same receiver, the same
    /// boundary and the same owner to call.
    pub(in crate::analysis::classify) fn agree_for(&mut self, test_body: &str) -> bool {
        let words = || test_body.split(|ch: char| !ch.is_alphanumeric() && ch != '_');
        if words().any(|word| self.changed_constants.contains(word)) {
            return false;
        }
        if !self.changed_elsewhere.is_empty() {
            let compact: String = test_body.split_whitespace().collect();
            let names = |name: &String| compact.contains(&format!("::{name}("));
            if self.changed_elsewhere.iter().any(names) {
                return false;
            }
        }
        let mut called: Names = words()
            .filter(|word| self.constructors.contains(*word))
            .map(str::to_string)
            .collect();
        called.insert(self.owner.clone());
        if let Some(answer) = self.answers.get(&called) {
            return *answer;
        }
        let mut names = self.names.clone();
        // A declaration in play brings the names it is written with into play.
        loop {
            let before = names.len();
            for declaration in self.new.declarations.iter().chain(&self.old.declarations) {
                if declaration.matters_to(&names, &called) {
                    names.extend(declaration.brings_in.iter().cloned());
                }
            }
            if names.len() == before {
                break;
            }
        }
        let answer = self.new.file_attributes == self.old.file_attributes
            && self.new.in_play(&names, &called) == self.old.in_play(&names, &called);
        self.answers.insert(called, answer);
        answer
    }
}

/// One item of the file, other than the owner.
struct Declaration {
    kind: Kind,
    /// The heads of the items around it, innermost first.
    path: Vec<String>,
    text: String,
    identifiers: Names,
    /// The names in play once this item is.
    brings_in: Names,
}

enum Kind {
    /// A constant, a type, a module or a macro: it gives its own name a meaning.
    Named(String),
    /// A function in an `impl` for a type spelled with these names, or for a
    /// type parameter (`None`).
    Method(String, Option<Names>),
    /// An `impl` of this trait of the file. The trait brings its name into play
    /// when it has a method that is.
    TraitImpl(String),
    /// An import or a macro call that sits beside or above the owner, the type
    /// or a constructor. `any_name` when it may declare names it does not spell.
    InScope { any_name: bool },
}

impl Declaration {
    /// Whether this item can give one of `names` a meaning, or is what a call of
    /// one of `called` runs.
    fn matters_to(&self, names: &Names, called: &Names) -> bool {
        match &self.kind {
            Kind::Named(name) | Kind::TraitImpl(name) => names.contains(name),
            Kind::Method(name, target) => {
                called.contains(name)
                    && target
                        .as_ref()
                        .is_none_or(|target| !target.is_disjoint(names))
            }
            Kind::InScope { any_name } => *any_name || !self.identifiers.is_disjoint(names),
        }
    }
}

type DeclarationKey = (Vec<String>, String);

impl Side {
    fn read(
        file: &ast::SourceFile,
        owner: &ast::Fn,
        self_ty: &str,
        index: &RustIndex,
        skip_benign_reexports: &BTreeSet<DeclarationKey>,
    ) -> Self {
        let owner_name = name_of(owner).unwrap_or_default();
        let mut reader = SideReader::new(file, &owner_name, self_ty, index, skip_benign_reexports);
        reader.anchors.insert(0, owner.syntax().clone());
        reader.visit(file.syntax());
        Self {
            declarations: reader.declarations,
            file_attributes: file
                .syntax()
                .children()
                .filter_map(ast::Attr::cast)
                .filter(|attribute| !attribute_keeps_fields(attribute))
                .map(|attribute| tokens(attribute.syntax()))
                .collect(),
        }
    }

    /// The declarations `names` and `called` depend on. Their order means nothing.
    fn in_play(&self, names: &Names, called: &Names) -> Vec<(&[String], &str)> {
        let mut found: Vec<_> = self
            .declarations
            .iter()
            .filter(|declaration| declaration.matters_to(names, called))
            .map(|declaration| (declaration.path.as_slice(), declaration.text.as_str()))
            .collect();
        found.sort_unstable();
        found
    }
}

struct SideReader<'a> {
    /// The owner first, then the type and its functions without a receiver.
    anchors: Vec<SyntaxNode>,
    self_ty: &'a str,
    owner: &'a str,
    index: &'a RustIndex,
    local_traits: Names,
    /// The type's name, its aliases in the file and the names it is imported
    /// under.
    spellings: Names,
    /// The aliases the file declares.
    aliases: Names,
    /// The modules the file declares.
    modules: Names,
    /// The names the file imports, by where each `use` starts.
    imports: BTreeMap<Origin, Names>,
    /// Each imported name with the one it has where it comes from.
    original_names: Vec<(String, String)>,
    /// Inside a module that holds no anchor. What it re-exports and the methods
    /// it gives the type can reach a test; its other items cannot reach the
    /// owner without an import of the module, which counts as a whole then.
    apart: bool,
    declarations: Vec<Declaration>,
    skip_benign_reexports: &'a BTreeSet<DeclarationKey>,
}

impl<'a> SideReader<'a> {
    fn new(
        file: &ast::SourceFile,
        owner: &'a str,
        self_ty: &'a str,
        index: &'a RustIndex,
        skip_benign_reexports: &'a BTreeSet<DeclarationKey>,
    ) -> Self {
        let mut anchors = Vec::new();
        let mut local_traits = Names::new();
        let mut spellings = Names::from([self_ty.to_string()]);
        let mut aliases = Names::new();
        for item in file.syntax().descendants().filter_map(ast::Item::cast) {
            match &item {
                ast::Item::Struct(declared)
                    if name_of(declared).is_some_and(|name| name == self_ty) =>
                {
                    anchors.push(item.syntax().clone());
                }
                ast::Item::Fn(function) if builds(function, self_ty) => {
                    anchors.push(item.syntax().clone());
                }
                ast::Item::Trait(declared) => local_traits.extend(name_of(declared)),
                ast::Item::TypeAlias(alias)
                    if identifiers(alias.syntax()).any(|name| name == self_ty) =>
                {
                    aliases.extend(name_of(alias));
                }
                _ => {}
            }
        }
        let modules = modules_of(file);
        let mut imports = BTreeMap::<Origin, Names>::new();
        let mut original_names = Vec::new();
        for import in file.syntax().descendants().filter_map(ast::Use::cast) {
            let origin = origin_of_import(&import, &modules);
            for (name, path) in imported(&import) {
                original_names.push((name.clone(), last_segment(&path).to_string()));
                imports.entry(origin).or_default().insert(name);
            }
        }
        spellings.extend(aliases.iter().cloned());
        spellings.extend(names_for(&original_names, self_ty));
        Self {
            anchors,
            modules,
            imports,
            original_names,
            self_ty,
            owner,
            index,
            local_traits,
            spellings,
            aliases,
            apart: false,
            declarations: Vec::new(),
            skip_benign_reexports,
        }
    }

    /// Takes in the names other files have for the type.
    fn learn(&mut self, file: &ast::SourceFile, names: &Names) {
        for name in names {
            self.spellings.insert(name.clone());
            self.spellings.extend(names_for(&self.original_names, name));
        }
        for alias in file.syntax().descendants().filter_map(ast::TypeAlias::cast) {
            if identifiers(alias.syntax()).any(|name| self.spellings.contains(&name)) {
                self.aliases.extend(name_of(&alias));
            }
        }
        self.spellings.extend(self.aliases.iter().cloned());
    }

    /// The trait's name in the file and where the file imports it from.
    fn every_name_of(&self, name: String) -> Names {
        let originals = self.original_names.iter();
        let mut names: Names = originals
            .filter(|(bound, _)| *bound == name)
            .map(|(_, original)| original.clone())
            .collect();
        names.insert(name);
        names
    }

    fn visit(&mut self, scope: &SyntaxNode) {
        for item in scope.children().filter_map(ast::Item::cast) {
            self.read_item(&item);
        }
    }

    fn holds_anchor(&self, scope: &SyntaxNode) -> bool {
        self.anchors
            .iter()
            .any(|anchor| scope.text_range().contains_range(anchor.text_range()))
    }

    fn push(&mut self, item: &SyntaxNode, kind: Kind, text: String, brings_in: Names) {
        self.declarations.push(Declaration {
            kind,
            path: path_of(item),
            text,
            identifiers: identifiers(item).collect(),
            brings_in,
        });
    }

    fn read_item(&mut self, item: &ast::Item) {
        let node = item.syntax();
        let all_names = || identifiers(node).collect::<Names>();
        let name = match item {
            ast::Item::Fn(function) => {
                self.read_function(function);
                return;
            }
            ast::Item::Impl(block) => {
                self.read_impl(block);
                return;
            }
            ast::Item::Trait(declared) => {
                if let Some(list) = declared.assoc_item_list() {
                    self.visit(list.syntax());
                }
                if let Some(name) = name_of(declared) {
                    self.push(node, Kind::Named(name), head_of(node), Names::new());
                }
                return;
            }
            ast::Item::Module(module) => {
                if let Some(list) = module.item_list() {
                    let outer = self.apart;
                    self.apart = outer || !self.holds_anchor(node);
                    self.visit(list.syntax());
                    self.apart = outer;
                    if self.holds_anchor(node) {
                        return;
                    }
                }
                // `#[macro_use]` lets the module's macros out.
                if code_tokens(node)
                    .iter()
                    .any(|token| token.text() == "macro_use")
                {
                    self.push(
                        node,
                        Kind::InScope { any_name: true },
                        tokens(node),
                        all_names(),
                    );
                    return;
                }
                name_of(module)
            }
            ast::Item::Use(import) if self.apart && import.visibility().is_none() => return,
            ast::Item::Use(import) => {
                let key = (path_of(item.syntax()), tokens(node));
                if self.skip_benign_reexports.contains(&key) {
                    return;
                }
                let any_name = code_tokens(node)
                    .iter()
                    .any(|token| token.kind() == SyntaxKind::STAR)
                    && !imports_standard_library(import);
                self.push(node, Kind::InScope { any_name }, tokens(node), all_names());
                return;
            }
            ast::Item::Const(item) => {
                self.read_constant(node, name_of(item));
                return;
            }
            ast::Item::Static(item) => {
                self.read_constant(node, name_of(item));
                return;
            }
            _ if self.apart => return,
            ast::Item::MacroCall(_) => {
                let kind = Kind::InScope { any_name: true };
                self.push(node, kind, tokens(node), all_names());
                return;
            }
            ast::Item::Struct(item) => name_of(item),
            ast::Item::Enum(item) => name_of(item),
            ast::Item::Union(item) => name_of(item),
            ast::Item::TypeAlias(item) => name_of(item),
            ast::Item::MacroRules(item) => name_of(item),
            ast::Item::MacroDef(item) => name_of(item),
            ast::Item::AsmExpr(_) | ast::Item::ExternBlock(_) | ast::Item::ExternCrate(_) => {
                self.push(
                    node,
                    Kind::InScope { any_name: true },
                    tokens(node),
                    all_names(),
                );
                return;
            }
        };
        if let Some(name) = name {
            self.push(node, Kind::Named(name), tokens(node), all_names());
        }
    }

    /// A constant brings no name in: the readers take only a plain value. Its
    /// block may still implement a trait: `const _: () = { impl .. };`.
    fn read_constant(&mut self, node: &SyntaxNode, name: Option<String>) {
        for block in node.descendants().filter_map(ast::Impl::cast) {
            self.read_impl(&block);
        }
        if self.apart {
            return;
        }
        // Any macro may write an `impl`, whatever its name: `assert!` can be
        // the file's own. One in a function's body is not read, as anywhere
        // else in the file.
        if node.descendants().any(|part| {
            ast::MacroCall::can_cast(part.kind())
                && !part
                    .ancestors()
                    .any(|around| ast::Fn::can_cast(around.kind()))
        }) {
            let kind = Kind::InScope { any_name: true };
            self.push(node, kind, tokens(node), identifiers(node).collect());
        }
        if let Some(name) = name {
            self.push(node, Kind::Named(name), tokens(node), Names::new());
        }
    }

    fn read_function(&mut self, function: &ast::Fn) {
        let node = function.syntax();
        let Some(name) = name_of(function).filter(|_| self.anchors.first() != Some(node)) else {
            return;
        };
        let around = node.ancestors().skip(1).find_map(ast::Item::cast);
        let (kind, brings_in) = match &around {
            Some(ast::Item::Impl(block)) => {
                let brings_in = if builds(function, self.self_ty) {
                    identifiers(node).collect()
                } else {
                    Names::new()
                };
                (Kind::Method(name, self.target_of(block)), brings_in)
            }
            // A trait with such a method matters wherever it is implemented.
            Some(ast::Item::Trait(declared)) => (
                Kind::Method(name, None),
                name_of(declared).into_iter().collect(),
            ),
            // Nothing the readers accept calls a free function.
            _ => return,
        };
        self.push(node, kind, tokens(node), brings_in);
    }

    /// [`impl_target`], with the type's own name for each of its aliases.
    fn target_of(&self, block: &ast::Impl) -> Option<Names> {
        let mut target = impl_target(block)?;
        if !target.is_disjoint(&self.spellings) {
            target.insert(self.self_ty.to_string());
        }
        Some(target)
    }

    /// Whether a trait declared in another file may have a method called like
    /// the owner. One the workspace does not declare may, and so may one with a
    /// macro among its items, or a name some file re-exports from another crate.
    fn may_declare_the_owner(&self, name: &str) -> bool {
        let mut declared = false;
        for facts in self.index.files().values() {
            let reads = |word| facts.source.contains(word);
            if !reads(name) || !(reads("trait") || reads("pub")) {
                continue;
            }
            let Some(parse) = parse_clean_source_file(&facts.source) else {
                return true;
            };
            let file = parse.tree();
            let modules = modules_of(&file);
            if file
                .syntax()
                .descendants()
                .filter_map(ast::Use::cast)
                .filter(|import| import.visibility().is_some())
                .filter(|import| origin_of_import(import, &modules) == Origin::Unknown)
                .any(|import| imported(&import).iter().any(|(found, _)| found == name))
            {
                return true;
            }
            for found in file
                .syntax()
                .descendants()
                .filter_map(ast::Trait::cast)
                .filter(|found| name_of(found).is_some_and(|found| found == name))
            {
                declared = true;
                let mut items = found
                    .assoc_item_list()
                    .into_iter()
                    .flat_map(|list| list.assoc_items());
                if items.any(|item| match item {
                    ast::AssocItem::Fn(method) => {
                        name_of(&method).is_none_or(|method| method == self.owner)
                    }
                    ast::AssocItem::MacroCall(_) => true,
                    _ => false,
                }) {
                    return true;
                }
            }
        }
        !declared
    }

    /// Where the implemented trait comes from, as far as the file spells it. A
    /// bare name may come from a glob import, so only the standard library's
    /// own prelude names one with no import, and only where no glob can.
    fn origin_of(&self, implemented: &ast::Type, name: &str) -> Origin {
        let root = identifiers(implemented.syntax()).next().unwrap_or_default();
        let from = |origin: Origin| {
            self.imports
                .get(&origin)
                .is_some_and(|names| names.contains(&root))
        };
        if from(Origin::Unknown) || (from(Origin::Standard) && from(Origin::Workspace)) {
            Origin::Unknown
        } else if from(Origin::Standard) {
            Origin::Standard
        } else if from(Origin::Workspace) {
            Origin::Workspace
        } else if is_qualified(implemented) {
            Origin::of(implemented.syntax(), &self.modules)
        } else if self.local_traits.contains(name) {
            Origin::Workspace
        } else if (STANDARD_TRAITS.contains(&name) || name == "Iterator")
            && !glob_import_around(implemented.syntax())
        {
            Origin::Standard
        } else {
            Origin::Unknown
        }
    }

    fn concerns_type(&self, block: &ast::Impl) -> bool {
        self.target_of(block)
            .is_none_or(|target| target.contains(self.self_ty))
    }

    /// Whether the `impl` gives the type a trait that is not the file's own and
    /// may have a method called like the owner.
    fn may_answer_for_the_owner(
        &self,
        block: &ast::Impl,
        implemented: &ast::Type,
        name: &str,
    ) -> bool {
        self.concerns_type(block)
            && match self.origin_of(implemented, name) {
                Origin::Standard => {
                    self.originals_of(implemented, name)
                        .iter()
                        .any(|name| match *name {
                            "Iterator" => ITERATOR_TESTS.contains(&self.owner),
                            name => !STANDARD_TRAITS.contains(&name),
                        })
                }
                Origin::Workspace => {
                    !self.is_local_trait(implemented, name)
                        && self
                            .originals_of(implemented, name)
                            .iter()
                            .any(|name| self.may_declare_the_owner(name))
                }
                Origin::Unknown => true,
            }
    }

    /// Whether the name is the file's own trait and not a namesake reached by a
    /// path or an import.
    fn is_local_trait(&self, implemented: &ast::Type, name: &str) -> bool {
        self.local_traits.contains(name)
            && !is_qualified(implemented)
            && self.original_names.iter().all(|(bound, _)| bound != name)
    }

    /// The names the trait has where the file imports it from, `Error` for
    /// `use std::error::Error as StdError;`.
    fn originals_of<'n>(&'n self, implemented: &ast::Type, name: &'n str) -> Vec<&'n str> {
        let originals: Vec<_> = self
            .original_names
            .iter()
            .filter(|(bound, _)| bound == name && !is_qualified(implemented))
            .map(|(_, original)| original.as_str())
            .collect();
        if originals.is_empty() {
            vec![name]
        } else {
            originals
        }
    }

    fn read_impl(&mut self, block: &ast::Impl) {
        let node = block.syntax();
        if let Some(implemented) = block.trait_() {
            let name = trait_name(&implemented).unwrap_or_default();
            if self.may_answer_for_the_owner(block, &implemented, &name) {
                let kind = Kind::InScope { any_name: true };
                self.push(node, kind, head_of(node), Names::new());
            } else if self.is_local_trait(&implemented, &name) && self.concerns_type(block) {
                self.push(node, Kind::TraitImpl(name), head_of(node), Names::new());
            }
        }
        if let Some(list) = block.assoc_item_list() {
            self.visit(list.syntax());
        }
    }
}

/// Whether `value.method()` in the file `path` may run a method that a trait of
/// another crate gives `self_type`, as the files stand.
pub(in crate::analysis) fn an_outside_trait_may_answer(
    index: &RustIndex,
    self_type: &str,
    method: &str,
    path: &Path,
) -> bool {
    let files: Vec<_> = index.files().values().collect();
    let sources: Vec<&str> = files.iter().map(|facts| &*facts.source).collect();
    let mut traits =
        OutsideTraits::read(&sources, Names::new(), index, self_type, method).implemented;
    add_renamed(&mut traits, &sources);
    !traits.is_empty() && may_bring_an_outside_trait(&traits, index, path)
}

fn may_bring_an_outside_trait(traits: &Names, index: &RustIndex, path: &Path) -> bool {
    let uses_of = |source: &str| {
        let file = parse_clean_source_file(source)?.tree();
        let uses = file.syntax().descendants().filter_map(ast::Use::cast);
        Some((modules_of(&file), uses.collect::<Vec<_>>()))
    };
    // `use external::Cmp as _;` binds no name.
    let names_one =
        |import: &ast::Use| identifiers(import.syntax()).any(|name| traits.contains(&name));
    // The prelude has it in scope everywhere.
    if traits.contains("Iterator") {
        return true;
    }
    let Some((modules, uses)) = index
        .files()
        .get(path)
        .and_then(|facts| uses_of(&facts.source))
    else {
        return true;
    };
    if uses.iter().any(names_one) {
        return true;
    }
    let (mut workspace_glob, mut private_too) = (false, false);
    for import in uses.iter().filter(|import| has_glob(import)) {
        let of_library = index.root_library_name.is_some()
            && identifiers(import.syntax()).next() == index.root_library_name;
        match origin_of_import(import, &modules) {
            Origin::Standard => {}
            Origin::Unknown if !of_library => return true,
            Origin::Unknown => workspace_glob = true,
            // `use super::*;` reaches the private imports of a parent.
            Origin::Workspace => (workspace_glob, private_too) = (true, true),
        }
    }
    // What a glob import of the workspace's own hands on.
    workspace_glob
        && index.files().values().any(|facts| {
            let named = traits.iter().any(|name| facts.source.contains(name));
            // A file may hand on a whole crate without naming the trait.
            if !named && !(facts.source.contains("pub") && facts.source.contains("::*")) {
                return false;
            }
            uses_of(&facts.source).is_none_or(|(modules, uses)| {
                uses.iter().any(|import| {
                    let public = import.visibility().is_some();
                    let foreign_glob = || {
                        has_glob(import) && origin_of_import(import, &modules) == Origin::Unknown
                    };
                    (public || private_too) && names_one(import)
                        || (public || private_too && named) && foreign_glob()
                })
            })
        })
}

/// The traits the type has, in any file, that may have a method called like the
/// owner and are not that file's own, by each name the file has for them.
#[derive(Default)]
struct OutsideTraits {
    /// The type's name and its aliases in any file.
    aliases: Names,
    implemented: Names,
    derived: Names,
}

impl OutsideTraits {
    /// `aliases` are the ones known from other files.
    fn read(
        sources: &[&str],
        aliases: Names,
        index: &RustIndex,
        self_ty: &str,
        owner: &str,
    ) -> Self {
        let mut found = Self {
            aliases,
            ..Self::default()
        };
        found.aliases.insert(self_ty.to_string());
        // An alias may be declared in a file read after one that uses it.
        loop {
            let known = found.aliases.len();
            add_renamed(&mut found.aliases, sources);
            for source in sources {
                let gives = ["impl", "derive", "type "];
                if !gives.iter().any(|word| source.contains(word))
                    || !found.aliases.iter().any(|name| source.contains(name))
                {
                    continue;
                }
                let Some(parse) = parse_clean_source_file(source) else {
                    continue;
                };
                let file = parse.tree();
                let no_skip = BTreeSet::new();
                let mut reader = SideReader::new(&file, owner, self_ty, index, &no_skip);
                reader.learn(&file, &found.aliases);
                found.add(&file, &reader);
                found.aliases.extend(reader.aliases);
            }
            if found.aliases.len() == known {
                return found;
            }
        }
    }

    fn add(&mut self, file: &ast::SourceFile, reader: &SideReader) {
        for block in file.syntax().descendants().filter_map(ast::Impl::cast) {
            let Some(implemented) = block.trait_() else {
                continue;
            };
            let name = trait_name(&implemented).unwrap_or_default();
            if reader.may_answer_for_the_owner(&block, &implemented, &name) {
                self.implemented.extend(reader.every_name_of(name));
            }
        }
        let own = file
            .syntax()
            .descendants()
            .filter_map(ast::Struct::cast)
            .filter(|item| name_of(item).is_some_and(|name| name == reader.self_ty));
        for name in own.flat_map(|item| derives(&item)) {
            if !STANDARD_DERIVES.contains(&name.as_str()) {
                self.derived.insert(name);
            }
        }
    }
}

const STANDARD_DERIVES: [&str; 11] = [
    "Clone",
    "Copy",
    "Debug",
    "Default",
    "Deserialize",
    "Eq",
    "Hash",
    "Ord",
    "PartialEq",
    "PartialOrd",
    "Serialize",
];

/// Takes in the names that imports give to one of `names`, in any file.
fn add_renamed(names: &mut Names, sources: &[&str]) {
    // A cheap look before the parse: the name, then `as` or a comment.
    let renames = |source: &str, name: &String| {
        source.split(name.as_str()).skip(1).any(|rest| {
            let next = rest.trim_start();
            next.starts_with("as") && next.len() < rest.len() || next.starts_with('/')
        })
    };
    loop {
        let known = names.len();
        for source in sources {
            if !names.iter().any(|name| renames(source, name)) {
                continue;
            }
            let Some(parse) = parse_clean_source_file(source) else {
                continue;
            };
            let file = parse.tree();
            for import in file.syntax().descendants().filter_map(ast::Use::cast) {
                let found = imported(&import).into_iter();
                let found = found.filter(|(_, path)| names.contains(last_segment(path)));
                let found: Vec<_> = found.map(|(name, _)| name).collect();
                names.extend(found);
            }
        }
        if names.len() == known {
            return;
        }
    }
}

/// The name of each macro in the item's `derive` attributes, without its path.
fn derives(item: &ast::Struct) -> Names {
    let mut found = Names::new();
    for attribute in item.syntax().children().filter_map(ast::Attr::cast) {
        let text = tokens(attribute.syntax());
        let list = text.split_once("derive (").map_or("", |(_, list)| list);
        for path in list.split(')').next().unwrap_or_default().split(',') {
            found.extend(
                path.split([' ', ':'])
                    .rfind(|name| !name.is_empty())
                    .map(plain),
            );
        }
    }
    found
}

/// The methods of `Iterator` that take the value itself and give a `bool`, as
/// the owner does. Method lookup prefers them to `&self`.
const ITERATOR_TESTS: [&str; 10] = [
    "eq",
    "ge",
    "gt",
    "is_partitioned",
    "is_sorted",
    "is_sorted_by",
    "is_sorted_by_key",
    "le",
    "lt",
    "ne",
];

/// Standard traits whose methods a test does not reach by the name of an
/// inherent method of the type. `Iterator` is not one: see [`ITERATOR_TESTS`].
const STANDARD_TRAITS: [&str; 69] = [
    "Add",
    "AddAssign",
    "AsMut",
    "AsRef",
    "Binary",
    "BitAnd",
    "BitAndAssign",
    "BitOr",
    "BitOrAssign",
    "BitXor",
    "BitXorAssign",
    "Borrow",
    "BorrowMut",
    "Clone",
    "Copy",
    "Debug",
    "Default",
    "Deref",
    "DerefMut",
    "Deserialize",
    "Display",
    "Div",
    "DivAssign",
    "DoubleEndedIterator",
    "Drop",
    "Eq",
    "Error",
    "ExactSizeIterator",
    "Extend",
    "From",
    "FromIterator",
    "FromStr",
    "Hash",
    "Hasher",
    "Index",
    "IndexMut",
    "Into",
    "IntoIterator",
    "LowerExp",
    "LowerHex",
    "Mul",
    "MulAssign",
    "Neg",
    "Not",
    "Octal",
    "Ord",
    "PartialEq",
    "PartialOrd",
    "Product",
    "Read",
    "Rem",
    "RemAssign",
    "Send",
    "Serialize",
    "Shl",
    "ShlAssign",
    "Shr",
    "ShrAssign",
    "Sub",
    "SubAssign",
    "Sum",
    "Sync",
    "ToString",
    "TryFrom",
    "TryInto",
    "Unpin",
    "UpperExp",
    "UpperHex",
    "Write",
];

/// Where a path leads, by its first segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Origin {
    /// The crates [`STANDARD_TRAITS`] come from.
    Standard,
    Workspace,
    /// Another crate, or a spelling that does not say.
    Unknown,
}

impl Origin {
    /// `modules` are the ones the file declares.
    fn of(path: &SyntaxNode, modules: &Names) -> Self {
        let Some(root) = code_tokens(path).into_iter().next() else {
            return Self::Unknown;
        };
        let name = plain(root.text());
        match name.as_str() {
            "crate" | "self" | "super" => Self::Workspace,
            _ if modules.contains(&name) => Self::Workspace,
            "std" | "core" | "alloc" | "serde" => Self::Standard,
            _ => Self::Unknown,
        }
    }
}

/// The names imports bind to `original`.
fn names_for(original_names: &[(String, String)], original: &str) -> Names {
    original_names
        .iter()
        .filter(|(_, from)| from == original)
        .map(|(bound, _)| bound.clone())
        .collect()
}

fn has_glob(import: &ast::Use) -> bool {
    code_tokens(import.syntax())
        .iter()
        .any(|token| token.kind() == SyntaxKind::STAR)
}

/// The last segment of a path as [`imported`] writes it.
fn last_segment(path: &str) -> &str {
    path.rsplit(' ').next().unwrap_or_default()
}

/// The modules the file declares.
fn modules_of(file: &ast::SourceFile) -> Names {
    file.syntax()
        .descendants()
        .filter_map(ast::Module::cast)
        .filter_map(|module| name_of(&module))
        .collect()
}

/// Where a `use` leads. `use {std::fmt, other::Write};` has no one start.
fn origin_of_import(import: &ast::Use, modules: &Names) -> Origin {
    import
        .use_tree()
        .and_then(|tree| tree.path())
        .map_or(Origin::Unknown, |path| Origin::of(path.syntax(), modules))
}

/// Whether the type is spelled with a path of more than one segment.
fn is_qualified(implemented: &ast::Type) -> bool {
    matches!(implemented, ast::Type::PathType(named)
        if named.path().is_some_and(|path| path.qualifier().is_some()))
}

/// Whether a glob import other than the standard library's reaches `node`: one
/// in its module, or in a block around it.
fn glob_import_around(node: &SyntaxNode) -> bool {
    for around in node.ancestors() {
        let glob = around
            .children()
            .filter_map(ast::Use::cast)
            .any(|import| has_glob(&import) && !imports_standard_library(&import));
        if glob {
            return true;
        }
        if ast::Module::can_cast(around.kind()) {
            return false;
        }
    }
    false
}

/// The last segment of the path of an implemented trait.
fn trait_name(implemented: &ast::Type) -> Option<String> {
    let ast::Type::PathType(named) = implemented else {
        return None;
    };
    let segment = named.path()?.segment()?.name_ref()?;
    Some(plain(segment.text()))
}

/// The names an `impl`'s type is spelled with, or `None` when that type is one
/// of the `impl`'s own type parameters and so may be any type.
fn impl_target(block: &ast::Impl) -> Option<Names> {
    let mut ty = block.self_ty()?;
    while let ast::Type::RefType(borrowed) = ty {
        ty = borrowed.ty()?;
    }
    let spelled = tokens(ty.syntax());
    let is_parameter = block.generic_param_list().is_some_and(|list| {
        list.generic_params().any(|parameter| {
            matches!(parameter, ast::GenericParam::TypeParam(parameter)
                if name_of(&parameter).is_some_and(|name| name == spelled))
        })
    });
    (!is_parameter).then(|| identifiers(ty.syntax()).collect())
}

/// The names of the constants and re-exports that one of the two files declares
/// and the other does not, each compared with the items around it: an equal one
/// in another module is another constant, and a new one can hide what a glob or a
/// trait gave the name. An import without `pub` counts in the modules around the
/// owner, where a test module sees it. Those of a `#[cfg(test)]` module belong to
/// the test.
type DeclaredConstants = BTreeSet<(Vec<String>, String, String)>;

fn declared_constants(file: &ast::SourceFile, owner: &[String]) -> DeclaredConstants {
    let mut found = DeclaredConstants::new();
    for item in file.syntax().descendants().filter_map(ast::Item::cast) {
        let own_text = |name: Option<String>| -> Vec<(String, String)> {
            name.map(|name| (name, tokens(item.syntax())))
                .into_iter()
                .collect()
        };
        let path = path_of(item.syntax());
        let named = match &item {
            ast::Item::Const(item) => own_text(name_of(item)),
            ast::Item::Static(item) => own_text(name_of(item)),
            ast::Item::Use(import) if import.visibility().is_some() || owner.ends_with(&path) => {
                imported(import)
            }
            _ => continue,
        };
        let mut around = item
            .syntax()
            .ancestors()
            .skip(1)
            .flat_map(|ancestor| ancestor.children());
        if around.any(|child| {
            ast::Attr::can_cast(child.kind()) && attribute_requires_test(&child.text().to_string())
        }) {
            continue;
        }
        for (name, text) in named {
            found.insert((path.clone(), name, text));
        }
    }
    found
}

fn changed_constants(
    new: &ast::SourceFile,
    old: &ast::SourceFile,
    owner: &[String],
    self_ty: &str,
) -> Names {
    let (new_set, old_set) = (
        declared_constants(new, owner),
        declared_constants(old, owner),
    );
    let mut names = Names::new();
    for (_, name, _) in old_set.difference(&new_set) {
        names.insert(name.clone());
    }
    for entry in new_set.difference(&old_set) {
        let (path, name, text) = entry;
        if names.contains(name) {
            continue;
        }
        if benign_added_reexport(new, path, name, text, self_ty) {
            continue;
        }
        names.insert(name.clone());
    }
    names
}

/// `SideReader` keys for benign added `pub use` items on the new side only.
fn benign_added_reexport_skip_keys(
    new: &ast::SourceFile,
    old: &ast::SourceFile,
    owner: &[String],
    self_ty: &str,
) -> BTreeSet<DeclarationKey> {
    let (new_set, old_set) = (
        declared_constants(new, owner),
        declared_constants(old, owner),
    );
    let mut changed = Names::new();
    for (_, name, _) in old_set.difference(&new_set) {
        changed.insert(name.clone());
    }
    let mut keys = BTreeSet::new();
    for (path, name, text) in new_set.difference(&old_set) {
        if changed.contains(name) {
            continue;
        }
        if !benign_added_reexport(new, path, name, text, self_ty) {
            continue;
        }
        let Some((import, _)) = find_pub_use_binding(new, path, name, text) else {
            continue;
        };
        keys.insert((path.clone(), tokens(import.syntax())));
    }
    keys
}

/// A `pub use` the diff only adds, with no rename, that reaches the file's
/// single struct of that name in the module around the import, does not change
/// what the test constructs (#20909).
fn benign_added_reexport(
    file: &ast::SourceFile,
    path: &[String],
    name: &str,
    text: &str,
    self_ty: &str,
) -> bool {
    if name != self_ty || count_structs_named(file, self_ty) != 1 {
        return false;
    }
    let Some((import, tree)) = find_pub_use_binding(file, path, name, text) else {
        return false;
    };
    if tree.rename().is_some() || last_segment(text) != name {
        return false;
    }
    let segments = import_path_segments(text);
    if resolve_import_target(&import, &segments).as_deref() != Some(self_ty) {
        return false;
    }
    !competing_pub_export_in_scope(import.syntax(), name)
}

fn count_structs_named(file: &ast::SourceFile, name: &str) -> usize {
    file.syntax()
        .descendants()
        .filter_map(ast::Struct::cast)
        .filter(|declared| name_of(declared).as_deref() == Some(name))
        .count()
}

fn find_pub_use_binding(
    file: &ast::SourceFile,
    path: &[String],
    name: &str,
    text: &str,
) -> Option<(ast::Use, ast::UseTree)> {
    for item in file.syntax().descendants().filter_map(ast::Item::cast) {
        let ast::Item::Use(import) = item else {
            continue;
        };
        if import.visibility().is_none() {
            continue;
        }
        if path_of(import.syntax()) != *path {
            continue;
        }
        for (bound, bound_text, tree) in import_bindings(&import) {
            if bound == name && bound_text == text {
                return Some((import, tree));
            }
        }
    }
    None
}

fn import_bindings(import: &ast::Use) -> Vec<(String, String, ast::UseTree)> {
    let attributes = import
        .syntax()
        .children()
        .filter_map(ast::Attr::cast)
        .filter(|attribute| !attribute_keeps_fields(attribute))
        .map(|attribute| tokens(attribute.syntax()))
        .collect::<String>();
    import
        .syntax()
        .descendants()
        .filter_map(ast::UseTree::cast)
        .filter(|tree| tree.use_tree_list().is_none())
        .filter_map(|tree| {
            let mut segments = Vec::new();
            for outer in tree.syntax().ancestors().filter_map(ast::UseTree::cast) {
                if let Some(path) = outer.path() {
                    segments.push(tokens(path.syntax()));
                }
            }
            segments.reverse();
            let name = match tree.rename() {
                Some(rename) => name_of(&rename)?,
                None => tree
                    .syntax()
                    .ancestors()
                    .filter_map(ast::UseTree::cast)
                    .find_map(|tree| identifiers(tree.path()?.syntax()).last())?,
            };
            Some((
                name,
                format!("{attributes} {}", segments.join(" :: ")),
                tree,
            ))
        })
        .collect()
}

fn import_path_segments(text: &str) -> Vec<String> {
    let path = text.split_once(' ').map_or(text, |(_, rest)| rest);
    path.split("::")
        .map(str::trim)
        .filter(|segment| !segment.is_empty())
        .map(str::to_string)
        .collect()
}

enum ResolveScope {
    Module(ast::Module),
    FileRoot(SyntaxNode),
}

fn resolve_import_target(import: &ast::Use, segments: &[String]) -> Option<String> {
    let node = import.syntax();
    if segments.is_empty() {
        return None;
    }
    if let Some(module) = node.ancestors().find_map(ast::Module::cast) {
        resolve_in_scope(ResolveScope::Module(module), segments)
    } else if let Some(file) = node.ancestors().find_map(ast::SourceFile::cast) {
        resolve_in_scope(ResolveScope::FileRoot(file.syntax().clone()), segments)
    } else {
        None
    }
}

fn resolve_in_scope(scope: ResolveScope, segments: &[String]) -> Option<String> {
    if segments.is_empty() {
        return None;
    }
    match scope {
        ResolveScope::Module(module) => match segments[0].as_str() {
            "self" => resolve_in_scope(ResolveScope::Module(module), &segments[1..]),
            "super" => {
                let parent = parent_scope(&module)?;
                resolve_in_scope(parent, &segments[1..])
            }
            "crate" => {
                let file = source_file_of(module.syntax())?;
                resolve_in_scope(
                    ResolveScope::FileRoot(file.syntax().clone()),
                    &segments[1..],
                )
            }
            name if segments.len() == 1 => {
                scope_declares_struct(&ResolveScope::Module(module), name).then(|| name.to_string())
            }
            name => {
                let child = child_module_named(&module, name)?;
                resolve_in_scope(ResolveScope::Module(child), &segments[1..])
            }
        },
        ResolveScope::FileRoot(source) => match segments[0].as_str() {
            "self" | "crate" => resolve_in_scope(ResolveScope::FileRoot(source), &segments[1..]),
            "super" => None,
            name if segments.len() == 1 => {
                scope_declares_struct(&ResolveScope::FileRoot(source.clone()), name)
                    .then(|| name.to_string())
            }
            name => {
                let file = source_file_of(&source)?;
                let child = child_module_in_source(&file, name)?;
                resolve_in_scope(ResolveScope::Module(child), &segments[1..])
            }
        },
    }
}

fn scope_declares_struct(scope: &ResolveScope, name: &str) -> bool {
    match scope {
        ResolveScope::Module(module) => module.item_list().is_some_and(|list| {
            list.items().any(|item| {
                matches!(item, ast::Item::Struct(declared)
                        if name_of(&declared).as_deref() == Some(name))
            })
        }),
        ResolveScope::FileRoot(source) => source_file_of(source).is_some_and(|file| {
            file.items().any(|item| {
                matches!(item, ast::Item::Struct(declared)
                    if name_of(&declared).as_deref() == Some(name))
            })
        }),
    }
}

fn parent_scope(module: &ast::Module) -> Option<ResolveScope> {
    if let Some(parent) = module
        .syntax()
        .ancestors()
        .skip(1)
        .find_map(ast::Module::cast)
    {
        return Some(ResolveScope::Module(parent));
    }
    let file = source_file_of(module.syntax())?;
    Some(ResolveScope::FileRoot(file.syntax().clone()))
}

fn source_file_of(node: &SyntaxNode) -> Option<ast::SourceFile> {
    node.ancestors().find_map(ast::SourceFile::cast)
}

fn child_module_named(parent: &ast::Module, name: &str) -> Option<ast::Module> {
    let list = parent.item_list()?;
    list.items().find_map(|item| match item {
        ast::Item::Module(declared) if name_of(&declared).as_deref() == Some(name) => {
            Some(declared)
        }
        _ => None,
    })
}

fn child_module_in_source(file: &ast::SourceFile, name: &str) -> Option<ast::Module> {
    file.items().find_map(|item| match item {
        ast::Item::Module(declared) if name_of(&declared).as_deref() == Some(name) => {
            Some(declared)
        }
        _ => None,
    })
}

fn competing_pub_export_in_scope(use_node: &SyntaxNode, name: &str) -> bool {
    let Some(parent) = use_node.parent() else {
        return false;
    };
    for child in parent.children_with_tokens() {
        let Some(node) = child.as_node() else {
            continue;
        };
        if node == use_node {
            continue;
        }
        let Some(item) = ast::Item::cast(node.clone()) else {
            continue;
        };
        let ast::Item::Use(other) = item else {
            continue;
        };
        if other.visibility().is_none() {
            continue;
        }
        if has_glob(&other) && !imports_standard_library(&other) {
            return true;
        }
        if import_bindings(&other)
            .iter()
            .any(|(bound, _, _)| bound == name)
        {
            return true;
        }
    }
    false
}

/// Each name an import declares, with the path it stands for and the attributes
/// that may drop it. `limits::{self}` declares `limits`.
fn imported(import: &ast::Use) -> Vec<(String, String)> {
    let attributes = import
        .syntax()
        .children()
        .filter_map(ast::Attr::cast)
        .filter(|attribute| !attribute_keeps_fields(attribute))
        .map(|attribute| tokens(attribute.syntax()))
        .collect::<String>();
    import
        .syntax()
        .descendants()
        .filter_map(ast::UseTree::cast)
        .filter(|tree| tree.use_tree_list().is_none())
        .filter_map(|tree| {
            let mut segments = Vec::new();
            for outer in tree.syntax().ancestors().filter_map(ast::UseTree::cast) {
                if let Some(path) = outer.path() {
                    segments.push(tokens(path.syntax()));
                }
            }
            segments.reverse();
            let name = match tree.rename() {
                Some(rename) => name_of(&rename)?,
                None => tree
                    .syntax()
                    .ancestors()
                    .filter_map(ast::UseTree::cast)
                    .find_map(|tree| identifiers(tree.path()?.syntax()).last())?,
            };
            Some((name, format!("{attributes} {}", segments.join(" :: "))))
        })
        .collect()
}

/// Whether `function` is an inherent function of `self_ty` without a receiver.
fn builds(function: &ast::Fn, self_ty: &str) -> bool {
    is_inherent(function, self_ty)
        && function
            .param_list()
            .is_none_or(|list| list.self_param().is_none())
}

fn is_inherent(function: &ast::Fn, self_ty: &str) -> bool {
    let around = function
        .syntax()
        .ancestors()
        .skip(1)
        .find_map(ast::Item::cast);
    matches!(around, Some(ast::Item::Impl(block)) if block.trait_().is_none()
        && block.self_ty().is_some_and(|ty| tokens(ty.syntax()) == self_ty))
}

/// The inherent functions of `self_ty` called `name`.
fn methods<'a>(
    file: &ast::SourceFile,
    self_ty: &'a str,
    name: &'a str,
) -> impl Iterator<Item = ast::Fn> + 'a {
    file.syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(move |function| {
            name_of(function).is_some_and(|found| found == name) && is_inherent(function, self_ty)
        })
}

/// The comparison a function's whole body is.
fn only_comparison(function: &ast::Fn) -> Option<ast::BinExpr> {
    let body = function.body()?.stmt_list()?;
    if body.statements().next().is_some()
        || body
            .syntax()
            .children()
            .any(|node| ast::Attr::can_cast(node.kind()))
    {
        return None;
    }
    let mut tail = body.tail_expr()?;
    while let ast::Expr::ParenExpr(inner) = tail {
        tail = inner.expr()?;
    }
    match tail {
        ast::Expr::BinExpr(comparison) => Some(comparison),
        _ => None,
    }
}

fn imports_standard_library(import: &ast::Use) -> bool {
    // `use {std::fmt, other::Write};` has no one start.
    import
        .use_tree()
        .and_then(|tree| tree.path())
        .and_then(|path| identifiers(path.syntax()).next())
        .is_some_and(|root| matches!(root.as_str(), "std" | "core" | "alloc"))
}

fn plain(name: &str) -> String {
    name.strip_prefix("r#").unwrap_or(name).to_string()
}

fn name_of(item: &impl HasName) -> Option<String> {
    item.name().map(|name| plain(name.text()))
}

/// The code tokens of `node`: no blanks, no comments, no attribute that keeps an
/// item as it is, no visibility and no `const` before `fn`, none of which
/// changes a value.
fn code_tokens(node: &SyntaxNode) -> Vec<SyntaxToken> {
    let mut found = Vec::new();
    push_code_tokens(node, |_| false, &mut found);
    found
}

fn push_code_tokens(
    node: &SyntaxNode,
    left_out: fn(SyntaxKind) -> bool,
    found: &mut Vec<SyntaxToken>,
) {
    let of_function = node.kind() == SyntaxKind::FN;
    for child in node.children_with_tokens() {
        if let Some(token) = child.as_token() {
            let const_function = of_function && token.kind() == SyntaxKind::CONST_KW;
            if !token.kind().is_trivia() && !const_function {
                found.push(token.clone());
            }
        } else if let Some(child) = child.as_node() {
            let keeps_item = ast::Attr::cast(child.clone())
                .is_some_and(|attribute| attribute_keeps_fields(&attribute));
            if !keeps_item && child.kind() != SyntaxKind::VISIBILITY && !left_out(child.kind()) {
                push_code_tokens(child, |_| false, found);
            }
        }
    }
}

/// `tokens` as text, without the comma a formatter puts before a closing
/// bracket.
fn spelled(tokens: &[SyntaxToken]) -> String {
    let mut text = String::new();
    for (at, token) in tokens.iter().enumerate() {
        let closes = tokens
            .get(at + 1)
            .is_some_and(|next| matches!(next.text(), ")" | "]" | "}"));
        if token.kind() == SyntaxKind::COMMA && closes {
            continue;
        }
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(token.text());
    }
    text
}

fn tokens(node: &SyntaxNode) -> String {
    spelled(&code_tokens(node))
}

/// An item without its body: `impl Quota`, `mod limits`, or a signature.
fn head_of(item: &SyntaxNode) -> String {
    let mut found = Vec::new();
    push_code_tokens(
        item,
        |kind| {
            matches!(
                kind,
                SyntaxKind::BLOCK_EXPR | SyntaxKind::ITEM_LIST | SyntaxKind::ASSOC_ITEM_LIST
            )
        },
        &mut found,
    );
    spelled(&found)
}

/// The heads of the items around `node`, innermost first.
fn path_of(node: &SyntaxNode) -> Vec<String> {
    node.ancestors()
        .skip(1)
        .filter(|ancestor| ast::Item::can_cast(ancestor.kind()))
        .map(|ancestor| head_of(&ancestor))
        .collect()
}

fn identifiers(node: &SyntaxNode) -> impl Iterator<Item = String> {
    code_tokens(node)
        .into_iter()
        .filter(|token| token.kind() == SyntaxKind::IDENT)
        .map(|token| plain(token.text()))
}

#[cfg(test)]
#[path = "old_side_tests.rs"]
mod old_side_tests;
