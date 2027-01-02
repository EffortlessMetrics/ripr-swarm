//! Related test candidate discovery for the TypeScript preview adapter.

use super::build_output::{BuildOutput, BuildOutputLayouts};
use super::call_lexer::has_unclosed_quote_or_template;
use super::tsconfig::{TsAliasMap, config_file_owns_paths};
use super::*;
pub(super) use default_spy_modules::default_runner_for_root;
use std::collections::{BTreeSet, HashMap, HashSet};
mod commonjs_reach;
mod default_spy_modules;
#[cfg(test)]
mod method_name_first_tests;
#[cfg(test)]
mod named_import_tests;
mod own_default_namespaces;

// ── Re-export index ───────────────────────────────────────────────────────────

/// Maximum number of re-export hops followed from the test's import source
/// toward the owner module (RIPR-SPEC-0095). A chain longer than this is left
/// unresolved (fail-closed): the test is not credited through it.
pub(crate) const MAX_REEXPORT_HOPS: usize = 4;

/// Most exports of OTHER modules followed as callers of one changed owner
/// (#13592). Past it the owner gets no cross-module entries at all, so the
/// per-test relation scan never grows with the number of importers; the
/// finding discloses the limit (RIPR-SPEC-0243).
pub(crate) const MAX_CROSS_MODULE_ENTRIES: usize = 32;

/// What [`ReExportIndex::cross_module_entries`] found for one owner.
#[derive(Debug, Default)]
pub(crate) struct CrossModuleEntries {
    pub(crate) entries: Vec<TypeScriptModuleEntry>,
    /// More than [`MAX_CROSS_MODULE_ENTRIES`] exports of other modules call
    /// the owner; `entries` is then empty (fail closed).
    pub(crate) over_fan_in_limit: bool,
}

/// Bounded in-repo re-export index built during Phase 1 of the adapter.
///
/// Records, per normalized non-test module:
/// - explicit named re-exports `export { N [as M] } from './A'`
///   as `(module, M) -> (N, A_module)`, plus the module's own rename exports
///   `export { local as M }` as a self-hop `(module, M) -> (local, module)`;
/// - star re-exports `export * from './A'` as `(module, A_module)` edges;
/// - the names the module exports from its OWN declarations
///   (`export function N`, `export const N`, `export { N }`,
///   `export default ...` as `default`);
/// - the set of known workspace modules, so a directory specifier
///   (`import { N } from '../src'`) resolves to `src/index` only when no
///   `src.ts`-style file module exists (the TypeScript/Node lookup order).
///
/// A test that imports `N` from module B is credited when resolving `N`
/// through B's re-export chain, at most [`MAX_REEXPORT_HOPS`] hops, lands on
/// the changed owner's own export in the owner module. A star hop forwards a
/// name only when the target module actually exports it, a name exported by
/// more than one star source is ambiguous, and cycles or over-deep chains
/// stay unresolved — every uncertain case fails closed (no credit). The index
/// is empty when no re-exports are present, which makes all callers that pass
/// `ReExportIndex::empty()` behave identically to the pre-fix behaviour.
#[derive(Debug, Default, Clone)]
pub(crate) struct ReExportIndex {
    /// Direct, source-verified receivers of literal default-export spies (#7814).
    default_spy_modules: HashMap<PathBuf, HashMap<String, default_spy_modules::DefaultSpy>>,
    /// Resolved imports of the test files that replace a `default` (#21730).
    own_default_imports: HashMap<PathBuf, own_default_namespaces::OwnDefaultImports>,
    /// key: (intermediate_module_norm, exported_name)
    /// value: (original_name, source_module_norm)
    entries: HashMap<(String, String), (String, String)>,
    /// `export const M = local as T` (#17395): (module, `M`) -> `local`. `M`
    /// is its own export binding, so star-ambiguity checks compare it as
    /// `M`; only a finished resolution maps it to `local`'s owner.
    value_aliases: HashMap<(String, String), String>,
    /// `export * from './source'` hops: (intermediate_module, star_source_module).
    /// A star re-export forwards every named export (never `default`) of the
    /// source module under its original name (#4103 under-credit: the star
    /// barrel was invisible and the emitted guidance claimed no test
    /// referenced the owner at all).
    star_edges: HashSet<(String, String)>,
    /// `export * as ns from './source'`: (module, `ns`) -> source module. The
    /// exported name binds the source module's namespace object, not one of
    /// its names, so only a member call through it reaches the source's
    /// exports (RIPR-SPEC-0095).
    namespace_exports: HashMap<(String, String), String>,
    /// Names each module exports from its own declarations.
    local_exports: HashMap<String, HashSet<String>>,
    symbol_exports: HashSet<(String, String)>,
    /// Normalized module paths of every workspace file seen by the index.
    modules: HashSet<String>,
    /// Modules whose export facts were actually available. Missing, refused,
    /// or unparsable sources cannot establish the absence of a competing star
    /// export. Kept separate from discovery, which still owns path precedence.
    indexed_modules: HashSet<String>,
    /// Extension stripping can collapse distinct real files. General owner
    /// discovery keeps its existing behavior; default-import and enum identity refuse.
    ambiguous_modules: HashSet<String>,
    /// Actual runtime enum declarations and their statically named members.
    /// Export-list mentions and unresolved re-exports cannot create these facts.
    enum_bindings: HashMap<(String, String), Vec<String>>,
    /// Actual imports (not re-exports) used to finish a canonical enum chain.
    enum_imports: HashMap<String, Vec<TypeScriptImport>>,
    unstable_enum_roots: HashSet<(String, String)>,
    /// Lazily derived adjacency over `star_edges`: module -> sorted unique
    /// `export *` targets. The resolvers used to scan every star edge for
    /// every frame they walked (O(total edges) per hop — the dominant
    /// warm-run cost on barrel-heavy workspaces, #11676); this view answers
    /// the same per-module question in one lookup. The graph fields are
    /// immutable once the index is constructed, so a derived view cannot go
    /// stale.
    star_sources_by_module: std::sync::OnceLock<HashMap<String, Vec<String>>>,
    /// Lazily derived: module -> sorted unique exported names held in
    /// `entries` for that module, so `enum_exported_names` stops scanning
    /// every entry key per graph visit.
    entry_names_by_module: std::sync::OnceLock<HashMap<String, Vec<String>>>,
    /// `(test file, local)` of every named class import
    /// [`Self::rewrite_class_barrel_imports`] rewrote from a barrel to the
    /// declaring module, so a relation built on that import can disclose the
    /// barrel hop (`re_export_chain_followed`) instead of reading as a direct
    /// import. Set once, at the rewrite.
    class_barrel_locals: std::sync::OnceLock<HashSet<(String, String)>>,
    /// Imported bindings each non-test module's exported code bare-calls
    /// (#13592): `(importing file, call)`. Resolved lazily per changed owner by
    /// [`Self::cross_module_entries`]; nothing here credits a test by itself.
    outbound_calls: Vec<(PathBuf, OutboundImportCall)>,
    /// Imported (export) name -> indexes into `outbound_calls`, so an owner
    /// looks up only the calls that could bind it.
    outbound_by_imported: HashMap<String, Vec<usize>>,
    /// Original declaration name -> export names that rename it, so a call
    /// through `import { alias }` is still a candidate for the declaration.
    rename_aliases: HashMap<String, Vec<String>>,
    /// `module.exports = require('./source')` forwards (#15284):
    /// `module -> source`. The barrel's `module.exports` IS the source's, so
    /// every export name (and the whole value, `default`) resolves in the
    /// source. A name the barrel itself records in `entries` wins.
    commonjs_forwards: HashMap<String, String>,
    /// Names each module assigns exactly once onto its CommonJS exports: a
    /// whole-module forward into that module resolves only these (#15284).
    commonjs_own_names: HashMap<String, HashSet<String>>,
    /// Named CommonJS class exports that bind a different local declaration.
    commonjs_class_aliases: HashMap<(String, String), String>,
    complete_commonjs_files: HashSet<PathBuf>,
    /// Import-then-export forwards (#15922): `import { N as l } from './A';
    /// export { l as M }` (or `export const M = l`) as `(module, M) -> (N,
    /// A_module)`. An import binding is immutable, so the export is the
    /// source's binding exactly as `export { N as M } from './A'` is. Kept
    /// apart from `entries` so the strict enum walk, which finishes such a
    /// binding through the module's own imports, is unchanged.
    import_forwards: HashMap<(String, String), (String, String)>,
    /// Every top-level class that extends a plain identifier, with its file
    /// (#15924). Read by [`Self::inheriting_subclasses`].
    class_heritage: Vec<(PathBuf, super::class_heritage::ClassHeritageFact)>,
    /// Modules whose text can rewire a prototype (#15924).
    prototype_writing_modules: HashSet<String>,
    /// `(module, class)` for each top-level class its file rebinds (#15924).
    rebound_classes: HashSet<(String, String)>,
}

/// Most classes followed as inheritors of one changed member (#15924). Past
/// it the rest are dropped, which only withholds reach.
const MAX_INHERITING_SUBCLASSES: usize = 16;

/// Longest `extends` chain followed from the owner's class to a subclass.
const MAX_SUBCLASS_DEPTH: usize = 3;

/// One class on an `extends` walk from the owner's class.
struct SubclassFrame {
    module: String,
    class: String,
    default_export: bool,
    /// Modules of the classes between the owner's class and this one, this
    /// one included.
    chain: BTreeSet<String>,
    depth: usize,
}

/// Outcome of resolving one exported name through the re-export graph.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ExportResolution {
    /// The module (and its bounded star closure) does not export the name.
    NotFound,
    /// The name resolves to `(module, local_name)` — the module whose own
    /// declaration (or own rename export) binds it.
    Found(String, String),
    /// The chain is too deep, ambiguous, or otherwise not decidable.
    Unknown,
}

#[derive(Clone, Copy)]
enum ExportLookup<'a> {
    Owner,
    DeclaredDefault,
    Enum(&'a EnumBindingContext<'a>),
}

impl<'a> ExportLookup<'a> {
    fn enum_context(self) -> Option<&'a EnumBindingContext<'a>> {
        match self {
            Self::Enum(context) => Some(context),
            Self::Owner | Self::DeclaredDefault => None,
        }
    }
}

#[derive(Clone, Copy)]
struct EnumBindingContext<'a> {
    mocked: &'a dyn Fn(&str) -> bool,
    alias_map: Option<&'a TsAliasMap>,
    workspace_root: Option<&'a Path>,
    check_stability: bool,
}

impl ReExportIndex {
    pub(super) fn named_object_export_reaches(
        &self,
        module: &str,
        object: &str,
        owner_file: &Path,
    ) -> bool {
        let target = normalized_module_path(owner_file);
        !self.ambiguous_modules.contains(&target)
            && matches!(self.resolve_export(module, object, 0, &mut Vec::new(), &|m| self.ambiguous_modules.contains(m)), ExportResolution::Found(file, local) if file == target && local == object)
    }

    /// Construct an empty index (no re-export tracing).
    /// Used by unit-test callers that do not exercise the re-export path.
    ///
    /// Test-only: production callers (the live pipeline and the mock-path
    /// collector) always thread the real index through, so an empty index is
    /// never constructed outside `cfg(test)`.
    #[cfg(test)]
    pub(crate) fn empty() -> Self {
        Self::default()
    }

    /// Test-only constructor from raw entries, star edges, and the modules'
    /// own exported names `(module, name)`, so re-export resolution can be
    /// exercised without a real filesystem. Every module named anywhere in
    /// the parts is recorded as a known workspace module.
    #[cfg(test)]
    pub(crate) fn from_parts(
        entries: Vec<((String, String), (String, String))>,
        star_edges: Vec<(String, String)>,
        local_exports: Vec<(String, String)>,
    ) -> Self {
        let mut index = Self::default();
        for ((module, exported), (original, source)) in entries {
            index.modules.insert(module.clone());
            index.modules.insert(source.clone());
            index.entries.insert((module, exported), (original, source));
        }
        for (module, source) in star_edges {
            index.modules.insert(module.clone());
            index.modules.insert(source.clone());
            index.star_edges.insert((module, source));
        }
        for (module, name) in local_exports {
            index.modules.insert(module.clone());
            index.local_exports.entry(module).or_default().insert(name);
        }
        index.indexed_modules = index.modules.clone();
        index
    }

    /// Build a re-export index from all non-test source files in the workspace.
    ///
    /// Indexes explicit named re-exports and star re-exports from relative
    /// (or tsconfig-aliased) in-repo specifiers, plus each module's own
    /// exported names, and `export * as ns from` namespace exports.
    /// Type-only re-exports and non-relative package specifiers are ignored
    /// (fail-closed).
    ///
    /// `sources` is the Phase-1 workspace source cache: every file is read at
    /// most once per analysis run. Files absent from the cache (unreadable or
    /// over the read caps) contribute no export facts; their limitation
    /// disclosure is owned by the read pipeline.
    ///
    /// `alias_map` is forwarded to `normalized_relative_import_module` so that
    /// tsconfig.json-aliased sources (e.g. `@/owner`) can be followed through
    /// re-exports when `resolve_tsconfig_paths` is enabled.
    #[cfg(test)]
    pub(crate) fn build(
        workspace_files: &[PathBuf],
        sources: &HashMap<PathBuf, String>,
        workspace_root: &Path,
        alias_map: Option<&TsAliasMap>,
        is_test: impl Fn(&Path) -> bool,
    ) -> Self {
        Self::build_with_known_facts(
            workspace_files,
            sources,
            workspace_root,
            alias_map,
            is_test,
            &HashMap::new(),
        )
    }

    /// [`Self::build`] with the export facts the caller already derived this
    /// run. The process-lifetime facts cache clears itself at its entry bound,
    /// so on a workspace larger than that bound a lookup here re-parses every
    /// file the clear dropped (VS Code: ~3,300 of 5,300 files, 55 s on a warm
    /// run). A `known` entry is the facts of exactly the source in `sources`,
    /// from a clean parse; a file without one falls back to the cache.
    pub(crate) fn build_with_known_facts(
        workspace_files: &[PathBuf],
        sources: &HashMap<PathBuf, String>,
        workspace_root: &Path,
        alias_map: Option<&TsAliasMap>,
        is_test: impl Fn(&Path) -> bool,
        known: &HashMap<PathBuf, ModuleExportFacts>,
    ) -> Self {
        let mut entries: HashMap<(String, String), (String, String)> = HashMap::new();
        let mut value_aliases: HashMap<(String, String), String> = HashMap::new();
        let mut star_edges: HashSet<(String, String)> = HashSet::new();
        let mut namespace_exports: HashMap<(String, String), String> = HashMap::new();
        let mut local_exports: HashMap<String, HashSet<String>> = HashMap::new();
        let mut symbol_exports = HashSet::new();
        let mut enum_bindings = HashMap::new();
        let mut enum_imports = HashMap::new();
        let mut unstable_enum_roots = HashSet::new();
        let modules: HashSet<String> = workspace_files
            .iter()
            .map(|file| normalized_module_path(file))
            .collect();
        let mut indexed_modules = modules.clone();
        let mut module_files = HashMap::new();
        let mut ambiguous_modules = HashSet::new();
        let mut outbound_calls: Vec<(PathBuf, OutboundImportCall)> = Vec::new();
        let mut commonjs_forwards: HashMap<String, String> = HashMap::new();
        let mut commonjs_class_aliases = HashMap::new();
        let mut commonjs_own_names: HashMap<String, HashSet<String>> = HashMap::new();
        let mut complete_commonjs_files = HashSet::new();
        let mut commonjs_entries: Vec<((String, String), (String, String))> = Vec::new();
        let mut import_forwards: HashMap<(String, String), (String, String)> = HashMap::new();
        let mut class_heritage = Vec::new();
        let mut prototype_writing_modules: HashSet<String> = HashSet::new();
        let mut rebound_classes: HashSet<(String, String)> = HashSet::new();
        let mut settled: HashMap<String, String> = HashMap::new();
        for file in workspace_files {
            let module = normalized_module_path(file);
            let path = normalized_path(file);
            if module_files
                .insert(module.clone(), path.clone())
                .is_some_and(|previous| previous != path)
            {
                ambiguous_modules.insert(module);
            }
        }
        for relative in workspace_files {
            let module = normalized_module_path(relative);
            if is_test(relative) {
                indexed_modules.remove(&module);
                continue;
            }
            let Some(source) = sources.get(relative) else {
                indexed_modules.remove(&module);
                continue;
            };
            // Per-file facts come from the content-keyed combined cache
            // (#10071, #10063): a re-save with one edited file re-parses only
            // that file instead of every non-test source in the workspace.
            // Facts depend on the workspace root and the tsconfig alias map,
            // both carried by the cache key.
            let Some(mut file_facts) = known.get(relative).cloned().or_else(|| {
                super::extraction_cache::export_facts_cached(
                    relative,
                    source.as_str(),
                    workspace_root,
                    alias_map,
                )
            }) else {
                indexed_modules.remove(&module);
                continue;
            };
            file_facts.each_target(|target| {
                let settled = settled
                    .entry(target.clone())
                    .or_insert_with_key(|target| settled_export_target(workspace_root, target));
                target.clone_from(settled);
            });
            for (key, value) in file_facts.entries {
                entries.entry(key).or_insert_with(|| value);
            }
            for (key, local) in file_facts.value_aliases {
                value_aliases.entry(key).or_insert(local);
            }
            star_edges.extend(file_facts.star_edges);
            for (key, value) in file_facts.import_forwards {
                import_forwards.entry(key).or_insert(value);
            }
            if file_facts.prototype_writes {
                prototype_writing_modules.insert(module.clone());
            }
            for class in file_facts.rebound_classes {
                rebound_classes.insert((module.clone(), class));
            }
            class_heritage.extend(
                file_facts
                    .class_heritage
                    .into_iter()
                    .map(|fact| (relative.clone(), fact)),
            );
            commonjs_entries.extend(file_facts.commonjs_entries);
            for (from, to) in file_facts.commonjs_forwards {
                commonjs_forwards.entry(from).or_insert(to);
            }
            for (exported, local) in file_facts.commonjs_class_aliases {
                commonjs_class_aliases.insert((module.clone(), exported), local);
            }
            if let Some(class) = file_facts.named_default_class {
                commonjs_class_aliases.insert((module.clone(), "default".to_string()), class);
            }
            if file_facts.commonjs_names_complete {
                complete_commonjs_files.insert(relative.clone());
            }
            if !file_facts.commonjs_own_names.is_empty() {
                commonjs_own_names
                    .entry(module.clone())
                    .or_default()
                    .extend(file_facts.commonjs_own_names);
            }
            outbound_calls.extend(
                file_facts
                    .outbound_calls
                    .into_iter()
                    .map(|call| (relative.clone(), call)),
            );
            for (key, target) in file_facts.namespace_exports {
                namespace_exports.entry(key).or_insert(target);
            }
            for (name, members) in file_facts.enum_bindings {
                enum_bindings.insert((module.clone(), name), members);
            }
            enum_imports.insert(module.clone(), file_facts.enum_imports);
            unstable_enum_roots.extend(
                file_facts
                    .unstable_enum_roots
                    .into_iter()
                    .map(|name| (module.clone(), name)),
            );
            symbol_exports.extend(
                file_facts
                    .symbol_exports
                    .into_iter()
                    .map(|name| (module.clone(), name)),
            );
            if !file_facts.local_exports.is_empty() {
                local_exports
                    .entry(normalized_module_path(relative))
                    .or_default()
                    .extend(file_facts.local_exports);
            }
        }
        let mut index = Self {
            entries,
            value_aliases,
            star_edges,
            namespace_exports,
            local_exports,
            symbol_exports,
            modules,
            indexed_modules,
            ambiguous_modules,
            enum_bindings,
            enum_imports,
            unstable_enum_roots,
            star_sources_by_module: std::sync::OnceLock::new(),
            entry_names_by_module: std::sync::OnceLock::new(),
            class_barrel_locals: std::sync::OnceLock::new(),
            default_spy_modules: HashMap::new(),
            own_default_imports: HashMap::new(),
            outbound_calls,
            outbound_by_imported: HashMap::new(),
            rename_aliases: HashMap::new(),
            commonjs_forwards,
            commonjs_own_names,
            commonjs_class_aliases,
            complete_commonjs_files,
            import_forwards,
            class_heritage,
            prototype_writing_modules,
            rebound_classes,
        };
        index.admit_commonjs_entries(commonjs_entries);
        index.index_outbound_calls();
        index
    }

    /// Admit CommonJS named edges whose source is established to export the
    /// forwarded member: its own export, an edge of its own (a chained
    /// barrel, admitted to a fixed point), or a whole-module forward the
    /// resolver checks hop by hop. A member read off a module that never
    /// exports it is `undefined`, so it links nothing (#15284).
    fn admit_commonjs_entries(&mut self, mut pending: Vec<((String, String), (String, String))>) {
        loop {
            let before = pending.len();
            pending.retain(|(key, (member, source))| {
                let canonical = self.canonical_module(source);
                let established = self.source_exports_name(source, member)
                    || self
                        .entries
                        .contains_key(&(canonical.clone(), member.clone()))
                    || (member != "default" && self.commonjs_forwards.contains_key(&canonical));
                if established {
                    self.entries
                        .entry(key.clone())
                        .or_insert_with(|| (member.clone(), source.clone()));
                }
                !established
            });
            if pending.is_empty() || pending.len() == before {
                break;
            }
        }
    }

    /// `true` when no module's exported code calls an imported binding.
    pub(crate) fn is_empty_outbound(&self) -> bool {
        self.outbound_calls.is_empty()
    }

    /// Derive the lookup maps over `outbound_calls` and the rename exports.
    fn index_outbound_calls(&mut self) {
        self.outbound_by_imported.clear();
        for (position, (_, call)) in self.outbound_calls.iter().enumerate() {
            if let Some(imported) = call.import.imported.as_ref() {
                self.outbound_by_imported
                    .entry(imported.clone())
                    .or_default()
                    .push(position);
            }
        }
        self.rename_aliases.clear();
        for ((_, exported), (original, _)) in self.entries.iter().chain(&self.import_forwards) {
            if exported != original {
                self.rename_aliases
                    .entry(original.clone())
                    .or_default()
                    .push(exported.clone());
            }
        }
        for aliases in self.rename_aliases.values_mut() {
            aliases.sort();
            aliases.dedup();
        }
    }

    /// Exports of OTHER modules whose code reaches `owner` through an imported
    /// binding (#13592): the cross-module continuation of the bounded
    /// same-module caller chain. A test calls `normalize` (module X), which
    /// calls `decodeThing` imported from module Y; `decodeThing` is then
    /// reached through `normalize` exactly like a same-module wrapper.
    ///
    /// Each link reuses the import identity of a direct call: the importer's
    /// binding must resolve through [`Self::resolve_export`] (relative or
    /// aliased specifier, bounded re-export chain, rename exports; an
    /// ambiguous star export fails closed) to the standing-in owner's own
    /// declaration, and the importing function must bare-call the binding with
    /// every mention in scope a bare call (the shadow guard, applied when the
    /// facts were extracted). The whole chain — export edges, import edges and
    /// the owner's own same-module edges — stays within `MODULE_ENTRY_MAX_HOPS`.
    /// The modules and binding names on the chain are recorded so a test that
    /// mocks or fabricates any of them is refused per test.
    ///
    /// Fan-in is capped at [`MAX_CROSS_MODULE_ENTRIES`]: an owner more exports
    /// of other modules call than that (a shared utility) gets none, and the
    /// result says the limit was hit, so the finding keeps its earlier reading
    /// and discloses the limit instead of scanning every importer per test.
    pub(crate) fn cross_module_entries(
        &self,
        owner: &TypeScriptOwner,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> CrossModuleEntries {
        // A module value is no callable export itself: its closure entries
        // (#13592) can be imported and called, and code of another module can
        // read the value (#12950).
        let module_value = owner.owner_kind == OwnerKind::ModuleFunction;
        if self.outbound_calls.is_empty()
            || namespace_functions::member_name(owner).is_some()
            || owner.class_name.is_some()
        {
            return CrossModuleEntries::default();
        }
        struct Frame {
            stand_in: TypeScriptOwner,
            hops: usize,
            via: BTreeSet<String>,
            names: BTreeSet<String>,
            /// The chain passed a same-module closure edge (#13592), so it
            /// takes the closure bound and its entries read unknown.
            closure: bool,
            /// The stand-in is the changed value itself, so importers reach it
            /// by reading the binding, not by calling it (#12950).
            value: bool,
        }
        let owner_module = normalized_module_path(&owner.file);
        let skeleton = owner_skeleton(owner);
        let mut frontier: std::collections::VecDeque<Frame> = std::collections::VecDeque::new();
        frontier.push_back(Frame {
            stand_in: skeleton.clone(),
            hops: 0,
            via: BTreeSet::new(),
            names: BTreeSet::from([owner.name.clone()]),
            closure: module_value,
            value: module_value,
        });
        // The owner's own exported wrappers are importable too: a caller of
        // `parseQuery` reaches the owner `parseQuery` calls in its module.
        // A module value (#13592 B2) stays same-module on its call entries;
        // only its closure entries continue across importers.
        for entry in owner.module_entries.iter().filter(|entry| {
            entry.class_member.is_none()
                && entry.decorated.is_none()
                // A class member is no importable binding (#17560).
                && entry.exported_class.is_none()
                && !entry.instance_factory
                && entry.cross_module.is_none()
                // An object property entry (#18333) is no importable callable.
                && entry.object_property.is_none()
                && (!module_value || entry.closure)
        }) {
            frontier.push_back(Frame {
                stand_in: module_entry_owner(&skeleton, entry),
                hops: usize::from(entry.hops),
                via: BTreeSet::new(),
                names: BTreeSet::from([owner.name.clone(), entry.name.clone()]),
                closure: entry.closure,
                value: false,
            });
        }
        let mut best = std::collections::BTreeMap::<_, TypeScriptModuleEntry>::new();
        while let Some(frame) = frontier.pop_front() {
            let target_module = normalized_module_path(&frame.stand_in.file);
            let mut imported_names: BTreeSet<&str> = BTreeSet::from([frame.stand_in.name.as_str()]);
            if frame.stand_in.exported_as_default {
                imported_names.insert("default");
            }
            if let Some(aliases) = self.rename_aliases.get(&frame.stand_in.name) {
                imported_names.extend(aliases.iter().map(String::as_str));
            }
            // `exports.parse = require('./parse')` forwards the whole export
            // under a name (#20609).
            if frame.stand_in.commonjs_default_export
                && !frame.stand_in.class_default_export
                && let Some(aliases) = self.rename_aliases.get("default")
            {
                imported_names.extend(aliases.iter().map(String::as_str));
            }
            let candidates: BTreeSet<usize> = imported_names
                .iter()
                .filter_map(|name| self.outbound_by_imported.get(*name))
                .flatten()
                .copied()
                .collect();
            for position in candidates {
                let (file, call) = &self.outbound_calls[position];
                if call.value_read != frame.value {
                    continue;
                }
                // Same-module reach is the owner module's own entry graph.
                if normalized_module_path(file) == target_module {
                    continue;
                }
                let Some(visited) = self
                    .import_binding_reaches(
                        file,
                        &call.import,
                        &frame.stand_in,
                        alias_map,
                        workspace_root,
                    )
                    .or_else(|| {
                        // A read value (#12950) stays with ES bindings.
                        if frame.value {
                            return None;
                        }
                        self.commonjs_binding_reaches(
                            file,
                            &call.import,
                            &frame.stand_in,
                            alias_map,
                            workspace_root,
                        )
                    })
                else {
                    continue;
                };
                for exported in &call.entries {
                    let total = frame.hops + 1 + usize::from(exported.hops);
                    // A member of an exported class keys under its class, so
                    // it never collides with another class's member or a
                    // function export of the same name (#17560). A CommonJS
                    // whole export and a property of the same name are bound
                    // differently by a test, so they key apart (#20609).
                    let key = (
                        normalized_module_path(file),
                        exported.display_name(),
                        exported.commonjs_whole,
                    );
                    let bound = if frame.closure {
                        MODULE_CLOSURE_MAX_HOPS
                    } else {
                        MODULE_ENTRY_MAX_HOPS
                    };
                    if total > bound || key.0 == owner_module {
                        continue;
                    }
                    // A receiver-qualified call must not displace a plain export
                    // with the same name. Within that identity prefer a call
                    // chain over a closure chain, then the shorter chain.
                    let key = (key, call.receiver.clone());
                    if best.get(&key).is_some_and(|seen| {
                        (seen.closure, usize::from(seen.hops)) <= (frame.closure, total)
                    }) {
                        continue;
                    }
                    let mut via = frame.via.clone();
                    via.extend(visited.iter().cloned());
                    let mut names = frame.names.clone();
                    // The export name the importer binds (`decodeText` for
                    // `export { decodeThing as decodeText }`, or `default`) is
                    // the name a test spies on; a fabricated spy on it must
                    // void the chain just as one on the declaration does.
                    if let Some(imported) = &call.import.imported {
                        names.insert(imported.clone());
                    }
                    names.insert(exported.name.clone());
                    let entry = TypeScriptModuleEntry {
                        name: exported.name.clone(),
                        exported_as_default: exported.exported_as_default,
                        class_member: None,
                        decorated: None,
                        instance_factory: false,
                        instance_kind: TypeScriptInstanceKind::default(),
                        hops: u8::try_from(total).unwrap_or(u8::MAX),
                        cross_module: Some(TypeScriptCrossModuleLink {
                            file: file.clone(),
                            receiver: call.receiver.clone(),
                            via_modules: via.iter().cloned().collect(),
                            chain_names: names.iter().cloned().collect(),
                        }),
                        closure: frame.closure,
                        callback_factory: None,
                        commonjs_whole: false,
                        object_property: None,
                        exported_class: exported.exported_class.clone(),
                    };
                    // How a test binds the entry follows its own export (#20609).
                    let entry = TypeScriptModuleEntry {
                        commonjs_whole: exported.commonjs_whole,
                        ..entry
                    };
                    best.insert(key, entry.clone());
                    if best.len() > MAX_CROSS_MODULE_ENTRIES {
                        return CrossModuleEntries {
                            entries: Vec::new(),
                            over_fan_in_limit: true,
                        };
                    }
                    // A class member is no binding another module imports,
                    // so the chain ends at it (#17560).
                    if entry.exported_class.is_some() {
                        continue;
                    }
                    frontier.push_back(Frame {
                        // Only a plain export can be imported by the next module.
                        stand_in: match &call.receiver {
                            None => module_entry_owner(&skeleton, &entry),
                            Some(_) => continue,
                        },
                        hops: total,
                        via,
                        names,
                        closure: frame.closure,
                        value: false,
                    });
                }
            }
        }
        CrossModuleEntries {
            entries: best.into_values().collect(),
            over_fan_in_limit: false,
        }
    }

    /// Whether `import`, written in `importer`, binds `target`'s own
    /// declaration through the bounded re-export chain (#18359). Read only to
    /// disclose an unknown, never to relate a test.
    pub(crate) fn import_binds_owner(
        &self,
        importer: &Path,
        import: &TypeScriptImport,
        target: &TypeScriptOwner,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> bool {
        self.import_binding_reaches(importer, import, target, alias_map, workspace_root)
            .is_some()
    }

    /// The modules `import`, written in `importer`, resolves through when it
    /// binds `target`'s own declaration; `None` when it does not, or when the
    /// binding cannot be decided (namespace import, unresolved specifier,
    /// ambiguous star export, over-deep chain).
    fn import_binding_reaches(
        &self,
        importer: &Path,
        import: &TypeScriptImport,
        target: &TypeScriptOwner,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> Option<BTreeSet<String>> {
        if import.namespace || target.commonjs_whole_function {
            return None;
        }
        let imported = import.imported.as_deref()?;
        let source_module =
            normalized_relative_import_module(importer, &import.source, alias_map, workspace_root)?;
        let visited: std::cell::RefCell<BTreeSet<String>> =
            std::cell::RefCell::new(BTreeSet::new());
        let record = |module: &str| {
            visited.borrow_mut().insert(module.to_string());
            false
        };
        let mut stack = Vec::new();
        let ExportResolution::Found(found_module, found_name) =
            self.resolve_export(&source_module, imported, 0, &mut stack, &record)
        else {
            return None;
        };
        let lands_on_target = found_module == normalized_module_path(&target.file)
            && (found_name == target.name
                || (found_name == "default" && target.exported_as_default));
        lands_on_target.then(|| visited.into_inner())
    }

    /// The same-file declaration of a class with a named base (#22005).
    pub(super) fn local_class_heritage(
        &self,
        file: &Path,
        name: &str,
    ) -> Option<&super::class_heritage::ClassHeritageFact> {
        self.class_heritage
            .iter()
            .find(|(path, class)| path == file && class.name == name)
            .map(|(_, class)| class)
    }

    /// The classes that inherit `owner` (an ordinary method or getter of a
    /// class) unchanged, as [`TypeScriptInstanceKind::Subclass`] entries
    /// (#15924): `new Subclass()` then builds an instance whose `owner.name`
    /// is the owner's code.
    ///
    /// Each `extends` identifier must bind the class one step up the chain:
    /// a same-file class declaration, or an ES import that resolves through
    /// [`Self::resolve_export`] (relative or aliased specifier, bounded
    /// re-export chain; an ambiguous star export fails closed) to that
    /// class's own declaration. No class on the chain may declare, assign on
    /// `this` or otherwise be able to replace the member
    /// (`ClassHeritageFact::opaque`). Only an exported subclass is listed,
    /// but an unexported one still carries the chain to its own subclasses.
    /// The chain is bounded by [`MAX_SUBCLASS_DEPTH`] and the result by
    /// [`MAX_INHERITING_SUBCLASSES`]. Every module on a chain is recorded so
    /// a test that mocks one is refused per test.
    pub(crate) fn inheriting_subclasses(
        &self,
        owner: &TypeScriptOwner,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> Vec<TypeScriptModuleEntry> {
        let Some(class_name) = owner.class_name.as_deref() else {
            return Vec::new();
        };
        if self.class_heritage.is_empty()
            || owner.owner_kind != OwnerKind::Method
            || !matches!(
                owner.method_kind,
                TypeScriptMethodKind::Ordinary | TypeScriptMethodKind::Getter
            )
            || owner.commonjs_default_export
            || !is_safe_javascript_identifier(&owner.name)
        {
            return Vec::new();
        }
        let owner_module = normalized_module_path(&owner.file);
        // The owner's own file can replace the member on its prototype.
        if self.prototype_writing_modules.contains(&owner_module)
            || self
                .rebound_classes
                .contains(&(owner_module.clone(), class_name.to_string()))
        {
            return Vec::new();
        }
        let mut visited: BTreeSet<(String, String)> =
            BTreeSet::from([(owner_module.clone(), class_name.to_string())]);
        let mut frontier = std::collections::VecDeque::from([SubclassFrame {
            module: owner_module,
            class: class_name.to_string(),
            default_export: owner.class_default_export,
            chain: BTreeSet::new(),
            depth: 0,
        }]);
        let mut entries = Vec::new();
        while let Some(frame) = frontier.pop_front() {
            if frame.depth >= MAX_SUBCLASS_DEPTH {
                continue;
            }
            for (file, fact) in &self.class_heritage {
                let module = normalized_module_path(file);
                let key = (module.clone(), fact.name.clone());
                if fact.opaque
                    || fact.members.iter().any(|member| member == &owner.name)
                    || visited.contains(&key)
                {
                    continue;
                }
                let Some(binding_modules) =
                    self.class_extends(file, &module, fact, &frame, alias_map, workspace_root)
                else {
                    continue;
                };
                visited.insert(key);
                let mut chain = frame.chain.clone();
                chain.insert(module.clone());
                // Every module the base binding was resolved through: a mock
                // of a barrel between the two classes replaces the base.
                chain.extend(binding_modules);
                if fact.exported {
                    if entries.len() >= MAX_INHERITING_SUBCLASSES {
                        return entries;
                    }
                    entries.push(TypeScriptModuleEntry {
                        name: fact.name.clone(),
                        exported_as_default: fact.default_export,
                        class_member: None,
                        decorated: None,
                        instance_factory: true,
                        instance_kind: TypeScriptInstanceKind::Subclass,
                        hops: 0,
                        cross_module: Some(TypeScriptCrossModuleLink {
                            file: file.clone(),
                            receiver: None,
                            via_modules: chain.iter().cloned().collect(),
                            chain_names: Vec::new(),
                        }),
                        closure: false,
                        callback_factory: None,
                        commonjs_whole: false,
                        object_property: None,
                        exported_class: None,
                    });
                }
                frontier.push_back(SubclassFrame {
                    module,
                    class: fact.name.clone(),
                    default_export: fact.default_export,
                    chain,
                    depth: frame.depth + 1,
                });
            }
        }
        entries
    }

    /// When `fact`'s `extends` identifier, written in `file`, binds the class
    /// `base` stands for: every module the binding was resolved through (the
    /// import's own target and each module the bounded chain consulted),
    /// empty for a class of the same file. `None` when it binds anything
    /// else.
    fn class_extends(
        &self,
        file: &Path,
        module: &str,
        fact: &super::class_heritage::ClassHeritageFact,
        base: &SubclassFrame,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> Option<Vec<String>> {
        let imports = self.enum_imports.get(module);
        let matching: Vec<&TypeScriptImport> = imports
            .into_iter()
            .flatten()
            .filter(|import| import.local == fact.base)
            .collect();
        match matching.as_slice() {
            // No import binds the name: a class of the same file.
            [] => (imports.is_some() && module == base.module && fact.base == base.class)
                .then(Vec::new),
            [import] if !import.namespace => {
                let imported = import.imported.as_deref()?;
                let source = normalized_relative_import_module(
                    file,
                    &import.source,
                    alias_map,
                    workspace_root,
                )?;
                let consulted = std::cell::RefCell::new(vec![source.clone()]);
                let record = |candidate: &str| {
                    consulted.borrow_mut().push(candidate.to_string());
                    false
                };
                let resolution =
                    self.resolve_export(&source, imported, 0, &mut Vec::new(), &record);
                matches!(
                    resolution,
                    ExportResolution::Found(found_module, found_name)
                        if found_module == base.module
                            && (found_name == base.class
                                || (found_name == "default" && base.default_export))
                )
                .then(|| consulted.into_inner())
            }
            _ => None,
        }
    }

    /// This module's `export *` targets, sorted and de-duplicated — exactly
    /// the multiset `resolve_export_frame` and `resolve_namespace_export_hop`
    /// used to collect by scanning all of `star_edges` per frame.
    fn star_sources(&self, module: &str) -> &[String] {
        let by_module = self.star_sources_by_module.get_or_init(|| {
            let mut by_module: HashMap<String, Vec<String>> = HashMap::new();
            for (from, to) in &self.star_edges {
                by_module.entry(from.clone()).or_default().push(to.clone());
            }
            for targets in by_module.values_mut() {
                targets.sort();
                targets.dedup();
            }
            by_module
        });
        by_module.get(module).map_or(&[], Vec::as_slice)
    }

    /// The exported names `entries` records for this module, sorted and
    /// de-duplicated — the same set `enum_exported_names` used to collect by
    /// scanning every entry key per visited module.
    fn entry_names(&self, module: &str) -> &[String] {
        let by_module = self.entry_names_by_module.get_or_init(|| {
            let mut by_module: HashMap<String, Vec<String>> = HashMap::new();
            for (source, name) in self.entries.keys() {
                by_module
                    .entry(source.clone())
                    .or_default()
                    .push(name.clone());
            }
            for names in by_module.values_mut() {
                names.sort();
                names.dedup();
            }
            by_module
        });
        by_module.get(module).map_or(&[], Vec::as_slice)
    }

    /// Strict rule-15 identity, layered over the existing bounded export
    /// graph. Its terminal must be an actual enum declaration; the ordinary
    /// owner-discovery fallback for an unresolved explicit export is not proof.
    pub(crate) fn enum_member_identity(
        &self,
        file: &Path,
        path: &str,
        test: &TypeScriptTest,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> Option<(String, String, String)> {
        if test
            .mocks_in_file
            .iter()
            .any(|mock| mock.specifier() == UNRESOLVED_MOCK_SPECIFIER)
        {
            return None;
        }
        let parts: Vec<&str> = path.split('.').collect();
        let [root, ..] = parts.as_slice() else {
            return None;
        };
        let module = normalized_module_path(file);
        if self.ambiguous_modules.contains(&module) {
            return None;
        }
        // Owner.imports also carries synthetic re-export records for call
        // discovery. A re-export creates no local binding, so only the
        // actual-only imports collected from this module can anchor a root.
        let imports: &[TypeScriptImport] = if normalized_path(file) == normalized_path(&test.file) {
            &test.imports_in_file
        } else {
            self.enum_imports.get(&module)?
        };
        if self
            .unstable_enum_roots
            .contains(&(module.clone(), (*root).to_string()))
        {
            return None;
        }
        let matching: Vec<_> = imports
            .iter()
            .filter(|import| import.local == *root)
            .collect();
        let (binding_module, name, member, exported) = match matching.as_slice() {
            [] if parts.len() == 2 => (module, (*root).to_string(), parts[1], false),
            [import] => {
                let imported_module = normalized_relative_import_module(
                    file,
                    &import.source,
                    alias_map,
                    workspace_root,
                )?;
                if import.namespace && parts.len() == 3 {
                    (imported_module, parts[1].to_string(), parts[2], true)
                } else if !import.namespace && parts.len() == 2 {
                    (imported_module, import.imported.clone()?, parts[1], true)
                } else {
                    return None;
                }
            }
            _ => return None,
        };
        let mocked_modules: Vec<_> = test
            .mocks_in_file
            .iter()
            .filter_map(|mock| {
                normalized_relative_import_module(
                    &test.file,
                    mock.specifier(),
                    alias_map,
                    workspace_root,
                )
                .map(|module| self.canonical_module(&module))
            })
            .collect();
        let mocked = |module: &str| {
            mocked_modules.iter().any(|name| name == module)
                || test
                    .mocks_in_file
                    .iter()
                    .any(|mock| root_relative_mock_names_module(mock.specifier(), module))
        };
        let mut stack = Vec::new();
        let context = EnumBindingContext {
            mocked: &mocked,
            alias_map,
            workspace_root,
            check_stability: true,
        };
        let resolution = if exported {
            self.resolve_export_with_context(
                &binding_module,
                &name,
                0,
                &mut stack,
                &mocked,
                ExportLookup::Enum(&context),
            )
        } else {
            self.enum_local_binding(&binding_module, &name, 0, &mut stack, &context)
        };
        let ExportResolution::Found(module, name) = resolution else {
            return None;
        };
        let unstable_roots: Vec<String> = if normalized_path(file) == normalized_path(&test.file) {
            test.unstable_member_roots_in_file.to_vec()
        } else {
            self.unstable_enum_roots
                .iter()
                .filter(|(source, _)| source == &normalized_module_path(file))
                .map(|(_, name)| name.clone())
                .collect()
        };
        if self.enum_aliases_taint_binding(
            file,
            imports,
            &unstable_roots,
            (&module, &name),
            &context,
        ) {
            return None;
        }
        self.enum_bindings
            .get(&(module.clone(), name.clone()))?
            .iter()
            .any(|known| known == member)
            .then(|| (module, name, member.to_string()))
    }

    /// Finish an actual local binding within the same bounded export walk.
    /// Imported-local re-exports share its hop count and cycle stack.
    fn enum_local_binding(
        &self,
        module: &str,
        name: &str,
        hops: usize,
        stack: &mut Vec<(String, String)>,
        context: &EnumBindingContext<'_>,
    ) -> ExportResolution {
        let module = self.canonical_module(module);
        if (context.mocked)(&module)
            || self.ambiguous_modules.contains(&module)
            || (context.check_stability
                && self
                    .unstable_enum_roots
                    .contains(&(module.clone(), name.to_string())))
        {
            return ExportResolution::Unknown;
        }
        if self
            .enum_bindings
            .contains_key(&(module.clone(), name.to_string()))
        {
            return ExportResolution::Found(module, name.to_string());
        }
        let Some(imports) = self.enum_imports.get(&module) else {
            return ExportResolution::NotFound;
        };
        let matching: Vec<_> = imports
            .iter()
            .filter(|import| import.local == name)
            .collect();
        let [import] = matching.as_slice() else {
            return ExportResolution::NotFound;
        };
        let Some(imported) = import.imported.as_deref().filter(|_| !import.namespace) else {
            return ExportResolution::Unknown;
        };
        if hops >= MAX_REEXPORT_HOPS {
            return ExportResolution::Unknown;
        }
        let Some(source) = normalized_relative_import_module(
            Path::new(&format!("{module}.ts")),
            &import.source,
            context.alias_map,
            context.workspace_root,
        ) else {
            return ExportResolution::Unknown;
        };
        self.resolve_export_with_context(
            &source,
            imported,
            hops + 1,
            stack,
            context.mocked,
            ExportLookup::Enum(context),
        )
    }

    /// Compare unsafe imported aliases through the same strict graph, while
    /// temporarily ignoring stability. This identifies which declaration a
    /// known mutation/escape taints; it never supplies witness credit.
    fn enum_aliases_taint_binding(
        &self,
        file: &Path,
        imports: &[TypeScriptImport],
        unstable_roots: &[String],
        desired: (&str, &str),
        context: &EnumBindingContext<'_>,
    ) -> bool {
        let raw_context = EnumBindingContext {
            check_stability: false,
            ..*context
        };
        imports
            .iter()
            .filter(|import| unstable_roots.contains(&import.local))
            .any(|import| {
                let Some(module) = normalized_relative_import_module(
                    file,
                    &import.source,
                    context.alias_map,
                    context.workspace_root,
                ) else {
                    // This comparison propagates taint only among observed
                    // in-repository enum declarations. An unresolved import
                    // cannot itself establish the ordinary witness identity.
                    return false;
                };
                let names: HashSet<&str> = if import.namespace {
                    self.enum_exported_names(&module)
                } else {
                    import.imported.as_deref().into_iter().collect()
                };
                names.into_iter().any(|name| {
                    match self.resolve_export_with_context(
                        &module,
                        name,
                        0,
                        &mut Vec::new(),
                        context.mocked,
                        ExportLookup::Enum(&raw_context),
                    ) {
                        ExportResolution::Found(module, name) => {
                            module == desired.0 && name == desired.1
                        }
                        ExportResolution::Unknown => true,
                        ExportResolution::NotFound => false,
                    }
                })
            })
    }

    /// Names only, limited to this namespace's existing export/star graph.
    /// The strict resolver still establishes their declaration identities.
    fn enum_exported_names(&self, module: &str) -> HashSet<&str> {
        let mut names = HashSet::new();
        let mut pending = vec![(self.canonical_module(module), 0usize)];
        let mut visited = HashMap::new();
        while let Some((module, hops)) = pending.pop() {
            if visited
                .get(&module)
                .is_some_and(|previous| *previous <= hops)
            {
                continue;
            }
            visited.insert(module.clone(), hops);
            if let Some(exports) = self.local_exports.get(&module) {
                names.extend(exports.iter().map(String::as_str));
            }
            names.extend(self.entry_names(&module).iter().map(String::as_str));
            if hops < MAX_REEXPORT_HOPS {
                pending.extend(
                    self.star_sources(&module)
                        .iter()
                        .map(|target| (self.canonical_module(target), hops + 1)),
                );
            }
        }
        names
    }

    /// Map each declaration name to every exported name that resolves to it
    /// through the bounded re-export graph (#10028). An owner named `foo` can
    /// be imported — and thus credited — through any export name whose chain
    /// lands on a `foo` declaration, so the relation index widens an owner's
    /// name candidates with these aliases. Keyed by name only: owners sharing
    /// a declaration name receive the union of their exposure aliases, which
    /// is sound because the index is a pre-filter and every identity guard
    /// still runs on each candidate.
    pub(crate) fn exposed_names_by_owner(&self) -> HashMap<String, HashSet<String>> {
        let mut candidates: HashSet<(String, String)> = HashSet::new();
        for (module, names) in &self.local_exports {
            for name in names {
                candidates.insert((module.clone(), name.clone()));
            }
        }
        for (module, exported) in self.entries.keys() {
            candidates.insert((module.clone(), exported.clone()));
        }
        // A star edge forwards every named export of its source; enumerate
        // those (already bounded by MAX_REEXPORT_HOPS) so a barrel-only
        // export still reaches its declaration.
        for (module, source) in &self.star_edges {
            for name in self.enum_exported_names(source) {
                candidates.insert((module.clone(), name.to_string()));
            }
        }
        let mut exposed: HashMap<String, HashSet<String>> = HashMap::new();
        for (module, name) in candidates {
            let mut stack = Vec::new();
            if let ExportResolution::Found(_, local_name) =
                self.resolve_export(&module, &name, 0, &mut stack, &|_| false)
            {
                exposed.entry(local_name).or_default().insert(name);
            }
        }
        exposed
    }

    /// Whether `source` exports `name` itself: its whole value (`default`), an
    /// ES declaration export, or a CommonJS `exports.NAME` write (#15284).
    /// `require()` of an ES module returns its namespace object, not the
    /// default export, so the whole value of a module with ES exports and no
    /// CommonJS writes is never the default declaration.
    fn source_exports_name(&self, source: &str, name: &str) -> bool {
        let canonical = self.canonical_module(source);
        let es_names = self.local_exports.get(&canonical);
        let commonjs_names = self.commonjs_own_names.get(&canonical);
        if name == "default" {
            return es_names.is_none_or(HashSet::is_empty) || commonjs_names.is_some();
        }
        [es_names, commonjs_names]
            .into_iter()
            .any(|names| names.is_some_and(|names| names.contains(name)))
    }

    /// Resolve a normalized module specifier path to the workspace module it
    /// names. A file module (`src.ts` → `src`) wins; otherwise a directory
    /// with an index file (`src/index.ts` → `src/index`) is used. When
    /// neither is known the path is returned unchanged (it then matches no
    /// indexed module and nothing is credited through it).
    fn canonical_module(&self, module: &str) -> String {
        if self.modules.contains(module) {
            return module.to_string();
        }
        let index_module = if module.is_empty() {
            "index".to_string()
        } else {
            format!("{module}/index")
        };
        if self.modules.contains(&index_module) {
            return index_module;
        }
        module.to_string()
    }

    /// The locals under which a named import of the test file takes `owner`,
    /// from its own module or through re-exports (#23101).
    pub(super) fn named_import_locals(
        &self,
        test: &TypeScriptTest,
        owner: &TypeScriptOwner,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> Vec<String> {
        let owner_module = normalized_module_path(&owner.file);
        let imports = test
            .imports_in_file
            .iter()
            .filter(|import| !import.namespace);
        imports
            .filter(|import| {
                let module = normalized_relative_import_module(
                    &test.file,
                    &import.source,
                    alias_map,
                    workspace_root,
                );
                let found = module
                    .zip(import.imported.as_deref())
                    .map(|(module, name)| {
                        self.resolve_export(&module, name, 0, &mut Vec::new(), &|_| false)
                    });
                matches!(found, Some(ExportResolution::Found(file, name))
                    if file == owner_module && name == owner.name)
            })
            .map(|import| import.local.clone())
            .collect()
    }

    /// Resolve `name` as exported by `module` through the bounded re-export
    /// graph. `stack` holds the `(module, name)` pairs being resolved on the
    /// current path (cycle guard).
    fn resolve_export(
        &self,
        module: &str,
        name: &str,
        hops: usize,
        stack: &mut Vec<(String, String)>,
        mocked: &dyn Fn(&str) -> bool,
    ) -> ExportResolution {
        self.resolve_export_with_context(module, name, hops, stack, mocked, ExportLookup::Owner)
    }

    /// [`Self::resolve_export_binding`], then a value alias (#17395) maps to
    /// the module binding it re-exports. Mapping only the finished result
    /// keeps `export const M = local` a distinct binding inside star
    /// ambiguity checks, as ECMAScript resolution does.
    fn resolve_export_with_context(
        &self,
        module: &str,
        name: &str,
        hops: usize,
        stack: &mut Vec<(String, String)>,
        mocked: &dyn Fn(&str) -> bool,
        lookup: ExportLookup<'_>,
    ) -> ExportResolution {
        match self.resolve_export_binding(module, name, hops, stack, mocked, lookup) {
            ExportResolution::Found(target_module, target_name) => {
                let key = (target_module, target_name);
                match self.value_aliases.get(&key) {
                    Some(local) => ExportResolution::Found(key.0, local.clone()),
                    None => ExportResolution::Found(key.0, key.1),
                }
            }
            resolution => resolution,
        }
    }

    fn resolve_export_binding(
        &self,
        module: &str,
        name: &str,
        hops: usize,
        stack: &mut Vec<(String, String)>,
        mocked: &dyn Fn(&str) -> bool,
        lookup: ExportLookup<'_>,
    ) -> ExportResolution {
        let enum_context = lookup.enum_context();
        let module = self.canonical_module(module);
        if !self.indexed_modules.contains(&module) {
            // Unknown is contagious across star siblings; NotFound would
            // falsely make a known sibling's binding unique on a partial index.
            return ExportResolution::Unknown;
        }
        if mocked(&module)
            || (!matches!(lookup, ExportLookup::Owner) && self.ambiguous_modules.contains(&module))
            || (enum_context.is_some_and(|context| context.check_stability)
                && self
                    .unstable_enum_roots
                    .contains(&(module.clone(), name.to_string())))
        {
            // A mocked barrel or intermediate module replaces every binding
            // it forwards, so the chain no longer reaches the owner.
            return ExportResolution::Unknown;
        }
        let frame = (module.clone(), name.to_string());
        if stack.contains(&frame) {
            // A re-export cycle contributes no binding (ECMAScript
            // ResolveExport returns null for a revisited pair).
            return ExportResolution::NotFound;
        }
        stack.push(frame);
        let mut resolution = self.resolve_export_frame(&module, name, hops, stack, mocked, lookup);
        if let (Some(context), ExportResolution::Found(target_module, target_name)) =
            (enum_context, &resolution)
            && context.check_stability
        {
            let unsafe_roots: Vec<_> = self
                .unstable_enum_roots
                .iter()
                .filter(|(source, _)| source == &module)
                .map(|(_, name)| name.clone())
                .collect();
            if let Some(imports) = self.enum_imports.get(&module)
                && self.enum_aliases_taint_binding(
                    Path::new(&format!("{module}.ts")),
                    imports,
                    &unsafe_roots,
                    (target_module, target_name),
                    context,
                )
            {
                resolution = ExportResolution::Unknown;
            }
        }
        stack.pop();
        resolution
    }

    fn resolve_export_frame(
        &self,
        module: &str,
        name: &str,
        hops: usize,
        stack: &mut Vec<(String, String)>,
        mocked: &dyn Fn(&str) -> bool,
        lookup: ExportLookup<'_>,
    ) -> ExportResolution {
        let enum_context = lookup.enum_context();
        // Import-then-export (#15922): the exported name is the import
        // binding, so it resolves in the imported module like an explicit
        // `export { N as name } from`. Checked before the module's own
        // names: the same statement also records `name` as a local export
        // (or a self-hop rename). The enum walk keeps its own import
        // follower (`enum_local_binding`).
        if enum_context.is_none()
            && let Some((original, source)) = self
                .import_forwards
                .get(&(module.to_string(), name.to_string()))
        {
            if hops >= MAX_REEXPORT_HOPS {
                return ExportResolution::Unknown;
            }
            return match self.resolve_export_binding(
                source,
                original,
                hops + 1,
                stack,
                mocked,
                lookup,
            ) {
                // The import asserts the source exports the name.
                ExportResolution::NotFound if matches!(lookup, ExportLookup::Owner) => {
                    ExportResolution::Found(self.canonical_module(source), original.clone())
                }
                ExportResolution::NotFound if matches!(lookup, ExportLookup::DeclaredDefault) => {
                    ExportResolution::Unknown
                }
                resolved => resolved,
            };
        }
        if let Some((original, source)) = self.entries.get(&(module.to_string(), name.to_string()))
        {
            if source == module {
                // Own rename export `export { local as name }` (#4104-B).
                if let Some(context) = enum_context {
                    return self.enum_local_binding(module, original, hops, stack, context);
                }
                return ExportResolution::Found(module.to_string(), original.clone());
            }
            if hops >= MAX_REEXPORT_HOPS {
                return ExportResolution::Unknown;
            }
            return match self.resolve_export_binding(
                source,
                original,
                hops + 1,
                stack,
                mocked,
                lookup,
            ) {
                // An explicit `export { N } from './A'` asserts that A
                // exports N; when A records no deeper fact for it, A's own
                // binding is the named target.
                ExportResolution::NotFound if matches!(lookup, ExportLookup::Owner) => {
                    ExportResolution::Found(self.canonical_module(source), original.clone())
                }
                ExportResolution::NotFound if matches!(lookup, ExportLookup::DeclaredDefault) => {
                    ExportResolution::Unknown
                }
                resolved => resolved,
            };
        }
        if self
            .local_exports
            .get(module)
            .is_some_and(|names| names.contains(name))
        {
            if let Some(context) = enum_context {
                return self.enum_local_binding(module, name, hops, stack, context);
            }
            return ExportResolution::Found(module.to_string(), name.to_string());
        }
        // `module.exports = require('./source')`: the barrel's exports ARE the
        // source's, the whole value (`default`) included (#15284).
        if let Some(source) = self.commonjs_forwards.get(module) {
            if hops >= MAX_REEXPORT_HOPS {
                return ExportResolution::Unknown;
            }
            // The whole value of an ES source is its namespace object, never
            // its default declaration.
            if name == "default" && !self.source_exports_name(source, name) {
                return ExportResolution::NotFound;
            }
            return match self.resolve_export_binding(source, name, hops + 1, stack, mocked, lookup)
            {
                // The forward asserts the source's `module.exports` is this
                // module's: an unrecorded name is the source's own binding
                // only when the source exports it (the whole value, an ES
                // declaration export, or a CommonJS `exports.NAME` write).
                // A declaration the source never exports is `undefined`.
                ExportResolution::NotFound
                    if enum_context.is_none() && self.source_exports_name(source, name) =>
                {
                    ExportResolution::Found(self.canonical_module(source), name.to_string())
                }
                resolved => resolved,
            };
        }
        // `export *` never forwards the default export.
        if name == "default" {
            return ExportResolution::NotFound;
        }
        let star_sources = self.star_sources(module);
        if star_sources.is_empty() {
            return ExportResolution::NotFound;
        }
        if hops >= MAX_REEXPORT_HOPS {
            return ExportResolution::Unknown;
        }
        let mut found: Option<(String, String)> = None;
        for star_source in star_sources {
            match self.resolve_export_binding(star_source, name, hops + 1, stack, mocked, lookup) {
                ExportResolution::NotFound => {}
                ExportResolution::Unknown => return ExportResolution::Unknown,
                ExportResolution::Found(target_module, target_name) => {
                    let target = (target_module, target_name);
                    match &found {
                        None => found = Some(target),
                        Some(existing) if existing == &target => {}
                        // Two star sources export the same name with
                        // different bindings: ambiguous, not forwarded.
                        Some(_) => return ExportResolution::Unknown,
                    }
                }
            }
        }
        match found {
            Some((target_module, target_name)) => {
                ExportResolution::Found(target_module, target_name)
            }
            None => ExportResolution::NotFound,
        }
    }

    /// A same-named member of the declaring ES module must actually export
    /// this callable. A private function, a class method or a forwarded name
    /// does not become that member just because the module path matches.
    pub(super) fn direct_named_callable_export(
        &self,
        owner: &TypeScriptOwner,
        test: &TypeScriptTest,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> bool {
        if !import_of_owner_name_reaches_declaration(&owner.name, owner)
            || !matches!(
                owner.owner_kind,
                OwnerKind::Function | OwnerKind::ArrowFunction | OwnerKind::Component
            )
        {
            return false;
        }
        let module = normalized_module_path(&owner.file);
        let Some(mocks) = self.mocked_module_names(test, alias_map, workspace_root) else {
            return false;
        };
        !self.ambiguous_modules.contains(&module)
            && matches!(
                self.resolve_export(&module, &owner.name, 0, &mut Vec::new(), &|m| mock_names_module(test, &mocks, m)),
                ExportResolution::Found(target, name) if target == module && name == owner.name
            )
    }

    /// Return whether `test` importing `imported_name` from `import_source`
    /// reaches `owner` through the bounded re-export chain (or through a
    /// directory specifier that resolves to the owner's `index` module). A
    /// mock of any module on the chain breaks it.
    pub(super) fn resolve_to_owner(
        &self,
        test: &TypeScriptTest,
        import_source: &str,
        imported_name: &str,
        owner: &TypeScriptOwner,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> bool {
        // Resolve the import source to a normalized module path.
        let Some(import_module) =
            normalized_relative_import_module(&test.file, import_source, alias_map, workspace_root)
        else {
            return false;
        };
        let owner_module = normalized_module_path(&owner.file);
        // Default imports only gain a barrel relation across distinct modules.
        // A direct import (including a directory index) keeps its own rules.
        if imported_name == "default" && self.canonical_module(&import_module) == owner_module {
            return false;
        }
        // The import names the owner module directly. A plain same-name
        // import is owned by the direct/imported-call relations (with their
        // own identity guards); only an owner-file RENAME export
        // (`export { ownerName as alias }`) needs the index here, because the
        // test imports `alias`, not the owner name (#4104-B).
        if import_module == owner_module {
            let key = (import_module, imported_name.to_string());
            // `export const alias = ownerName` gives the owner a second name
            // just as the rename does (#21415).
            if self
                .value_aliases
                .get(&key)
                .is_some_and(|local| *local == owner.name)
            {
                return true;
            }
            let Some((original_name, source_module)) = self.entries.get(&key) else {
                return false;
            };
            return source_module == &owner_module && original_name == &owner.name;
        }
        let Some(mocked_modules) = self.mocked_module_names(test, alias_map, workspace_root) else {
            return false;
        };
        let mocked = |module: &str| mock_names_module(test, &mocked_modules, module);
        let mut stack = Vec::new();
        // Default imports need an observed export at the end of the chain.
        // An explicit forwarding clause can request a name its source never exports.
        let lookup = if imported_name == "default" {
            ExportLookup::DeclaredDefault
        } else {
            ExportLookup::Owner
        };
        let ExportResolution::Found(target_module, target_name) = self.resolve_export_with_context(
            &import_module,
            imported_name,
            0,
            &mut stack,
            &mocked,
            lookup,
        ) else {
            return false;
        };
        // The chain must land on the owner's file and the owner's name.
        // `export { default as X } from './owner'` lands on `default`; it
        // resolves to THIS owner exactly when the owner is the owner module's
        // default export (#4103 under-credit).
        lands_on_owner(&target_module, &target_name, &owner_module, owner)
    }

    /// Whether a CommonJS `require(<barrel>)` namespace import (`const qs =
    /// require('../lib')`) reaches `owner` through the barrel's CommonJS
    /// re-exports (#15284): a call of the whole value (`qs(...)`, the
    /// barrel's `module.exports = require('./owner')`) or of a member the
    /// barrel forwards (`qs.parse(...)`). The shadow, mock and mutation
    /// guards match the named-import arm.
    fn require_namespace_reaches_owner(
        &self,
        test: &TypeScriptTest,
        import: &TypeScriptImport,
        owner: &TypeScriptOwner,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> bool {
        if !import.namespace || import.imported.as_deref() != Some("default") {
            return false;
        }
        let local = &import.local;
        if local_identifier_declared_in_test_body(&test.body_text, local)
            || enclosing_scope_shadows(test, local)
            || test.written_locals_in_file.contains(local)
            || namespace_member_replaced(&test.body_text, local)
        {
            return false;
        }
        let Some(import_module) = normalized_relative_import_module(
            &test.file,
            &import.source,
            alias_map,
            workspace_root,
        ) else {
            return false;
        };
        let owner_module = normalized_module_path(&owner.file);
        if self.canonical_module(&import_module) == owner_module {
            return false;
        }
        let Some(mocked_modules) = self.mocked_module_names(test, alias_map, workspace_root) else {
            return false;
        };
        let mocked = |module: &str| mock_names_module(test, &mocked_modules, module);
        let lands = |name: &str| {
            matches!(
                self.resolve_export(&import_module, name, 0, &mut Vec::new(), &mocked),
                ExportResolution::Found(target_module, target_name)
                    if lands_on_owner(&target_module, &target_name, &owner_module, owner)
            )
        };
        if contains_call_name(&test.body_text, local) && lands("default") {
            return true;
        }
        let canonical = self.canonical_module(&import_module);
        self.entry_names(&canonical)
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(owner.name.as_str()))
            .any(|member| {
                member != "default"
                    && contains_member_call_name(&test.body_text, local, member)
                    && lands(member)
            })
    }

    /// Canonical modules the test mocks; `None` when a mock specifier could
    /// not be resolved, which makes every chain undecidable.
    fn mocked_module_names(
        &self,
        test: &TypeScriptTest,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> Option<Vec<String>> {
        if test
            .mocks_in_file
            .iter()
            .any(|mock| mock.specifier() == UNRESOLVED_MOCK_SPECIFIER)
        {
            return None;
        }
        Some(
            test.mocks_in_file
                .iter()
                .filter_map(|mock| {
                    normalized_relative_import_module(
                        &test.file,
                        mock.specifier(),
                        alias_map,
                        workspace_root,
                    )
                })
                .map(|module| self.canonical_module(&module))
                .collect(),
        )
    }

    /// Resolve `name`, exported by `module`, to the module whose namespace
    /// object it binds (`export * as name from './source'`), through the same
    /// bounded graph a named export follows: a named re-export of the
    /// namespace name, then star sources. A module that also exports `name`
    /// from its own declarations, two star sources that disagree, a mocked
    /// module, a cycle or an over-deep chain all resolve to `None`.
    fn resolve_namespace_export(
        &self,
        module: &str,
        name: &str,
        hops: usize,
        stack: &mut Vec<(String, String)>,
        mocked: &dyn Fn(&str) -> bool,
    ) -> Option<String> {
        let module = self.canonical_module(module);
        if mocked(&module) || hops > MAX_REEXPORT_HOPS {
            return None;
        }
        let frame = (module.clone(), name.to_string());
        if stack.contains(&frame) {
            return None;
        }
        if let Some(target) = self.namespace_exports.get(&frame) {
            return Some(self.canonical_module(target));
        }
        // A namespace re-exported again by import-then-export (#15922).
        if let Some((original, source)) = self.import_forwards.get(&frame) {
            stack.push(frame);
            let resolved = self.resolve_namespace_export(source, original, hops + 1, stack, mocked);
            stack.pop();
            return resolved;
        }
        if self
            .local_exports
            .get(&module)
            .is_some_and(|names| names.contains(name))
        {
            return None;
        }
        stack.push(frame.clone());
        let resolved = self.resolve_namespace_export_hop(&module, name, hops, stack, mocked);
        stack.pop();
        resolved
    }

    fn resolve_namespace_export_hop(
        &self,
        module: &str,
        name: &str,
        hops: usize,
        stack: &mut Vec<(String, String)>,
        mocked: &dyn Fn(&str) -> bool,
    ) -> Option<String> {
        if let Some((original, source)) = self.entries.get(&(module.to_string(), name.to_string()))
        {
            if source == module {
                return None;
            }
            return self.resolve_namespace_export(source, original, hops + 1, stack, mocked);
        }
        if name == "default" {
            return None;
        }
        let mut found: Option<String> = None;
        for star_source in self.star_sources(module) {
            // Another star source that exports `name` as an ordinary binding
            // makes the name ambiguous, whichever source binds a namespace.
            if !matches!(
                self.resolve_export(star_source, name, hops + 1, &mut stack.clone(), mocked),
                ExportResolution::NotFound
            ) {
                return None;
            }
            match self.resolve_namespace_export(star_source, name, hops + 1, stack, mocked) {
                None => {}
                Some(target) => match &found {
                    None => found = Some(target),
                    Some(existing) if *existing == target => {}
                    Some(_) => return None,
                },
            }
        }
        found
    }

    /// Apply [`Self::with_namespace_reexport_imports`] to every test, one
    /// rewritten list per file's shared import list.
    pub(crate) fn rewrite_namespace_reexport_imports(
        &self,
        tests: &mut [TypeScriptTest],
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) {
        if self.namespace_exports.is_empty() {
            return;
        }
        let mut rewritten: HashMap<*const Vec<TypeScriptImport>, Option<Shared<TypeScriptImport>>> =
            HashMap::new();
        for test in tests {
            let imports = rewritten
                .entry(test.imports_in_file.identity())
                .or_insert_with(|| {
                    self.with_namespace_reexport_imports(test, alias_map, workspace_root)
                        .map(Shared::from)
                });
            if let Some(imports) = imports {
                test.imports_in_file = imports.clone();
            }
        }
    }

    /// The test's imports with each named import of a namespace re-export
    /// (`import { units } from './barrel'` where the barrel has `export * as
    /// units from './units'`) replaced by the namespace import of the target
    /// module it stands for, so every namespace-receiver rule (`units.f(...)`
    /// reach, identity, observation) reads it as `import * as units from
    /// './units'`. `None` when no import changes. A mocked module on the
    /// chain, a mock the test cannot resolve, an ambiguous or over-deep chain
    /// all leave the import as written.
    pub(crate) fn with_namespace_reexport_imports(
        &self,
        test: &TypeScriptTest,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> Option<Vec<TypeScriptImport>> {
        if self.namespace_exports.is_empty() {
            return None;
        }
        let mocked_modules = self.mocked_module_names(test, alias_map, workspace_root)?;
        let mocked = |module: &str| mock_names_module(test, &mocked_modules, module);
        let mut changed = false;
        let imports: Vec<TypeScriptImport> = test
            .imports_in_file
            .iter()
            .map(|import| {
                let namespace_target = (!import.namespace)
                    .then_some(import.imported.as_deref())
                    .flatten()
                    .filter(|imported| *imported != "default")
                    .and_then(|imported| {
                        let module = normalized_relative_import_module(
                            &test.file,
                            &import.source,
                            alias_map,
                            workspace_root,
                        )?;
                        self.resolve_namespace_export(
                            &module,
                            imported,
                            0,
                            &mut Vec::new(),
                            &mocked,
                        )
                    });
                match namespace_target {
                    Some(target) if !mocked(&target) => {
                        changed = true;
                        TypeScriptImport {
                            source: relative_module_specifier(&test.file, &target),
                            imported: Some(NAMESPACE_REEXPORT_IMPORTED.to_string()),
                            local: import.local.clone(),
                            namespace: true,
                        }
                    }
                    _ => import.clone(),
                }
            })
            .collect();
        changed.then_some(imports)
    }

    /// Resolve, for every test file, the members it calls on an ES namespace
    /// import of a barrel (`import * as lib from '../src'; lib.f()`) to the
    /// declaration each one binds (#15923). A member name is the exported
    /// name, so it follows the bounded chain a named import follows.
    ///
    /// Fail closed: the namespace local must be used, across the whole file,
    /// only as a member receiver that is never written (so it is never
    /// shadowed, stubbed, spied on, destructured, spread or passed anywhere),
    /// no mock specifier may be unresolved, and a mocked module on the chain,
    /// an ambiguous, cyclic or over-deep chain records nothing. A namespace
    /// of the declaring module itself is the direct-import rules' subject
    /// and is not recorded.
    pub(crate) fn record_barrel_namespace_members(
        &self,
        tests: &mut [TypeScriptTest],
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) {
        if self.entries.is_empty()
            && self.star_edges.is_empty()
            && self.import_forwards.is_empty()
            && self.commonjs_forwards.is_empty()
            && self.namespace_exports.is_empty()
        {
            return;
        }
        let mut resolved: HashMap<
            *const Vec<TypeScriptImport>,
            Shared<TypeScriptBarrelNamespaceMember>,
        > = HashMap::new();
        for test in tests {
            if test.namespace_member_calls_in_file().next().is_none() {
                continue;
            }
            let members = resolved
                .entry(test.imports_in_file.identity())
                .or_insert_with(|| {
                    Shared::from(self.barrel_namespace_members(test, alias_map, workspace_root))
                });
            if !members.is_empty() {
                test.barrel_namespace_members_in_file = members.clone();
            }
        }
    }

    fn barrel_namespace_members(
        &self,
        test: &TypeScriptTest,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> Vec<TypeScriptBarrelNamespaceMember> {
        let Some(mocked_modules) = self.mocked_module_names(test, alias_map, workspace_root) else {
            return Vec::new();
        };
        let mocked = |module: &str| mock_names_module(test, &mocked_modules, module);
        // A spy or stub anywhere in the file that names the member may have
        // reached the barrel's object through another binding of it (a
        // second namespace import, a `require`).
        let replaced = |name: &str| {
            test.member_replacements_in_file.iter().any(|replaced| {
                replaced == name || replaced == super::tests_extract::MEMBER_REPLACEMENT_ANY
            })
        };
        let mut members = Vec::new();
        for import in test
            .imports_in_file
            .iter()
            .filter(|import| import.namespace && import.imported.is_none())
        {
            let Some(module) = normalized_relative_import_module(
                &test.file,
                &import.source,
                alias_map,
                workspace_root,
            ) else {
                continue;
            };
            let barrel = self.canonical_module(&module);
            for (local, member) in test.namespace_member_calls_in_file() {
                if *local != import.local {
                    continue;
                }
                // A dotted member is a call through `export * as ns` links
                // (`z.core.util.fn()`, #18086): every link but the last must
                // resolve to a namespace re-export, the last is the export.
                let segments: Vec<&str> = member.split('.').collect();
                let Some((last, links)) = segments.split_last() else {
                    continue;
                };
                if segments
                    .iter()
                    .any(|segment| *segment == "default" || segment.is_empty() || replaced(segment))
                {
                    continue;
                }
                let mut from = module.clone();
                let mut broken = false;
                for link in links {
                    match self.resolve_namespace_export(&from, link, 0, &mut Vec::new(), &mocked) {
                        Some(next) => from = next,
                        None => {
                            broken = true;
                            break;
                        }
                    }
                }
                if broken {
                    continue;
                }
                let ExportResolution::Found(target_module, target_name) =
                    self.resolve_export(&from, last, 0, &mut Vec::new(), &mocked)
                else {
                    continue;
                };
                if target_module != barrel && !mocked(&target_module) {
                    members.push(TypeScriptBarrelNamespaceMember {
                        local: local.clone(),
                        member: member.clone(),
                        module: target_module,
                        name: target_name,
                    });
                }
            }
        }
        members
    }

    /// Record, for every test file, the modules each of its bindings reaches
    /// only through a barrel (#14083 A4), so RIPR-SPEC-0243 rule 5 counts
    /// `import { extend } from '../src'` (where `src/index` has `export *
    /// from './utils'`) as a second binding of `src/utils`, exactly as it
    /// counts `import { extend } from '../src/utils'`.
    ///
    /// A named import reaches the module its name resolves to. A namespace
    /// import, a `require()` binding and a dynamic load reach every module the
    /// barrel re-exports from. A chain the index cannot decide (ambiguous,
    /// cyclic or over-deep) reaches every module it could, so the record can
    /// only over-withhold. Mocks are ignored for the same reason.
    pub(crate) fn record_barrel_reached_modules(
        &self,
        tests: &mut [TypeScriptTest],
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) {
        if self.entries.is_empty()
            && self.star_edges.is_empty()
            && self.import_forwards.is_empty()
            && self.commonjs_forwards.is_empty()
            && self.namespace_exports.is_empty()
        {
            return;
        }
        let mut resolved: HashMap<*const Vec<TypeScriptImport>, Shared<TypeScriptBarrelReach>> =
            HashMap::new();
        for test in tests {
            let reached = resolved
                .entry(test.imports_in_file.identity())
                .or_insert_with(|| {
                    Shared::from(self.barrel_reached_modules(test, alias_map, workspace_root))
                });
            if !reached.is_empty() {
                test.barrel_reached_modules_in_file = reached.clone();
            }
        }
    }

    fn barrel_reached_modules(
        &self,
        test: &TypeScriptTest,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> Vec<TypeScriptBarrelReach> {
        let not_mocked = |_: &str| false;
        let resolve = |source: &str| {
            normalized_relative_import_module(&test.file, source, alias_map, workspace_root)
                .map(|module| self.canonical_module(&module))
        };
        let mut reached = Vec::new();
        let mut push =
            |local: Option<&str>, barrel: &str, modules: BTreeSet<String>| {
                reached.extend(modules.into_iter().filter(|module| module != barrel).map(
                    |module| TypeScriptBarrelReach {
                        local: local.map(str::to_string),
                        module,
                    },
                ));
            };
        for import in test.imports_in_file.iter() {
            let Some(barrel) = resolve(&import.source) else {
                continue;
            };
            let named = (!import.namespace)
                .then_some(import.imported.as_deref())
                .flatten();
            let modules = match named {
                Some(name) => {
                    match self.resolve_export(&barrel, name, 0, &mut Vec::new(), &not_mocked) {
                        ExportResolution::Found(module, _) => BTreeSet::from([module]),
                        ExportResolution::NotFound => BTreeSet::new(),
                        ExportResolution::Unknown => self.reexported_modules(&barrel),
                    }
                }
                None => self.reexported_modules(&barrel),
            };
            push(Some(import.local.as_str()), &barrel, modules);
        }
        for specifier in test.dynamic_load_specifiers_in_file.iter() {
            if let Some(barrel) = resolve(specifier) {
                let modules = self.reexported_modules(&barrel);
                push(None, &barrel, modules);
            }
        }
        reached
    }

    /// Whether the module `specifier` loads in `importer` is, or re-exports
    /// from, `owner_file` (#21857). A package or path alias is not resolved
    /// here: it may be the owner's module when it starts like an alias or its
    /// last segment is the owner's file or folder name.
    pub(super) fn module_may_hold_owner(
        &self,
        importer: &Path,
        specifier: &str,
        owner_file: &Path,
    ) -> bool {
        if is_relative_specifier(specifier) {
            let owner = self.canonical_module(&normalized_module_path(owner_file));
            return normalized_relative_import_module(importer, specifier, None, None)
                .is_none_or(|module| self.reexported_modules(&module).contains(&owner));
        }
        let last = specifier.rsplit('/').next().unwrap_or(specifier);
        let last = last.split('.').next().unwrap_or(last);
        let folder = owner_file.parent().and_then(Path::file_name);
        !specifier.starts_with("node:")
            && (specifier.starts_with(['#', '~', '/'])
                || specifier.starts_with("@/")
                || [owner_file.file_stem(), folder]
                    .into_iter()
                    .flatten()
                    .any(|name| name.to_str().is_some_and(|name| name == last)))
    }

    /// Every module `module`'s re-exports can bind a name from, followed
    /// through each kind of re-export edge, `module` itself included. Unlike
    /// name resolution the walk is not cut at [`MAX_REEXPORT_HOPS`]: a module
    /// it stopped short of would under-withhold. The seen set ends it.
    fn reexported_modules(&self, module: &str) -> BTreeSet<String> {
        let mut seen = BTreeSet::from([self.canonical_module(module)]);
        let mut frontier: Vec<String> = seen.iter().cloned().collect();
        while let Some(current) = frontier.pop() {
            let mut next: Vec<&String> = self.star_sources(&current).iter().collect();
            next.extend(self.entry_names(&current).iter().filter_map(|name| {
                self.entries
                    .get(&(current.clone(), name.clone()))
                    .map(|(_, source)| source)
            }));
            next.extend(
                self.import_forwards
                    .iter()
                    .filter(|((from, _), _)| *from == current)
                    .map(|(_, (_, source))| source),
            );
            next.extend(
                self.namespace_exports
                    .iter()
                    .filter(|((from, _), _)| *from == current)
                    .map(|(_, target)| target),
            );
            next.extend(self.commonjs_forwards.get(&current));
            for target in next {
                let target = self.canonical_module(target);
                if seen.insert(target.clone()) {
                    frontier.push(target);
                }
            }
        }
        seen
    }

    /// Filter only as-written, unique require destructures of a declared class.
    /// A barrel rewrite may introduce a declaration name the test never requested.
    pub(super) fn prune_absent_class_imports(
        &self,
        tests: &mut [TypeScriptTest],
        plain_locals: &HashMap<PathBuf, String>,
        classes: &ExportedClasses,
        root: &Path,
    ) {
        if self.complete_commonjs_files.is_empty() || classes.named.is_empty() {
            return;
        }
        let mut filtered = HashMap::new();
        for test in tests {
            if !test.mocks_in_file.is_empty() {
                continue;
            }
            let Some(local) = plain_locals.get(&test.file) else {
                continue;
            };
            let imports = filtered
                .entry(test.imports_in_file.identity())
                .or_insert_with(|| {
                    let mut bindings = test
                        .imports_in_file
                        .iter()
                        .filter(|import| &import.local == local);
                    let import = bindings.next()?;
                    let name = import.imported.as_ref()?;
                    if bindings.next().is_some()
                        || !is_relative_specifier(&import.source)
                        || import.namespace
                        || super::guard_entry_guard::INHERITED_KEYS.contains(&name.as_str())
                    {
                        return None;
                    }
                    // Match the actual indexed file. A barrel, outDir redirect or
                    // extension-stripped neighbour cannot establish missing keys.
                    let base = relative_import_base(&test.file, &import.source)?;
                    if matches!(import.source.rsplit('/').next(), Some("" | "." | "..")) {
                        return None;
                    }
                    let extensionless = base.extension().is_none();
                    let file = if extensionless {
                        base.with_extension("js")
                    } else {
                        base.clone()
                    };
                    if !self.complete_commonjs_files.contains(&file)
                        || (extensionless
                            && !matches!(std::fs::symlink_metadata(root.join(&base)), Err(e)
                            if e.kind() == std::io::ErrorKind::NotFound))
                    {
                        return None;
                    }
                    let module = normalized_module_path(&file);
                    let exported = self.commonjs_own_names.get(&module)?;
                    if self.ambiguous_modules.contains(&module)
                        || exported.contains(name)
                        || !classes.named.contains(&(module, name.clone()))
                    {
                        return None;
                    }
                    let mut kept = test.imports_in_file.to_vec();
                    kept.retain(|import| &import.local != local);
                    Some(Shared::from(kept))
                });
            if let Some(imports) = imports {
                test.imports_in_file = imports.clone();
            }
        }
    }

    /// Apply [`Self::with_class_barrel_imports`] to every test, one rewritten
    /// list per file's shared import list.
    pub(crate) fn rewrite_class_barrel_imports(
        &self,
        tests: &mut [TypeScriptTest],
        classes: &ExportedClasses,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) {
        // A whole-module CommonJS forward (`module.exports = require('./x')`)
        // is a barrel hop too (#18084).
        if classes.is_empty()
            || (self.commonjs_class_aliases.is_empty()
                && self.entries.is_empty()
                && self.star_edges.is_empty()
                && self.import_forwards.is_empty()
                && self.commonjs_forwards.is_empty()
                && !classes.default_modules.iter().any(|(module, name)| {
                    self.local_exports
                        .get(module)
                        .is_some_and(|exports| exports.contains(name))
                }))
        {
            return;
        }
        let mut rewritten: HashMap<*const Vec<TypeScriptImport>, Option<Shared<TypeScriptImport>>> =
            HashMap::new();
        let mut locals: HashSet<(String, String)> = HashSet::new();
        for test in tests {
            let imports = rewritten
                .entry(test.imports_in_file.identity())
                .or_insert_with(|| {
                    let imports =
                        self.with_class_barrel_imports(test, classes, alias_map, workspace_root)?;
                    for (before, after) in test.imports_in_file.iter().zip(&imports) {
                        if before.source != after.source {
                            locals.insert((normalized_path(&test.file), after.local.clone()));
                        }
                    }
                    Some(Shared::from(imports))
                });
            if let Some(imports) = imports {
                // A test whose own body declares `class <local>` constructs
                // that class, not the import: it keeps its import as written
                // (the shared body-shadow scan models `const|let|var|function`
                // declarations only).
                if test
                    .imports_in_file
                    .iter()
                    .zip(imports.iter())
                    .any(|(before, after)| {
                        before != after && body_declares_class(&test.body_text, &after.local)
                    })
                {
                    let kept: Vec<TypeScriptImport> = test
                        .imports_in_file
                        .iter()
                        .zip(imports.iter())
                        .map(|(before, after)| {
                            if before != after && body_declares_class(&test.body_text, &after.local)
                            {
                                before.clone()
                            } else {
                                after.clone()
                            }
                        })
                        .collect();
                    test.imports_in_file = Shared::from(kept);
                } else {
                    test.imports_in_file = imports.clone();
                }
            }
        }
        // Set once per run; a repeated call keeps the first (equal) answer.
        let _ = self.class_barrel_locals.set(locals);
    }

    /// Whether [`Self::rewrite_class_barrel_imports`] followed the test file's
    /// import bound to `local` out of a barrel.
    fn import_local_followed_barrel(&self, test: &TypeScriptTest, local: &str) -> bool {
        self.class_barrel_locals.get().is_some_and(|locals| {
            locals.contains(&(normalized_path(&test.file), local.to_string()))
        })
    }

    /// Whether the test reaches the owner's class through an import that
    /// [`Self::rewrite_class_barrel_imports`] followed out of a barrel.
    fn class_import_followed_barrel(
        &self,
        test: &TypeScriptTest,
        owner: &TypeScriptOwner,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> bool {
        let Some(locals) = self.class_barrel_locals.get() else {
            return false;
        };
        let file = normalized_path(&test.file);
        test.imports_in_file.iter().any(|import| {
            locals.contains(&(file.clone(), import.local.clone()))
                && !import.namespace
                && (import.imported.as_deref() == owner.class_name.as_deref()
                    || (owner.class_default_export
                        && !owner.commonjs_default_export
                        && import.imported.as_deref() == Some("default")))
                && import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
        })
    }

    /// Whether `module` exports its own binding `local` by name, as
    /// `export { local }` or under an alias (`export { local as Alias }`).
    fn exports_local_binding(&self, module: &str, local: &str) -> bool {
        self.local_exports
            .get(module)
            .is_some_and(|exports| exports.contains(local))
            || self
                .entries
                .values()
                .any(|(original, source)| source == module && original == local)
    }

    /// The test's imports with each named import of a CLASS that reaches the
    /// class through a re-export barrel (`import { Url } from '../src'` where
    /// `src/index.ts` has `export * from './url'`) replaced by the direct
    /// import of the module that declares the class (`import { Url } from
    /// '../src/url'`), so the receiver, constructor and static-call rules
    /// and every guard that reads the test's imports see the binding they
    /// already trust for a direct import (#13592 B3). The chain is the one a
    /// function owner follows through a barrel: bounded, mock-aware, and
    /// ambiguity-failing. `None` when no import changes. A mocked module on
    /// the chain or at its end, a mock the test cannot resolve, an ambiguous,
    /// cyclic or over-deep chain, a name that resolves to anything that is
    /// not a class declaration the owners index knows (or a named exported
    /// instance factory of one, #15924), and namespace or unresolved imports
    /// all leave the import as written. A named binding of the
    /// default class itself is canonicalized in place (#18991).
    pub(crate) fn with_class_barrel_imports(
        &self,
        test: &TypeScriptTest,
        classes: &ExportedClasses,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> Option<Vec<TypeScriptImport>> {
        let mocked_modules = self.mocked_module_names(test, alias_map, workspace_root)?;
        let mocked = |module: &str| mock_names_module(test, &mocked_modules, module);
        let replaced = |name: &str| {
            test.member_replacements_in_file
                .iter()
                .any(|key| key == name || key == super::tests_extract::MEMBER_REPLACEMENT_ANY)
        };
        let mut changed = false;
        let imports: Vec<TypeScriptImport> = test
            .imports_in_file
            .iter()
            .map(|import| {
                let target = (!import.namespace)
                    .then_some(import.imported.as_deref())
                    .flatten()
                    .and_then(|imported| {
                        let module = normalized_relative_import_module(
                            &test.file,
                            &import.source,
                            alias_map,
                            workspace_root,
                        )?;
                        if !self.ambiguous_modules.contains(&module)
                            && !mocked(&module)
                            && let Some(local) = self
                                .commonjs_class_aliases
                                .get(&(module.clone(), imported.to_owned()))
                        {
                            if replaced(imported) {
                                return None;
                            }
                            return Some((import.source.clone(), local.clone()));
                        }
                        // A module's own default export needs no rewrite.
                        if imported == "default" {
                            return None;
                        }
                        let ExportResolution::Found(target_module, target_name) =
                            self.resolve_export(&module, imported, 0, &mut Vec::new(), &mocked)
                        else {
                            return None;
                        };
                        if mocked(&target_module) {
                            return None;
                        }
                        // `export default class C {}` followed by `export { C }`
                        // or `export { C as Alias }` exposes the same class
                        // twice. `target_name` is the local binding, so
                        // `export { Other as C }` resolves to `Other` and does
                        // not qualify.
                        let dual_export = classes.default_modules.get(&target_module)
                            == Some(&target_name)
                            && self.exports_local_binding(&target_module, &target_name);
                        if target_module == module {
                            return dual_export
                                .then(|| (import.source.clone(), "default".to_string()));
                        }
                        let imported_as = if let Some(local) = self
                            .commonjs_class_aliases
                            .get(&(target_module.clone(), target_name.clone()))
                        {
                            (!replaced(imported) && !replaced(&target_name)).then(|| local.clone())
                        } else if target_name == "default" || dual_export {
                            classes
                                .default_modules
                                .contains_key(&target_module)
                                .then(|| "default".to_string())
                        } else {
                            classes
                                .follows_named(&(target_module.clone(), target_name.clone()))
                                .then_some(target_name)
                        }?;
                        Some((
                            relative_module_specifier(&test.file, &target_module),
                            imported_as,
                        ))
                    });
                match target {
                    Some((source, imported_as)) => {
                        changed = true;
                        TypeScriptImport {
                            source,
                            imported: Some(imported_as),
                            local: import.local.clone(),
                            namespace: false,
                        }
                    }
                    None => import.clone(),
                }
            })
            .collect();
        changed.then_some(imports)
    }
}

/// The locals of `test`'s ES namespace imports of a barrel whose member named
/// like `owner` is `owner`'s own export (#15923): `lib` for `import * as lib
/// from '../src'` when `lib.<owner>` resolves to the owner's declaration. A
/// renamed export is not listed: the member the test calls must be spelled
/// like the owner, which is what every receiver rule reads.
pub(crate) fn barrel_namespace_receivers(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
) -> Vec<String> {
    if test.barrel_namespace_members_in_file.is_empty() {
        return Vec::new();
    }
    let owner_module = normalized_module_path(&owner.file);
    let mut receivers = Vec::new();
    for member in test.barrel_namespace_members_in_file.iter() {
        if member.member == owner.name
            && lands_on_owner(&member.module, &member.name, &owner_module, owner)
        {
            push_unique_string(&mut receivers, member.local.clone());
        }
    }
    receivers
}

/// `(local, path)` for each call the test makes through `export * as ns`
/// links of an ES namespace import of a barrel (`z.core.util.fn()`, #18086)
/// whose chain resolves to `owner`'s own export: `path` is the dotted
/// `core.util.fn`. The final segment must be spelled like the owner.
pub(crate) fn barrel_namespace_chain_calls(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
) -> Vec<(String, String)> {
    if test.barrel_namespace_members_in_file.is_empty() {
        return Vec::new();
    }
    let owner_module = normalized_module_path(&owner.file);
    test.barrel_namespace_members_in_file
        .iter()
        .filter(|member| {
            member
                .member
                .rsplit_once('.')
                .is_some_and(|(_, last)| last == owner.name)
                && lands_on_owner(&member.module, &member.name, &owner_module, owner)
        })
        .map(|member| (member.local.clone(), member.member.clone()))
        .collect()
}

/// Whether `body` calls `local.<path>(` with plain `.` links and a call
/// boundary before `local` (not a comment or string); optional-chain and
/// non-null spellings between links stay unrelated (fail closed).
fn contains_namespace_chain_call(body: &str, local: &str, path: &str) -> bool {
    if !is_safe_javascript_identifier(local) || !path.split('.').all(is_safe_javascript_identifier)
    {
        return false;
    }
    let needle = format!("{local}.{path}(");
    body.match_indices(needle.as_str()).any(|(idx, _)| {
        has_member_call_boundary(body, idx)
            && !line_prefix_looks_like_comment_or_string(body, idx)
            && !inside_block_comment(body, idx)
    })
}

/// Whether the test body replaces or spies on a member of the `require()`
/// namespace `local` (`qs.parse = fake`, `jest.spyOn(qs, 'parse')`), so a
/// later `qs.parse(...)` may not run the barrel's export. Text-level and
/// fail-closed: any such spelling withholds the CommonJS barrel credit.
fn namespace_member_replaced(body: &str, local: &str) -> bool {
    let spy = format!("spyOn({local}");
    if body.contains(&spy) {
        return true;
    }
    let needle = format!("{local}.");
    let is_ident = |c: char| crate::analysis::is_name_letter(c) || c == '_' || c == '$';
    let mut search = 0;
    while let Some(found) = body[search..].find(&needle) {
        let start = search + found;
        search = start + needle.len();
        if body[..start]
            .chars()
            .next_back()
            .is_some_and(|c| is_ident(c) || c == '.')
        {
            continue;
        }
        let rest = &body[search..];
        let member_len = rest.find(|c: char| !is_ident(c)).unwrap_or(rest.len());
        let after = rest[member_len..].trim_start();
        let assigns =
            after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>");
        let compound = ["+=", "-=", "||=", "&&=", "??="]
            .iter()
            .any(|operator| after.starts_with(operator));
        if member_len > 0 && (assigns || compound) {
            return true;
        }
    }
    false
}

/// Whether a named import of `imported` may reach the owner's declaration.
/// `commonjs_whole_function` and matching rebound export slots both block the
/// same-named declaration; slots are tracked separately so an ESM local that
/// is also exported under another name stays reachable through that alias
/// (#19408).
pub(crate) fn import_of_owner_name_reaches_declaration(
    imported: &str,
    owner: &TypeScriptOwner,
) -> bool {
    !owner.commonjs_whole_function
        && !owner
            .rebound_export_slots
            .iter()
            .any(|slot| slot == imported)
}

/// Whether an export resolved to `(target_module, target_name)` is `owner`:
/// the owner's own named export, or the default export when the owner is it.
/// A CommonJS whole-function module exports the function as its value, not as
/// a named member, so a named hop onto it does not name the owner.
/// `target_name` is the resolved local binding, not a public slot, so the
/// rebound slots do not apply here: a barrel that forwards `raw` from
/// `export { price as raw, flat as price }` still lands on `price` (#19408).
fn lands_on_owner(
    target_module: &str,
    target_name: &str,
    owner_module: &str,
    owner: &TypeScriptOwner,
) -> bool {
    target_module == owner_module
        && ((target_name == owner.name && !owner.commonjs_whole_function)
            || (target_name == "default" && owner.exported_as_default))
}

/// Whether `body_text` declares a class named `name` (`class Name`,
/// `class Name extends ..`), outside any string or comment.
fn body_declares_class(body_text: &str, name: &str) -> bool {
    if !body_text.contains(name) {
        return false;
    }
    let masked = super::classifier::ts_mask_literals_and_comments(body_text);
    masked.match_indices("class").any(|(at, _)| {
        let before_ok = masked[..at]
            .chars()
            .next_back()
            .is_none_or(|ch| !is_javascript_identifier_char(ch));
        let rest = &masked[at + "class".len()..];
        let after = rest.trim_start();
        before_ok
            && rest.starts_with(char::is_whitespace)
            && after.starts_with(name)
            && after[name.len()..]
                .chars()
                .next()
                .is_none_or(|ch| !is_javascript_identifier_char(ch))
    })
}

/// The classes the workspace's owners declare, keyed by declaring module:
/// `(module, class_name)` for named exports and the modules whose default
/// export is a class. Only these names, and the named exported instance
/// factories of those classes, are rewritten by
/// [`ReExportIndex::with_class_barrel_imports`]; a barrel name that resolves
/// to any other function, constant or type is never touched.
#[derive(Debug, Default)]
pub(crate) struct ExportedClasses {
    named: HashSet<(String, String)>,
    default_modules: HashMap<String, String>,
    /// `(module, factory_name)` for each named export that
    /// `instance_factories` proved returns a fresh instance of an owner's
    /// class (#15924). A test that imports the factory through a barrel
    /// (`import { ok } from '../src'`) binds the very function the direct
    /// import binds, so the factory-built receiver rules see it the same way.
    /// Never consulted by [`ReExportIndex::prune_absent_class_imports`].
    factories: HashSet<(String, String)>,
}

impl ExportedClasses {
    pub(crate) fn from_owners(owners: &[TypeScriptOwner]) -> Self {
        let mut classes = Self::default();
        for owner in owners {
            let Some(class_name) = owner.class_name.as_deref() else {
                continue;
            };
            let module = normalized_module_path(&owner.file);
            if owner.class_default_export {
                classes
                    .default_modules
                    .insert(module.clone(), class_name.to_string());
            }
            for entry in &owner.module_entries {
                if entry.instance_factory
                    && entry.instance_kind == TypeScriptInstanceKind::ExportedFactory
                    && !entry.exported_as_default
                    && entry.cross_module.is_none()
                {
                    classes
                        .factories
                        .insert((module.clone(), entry.name.clone()));
                }
            }
            classes.named.insert((module, class_name.to_string()));
        }
        classes
    }

    fn is_empty(&self) -> bool {
        self.named.is_empty() && self.default_modules.is_empty()
    }

    /// Whether `(module, name)` is a named export the barrel rewrite follows:
    /// an owner's class or a named exported instance factory of one.
    fn follows_named(&self, key: &(String, String)) -> bool {
        self.named.contains(key) || self.factories.contains(key)
    }
}

/// `imported` of a namespace import synthesized from a namespace re-export
/// (`export * as ns from`); a name no module exports and the owner relation
/// reads to report `re_export_chain_followed` instead of a direct import.
pub(crate) const NAMESPACE_REEXPORT_IMPORTED: &str = "*";

/// A relative specifier from `test_file` to the normalized module path
/// `module`, in the form `normalized_relative_import_module` resolves back.
fn relative_module_specifier(test_file: &Path, module: &str) -> String {
    let test_dir: Vec<String> =
        normalized_path(test_file.parent().unwrap_or_else(|| Path::new("")))
            .split('/')
            .filter(|part| !part.is_empty() && *part != ".")
            .map(ToString::to_string)
            .collect();
    let target: Vec<&str> = module.split('/').filter(|part| !part.is_empty()).collect();
    let common = test_dir
        .iter()
        .zip(&target)
        .take_while(|(a, b)| a.as_str() == **b)
        .count();
    let ups = test_dir.len() - common;
    let mut specifier = if ups == 0 {
        "./".to_string()
    } else {
        "../".repeat(ups)
    };
    specifier.push_str(&target[common..].join("/"));
    specifier
}

fn mock_names_module(test: &TypeScriptTest, mocked_modules: &[String], module: &str) -> bool {
    mocked_modules.iter().any(|mocked| mocked == module)
        || test
            .mocks_in_file
            .iter()
            .any(|mock| root_relative_mock_names_module(mock.specifier(), module))
}

/// Export facts of one parsed module, collected on the parse worker.
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct ModuleExportFacts {
    pub(crate) entries: Vec<((String, String), (String, String))>,
    pub(crate) star_edges: Vec<(String, String)>,
    pub(crate) namespace_exports: Vec<((String, String), String)>,
    pub(crate) local_exports: Vec<String>,
    /// Direct exports initialized by the unshadowed intrinsic Symbol.for.
    pub(crate) symbol_exports: Vec<String>,
    pub(crate) enum_bindings: Vec<(String, Vec<String>)>,
    pub(crate) enum_imports: Vec<TypeScriptImport>,
    pub(crate) unstable_enum_roots: Vec<String>,
    /// Whether the module has a value-level `export ... from` (#10725
    /// review). Its target resolves on disk and can resolve back to this
    /// very module (`export { a as b } from './'`), so the entries alone
    /// cannot tell a re-export from an own rename.
    #[serde(default)]
    pub(crate) re_exports_from_source: bool,
    /// Imported bindings the module's exported code bare-calls (#13592),
    /// from the same module graph as the owners' same-module entries.
    #[serde(default)]
    pub(crate) outbound_calls: Vec<OutboundImportCall>,
    /// `module.exports = require('./source')` forwards (#15284).
    #[serde(default)]
    pub(crate) commonjs_forwards: Vec<(String, String)>,
    /// Names the module assigns exactly once onto its CommonJS exports
    /// (#15284).
    #[serde(default)]
    pub(crate) commonjs_own_names: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) commonjs_names_complete: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) commonjs_class_aliases: Vec<(String, String)>,
    /// The class the module exports under its own name and as `default` too
    /// (#23428).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) named_default_class: Option<String>,
    /// Unique first-statement const binding from a direct, single-key require destructure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) plain_require_local: Option<String>,
    /// CommonJS named edges (`exports.n = require('./a').m`), the same shape
    /// as `entries`. A CommonJS member read can be `undefined`, so the index
    /// admits one only when the source is established to export the member
    /// (#15284).
    #[serde(default)]
    pub(crate) commonjs_entries: Vec<((String, String), (String, String))>,
    /// Import-then-export forwards (#15922), the same shape as `entries`:
    /// `import { N as l } from './A'; export { l as M }` or `export const M =
    /// l` as `(module, M) -> (N, A_module)`.
    #[serde(default)]
    pub(crate) import_forwards: Vec<((String, String), (String, String))>,
    /// `export const M = local as T` over a stable module binding (#17395),
    /// as `(module, M) -> local`. Kept apart from `entries`: `M` is a
    /// distinct export binding, unlike `export { local as M }`.
    #[serde(default)]
    pub(crate) value_aliases: Vec<((String, String), String)>,
    /// Top-level classes that extend a plain identifier (#15924).
    #[serde(default)]
    pub(crate) class_heritage: Vec<super::class_heritage::ClassHeritageFact>,
    /// The file's text can rewire a prototype without naming a class member
    /// in a class body (#15924).
    #[serde(default)]
    pub(crate) prototype_writes: bool,
    /// Top-level classes the file's text rebinds (#15924).
    #[serde(default)]
    pub(crate) rebound_classes: Vec<String>,
}

impl ModuleExportFacts {
    /// Run `each` on the module every forwarded export comes from.
    fn each_target(&mut self, each: impl FnMut(&mut String)) {
        let named = self.entries.iter_mut().chain(&mut self.commonjs_entries);
        let named = named.chain(&mut self.import_forwards);
        let whole = self.star_edges.iter_mut();
        let whole = whole.chain(&mut self.commonjs_forwards);
        named
            .map(|(_, (_, target))| target)
            .chain(whole.map(|(_, target)| target))
            .chain(self.namespace_exports.iter_mut().map(|(_, target)| target))
            .for_each(each);
    }

    /// Approximate retained bytes, for the export-facts cache bound.
    pub(crate) fn approx_bytes(&self) -> usize {
        type StringPair = (String, String);
        let string_pair_bytes = |pairs: &Vec<(StringPair, StringPair)>| {
            pairs
                .iter()
                .map(|((a, b), (c, d))| a.len() + b.len() + c.len() + d.len())
                .sum::<usize>()
        };
        let tuple_bytes = |pairs: &Vec<(String, String)>| {
            pairs.iter().map(|(a, b)| a.len() + b.len()).sum::<usize>()
        };
        string_pair_bytes(&self.entries)
            .saturating_add(self.symbol_exports.iter().map(String::len).sum::<usize>())
            .saturating_add(self.plain_require_local.as_ref().map_or(0, String::len))
            .saturating_add(self.named_default_class.as_ref().map_or(0, String::len))
            .saturating_add(string_pair_bytes(&self.commonjs_entries))
            .saturating_add(string_pair_bytes(&self.import_forwards))
            .saturating_add(
                self.value_aliases
                    .iter()
                    .map(|((a, b), c)| a.len() + b.len() + c.len())
                    .sum::<usize>(),
            )
            .saturating_add(
                self.class_heritage
                    .iter()
                    .map(super::class_heritage::ClassHeritageFact::approx_bytes)
                    .sum::<usize>(),
            )
            .saturating_add(tuple_bytes(&self.commonjs_class_aliases))
            .saturating_add(tuple_bytes(&self.star_edges))
            .saturating_add(tuple_bytes(&self.commonjs_forwards))
            .saturating_add(
                self.commonjs_own_names
                    .iter()
                    .map(String::len)
                    .sum::<usize>(),
            )
            .saturating_add(
                self.namespace_exports
                    .iter()
                    .map(|((module, name), target)| module.len() + name.len() + target.len())
                    .sum::<usize>(),
            )
            .saturating_add(
                self.local_exports
                    .iter()
                    .map(|name| name.len())
                    .sum::<usize>(),
            )
            .saturating_add(
                self.enum_bindings
                    .iter()
                    .map(|(name, members)| {
                        name.len().saturating_add(
                            members.iter().map(|member| member.len() + 1).sum::<usize>(),
                        )
                    })
                    .sum::<usize>(),
            )
            .saturating_add(
                self.enum_imports
                    .iter()
                    .map(|import| {
                        import.source.len()
                            + import.local.len()
                            + import.imported.as_ref().map_or(0, |name| name.len())
                    })
                    .sum::<usize>(),
            )
            .saturating_add(
                self.unstable_enum_roots
                    .iter()
                    .map(|name| name.len())
                    .sum::<usize>(),
            )
            .saturating_add(
                self.outbound_calls
                    .iter()
                    .map(|call| {
                        call.import.source.len()
                            + call.import.local.len()
                            + call.import.imported.as_ref().map_or(0, |name| name.len())
                            + call
                                .entries
                                .iter()
                                .map(|entry| entry.name.len() + 8)
                                .sum::<usize>()
                    })
                    .sum::<usize>(),
            )
    }
}

pub(crate) fn module_export_facts(
    relative: &Path,
    body: &oxc_allocator::Vec<'_, Statement<'_>>,
    source: &str,
    alias_map: Option<&TsAliasMap>,
    workspace_root: &Path,
) -> ModuleExportFacts {
    // intermediate module path (normalized, no extension)
    let module = normalized_module_path(relative);
    let stable_symbol = std::cell::OnceCell::new();
    let uses = super::commonjs_reexports::ModuleUses::of_body(body);
    let (enum_imports, plain_require_local) = super::owners::imports_and_plain_require_local(body);
    let mut facts = ModuleExportFacts {
        enum_imports,
        plain_require_local: plain_require_local.filter(|name| uses.binds_once(name)),
        class_heritage: super::class_heritage::class_heritage_facts(body, source),
        named_default_class: super::owners::class_exported_as_default_too(body),
        prototype_writes: super::class_heritage::rewires_prototypes(source),
        rebound_classes: super::class_heritage::rebound_class_names(body, source),
        ..ModuleExportFacts::default()
    };
    let mut stable_bindings = export_value_alias::StableBindings::default();
    for statement in body {
        let declaration = match statement {
            Statement::TSEnumDeclaration(declaration) => Some(declaration.as_ref()),
            Statement::ExportNamedDeclaration(export) => match &export.declaration {
                Some(Declaration::TSEnumDeclaration(declaration)) => Some(declaration.as_ref()),
                _ => None,
            },
            _ => None,
        };
        let Some(declaration) = declaration else {
            continue;
        };
        if declaration.declare || declaration.r#const {
            continue;
        }
        let mut members = Vec::new();
        let readable = declaration.body.members.iter().all(|member| {
            let oxc_ast::ast::TSEnumMemberName::Identifier(name) = &member.id else {
                return false;
            };
            if members.iter().any(|seen| seen == name.name.as_str()) {
                return false;
            }
            members.push(name.name.to_string());
            member.initializer.as_ref().is_none_or(|value| {
                matches!(
                    value,
                    Expression::NumericLiteral(_) | Expression::StringLiteral(_)
                )
            })
        });
        let name = declaration.id.name.to_string();
        if !readable || facts.enum_bindings.iter().any(|(seen, _)| seen == &name) {
            facts.unstable_enum_roots.push(name);
        } else {
            facts.enum_bindings.push((name, members));
        }
    }
    // Built only when the module has a root to check: the mask re-parses the
    // whole module, which a module with no import and no readable enum
    // never needs.
    let mut enum_use: Option<enum_member_guard::EnumMemberUse> = None;
    for name in facts
        .enum_imports
        .iter()
        .map(|import| &import.local)
        .chain(facts.enum_bindings.iter().map(|(name, _)| name))
    {
        let namespace = facts
            .enum_imports
            .iter()
            .any(|import| import.local == *name && import.namespace);
        let enum_use =
            enum_use.get_or_insert_with(|| enum_member_guard::EnumMemberUse::new(body, source));
        if !enum_use.root_is_read_only(name, namespace) {
            facts.unstable_enum_roots.push(name.clone());
        }
    }
    let import_bindings = es_import_bindings(body);
    // Record `exported` as the import binding `local` forwarded out of this
    // module (#15922). The source resolves on disk like an `export ... from`.
    let forward_import = |facts: &mut ModuleExportFacts, local: &str, exported: String| {
        let Some((source, imported)) = import_bindings.get(local) else {
            return;
        };
        let Some(resolved) = export_target_module(relative, source, alias_map, workspace_root)
        else {
            return;
        };
        facts.re_exports_from_source = true;
        let key = (module.clone(), exported);
        match imported {
            Some(imported) => facts
                .import_forwards
                .push((key, (imported.clone(), resolved))),
            None => facts.namespace_exports.push((key, resolved)),
        }
    };
    for stmt in body {
        match stmt {
            Statement::ExportAllDeclaration(export_all) => {
                // `export * from './owner'` — record the star hop.
                // `export * as ns from './owner'` namespaces the module value,
                // so the named-forwarding contract a star hop carries does not
                // apply; it is recorded apart as a namespace export. A
                // type-only `export type * from` stays unindexed
                // (fail-closed).
                if export_all.export_kind == ImportOrExportKind::Type {
                    continue;
                }
                facts.re_exports_from_source = true;
                let star_source = export_all.source.value.to_string();
                let Some(resolved) =
                    export_target_module(relative, &star_source, alias_map, workspace_root)
                else {
                    continue;
                };
                match &export_all.exported {
                    Some(exported) => {
                        if let Some(name) = module_export_name_text(exported) {
                            facts
                                .namespace_exports
                                .push(((module.clone(), name), resolved));
                        }
                    }
                    None => facts.star_edges.push((module.clone(), resolved)),
                }
            }
            Statement::ExportDefaultDeclaration(_) => {
                facts.local_exports.push("default".to_string());
            }
            Statement::ExportNamedDeclaration(export) => {
                if export.export_kind == ImportOrExportKind::Type {
                    continue;
                }
                if let Some(declaration) = &export.declaration {
                    push_declaration_export_names(declaration, &mut facts.local_exports);
                    // `export const M = l` over an import binding `l`: a
                    // `const` whose whole initializer is the bare import.
                    if let Declaration::VariableDeclaration(variables) = declaration
                        && variables.kind == oxc_ast::ast::VariableDeclarationKind::Const
                    {
                        for declarator in &variables.declarations {
                            // `export const M = local as T` over a module
                            // binding: a self-hop, as `export { local as M }`
                            // records below (#17395).
                            if let Some((exported, local)) =
                                export_value_alias::exported_const_value_alias(
                                    body,
                                    &mut stable_bindings,
                                    variables.kind,
                                    declarator,
                                )
                            {
                                let key = (module.clone(), exported.to_string());
                                facts.value_aliases.push((key, local.to_string()));
                            }
                            if let Some(exported) = declarator.id.get_binding_identifier()
                                && let Some(Expression::CallExpression(call)) =
                                    declarator.init.as_ref()
                                && !call.optional
                                && matches!(call.arguments.as_slice(), [Argument::StringLiteral(_)])
                                && matches!(&call.callee, Expression::StaticMemberExpression(member)
                                    if !member.optional && member.property.name == "for"
                                        && matches!(&member.object, Expression::Identifier(id) if id.name == "Symbol"))
                                && *stable_symbol.get_or_init(|| {
                                    module_entries::intrinsic_only_called(source, "Symbol", "for")
                                })
                            {
                                facts.symbol_exports.push(exported.name.to_string());
                            }
                            if let Some(exported) = declarator.id.get_binding_identifier()
                                && let Some(Expression::Identifier(local)) = declarator
                                    .init
                                    .as_ref()
                                    .map(module_entries::unwrap_type_wrappers)
                            {
                                forward_import(
                                    &mut facts,
                                    local.name.as_str(),
                                    exported.name.as_str().to_string(),
                                );
                            }
                        }
                    }
                    continue;
                }
                let Some(re_source) = &export.source else {
                    // Own export list `export { a, b as c }` (no `from`).
                    // A same-name entry exports the module's own binding; a
                    // RENAME (#4104-B) re-binds the file's OWN local binding
                    // under `exported_name` — recorded as a self-hop so
                    // `import { c } from './owner-file'` resolves back to the
                    // original owner name.
                    for specifier in &export.specifiers {
                        if specifier.export_kind == ImportOrExportKind::Type {
                            continue;
                        }
                        let Some(local_name) = module_export_name_text(&specifier.local) else {
                            continue;
                        };
                        let exported_name = module_export_name_text(&specifier.exported)
                            .unwrap_or_else(|| local_name.clone());
                        forward_import(&mut facts, &local_name, exported_name.clone());
                        if exported_name == local_name {
                            facts.local_exports.push(local_name);
                            continue;
                        }
                        let key = (module.clone(), exported_name);
                        facts.entries.push((key, (local_name, module.clone())));
                    }
                    continue;
                };
                facts.re_exports_from_source = true;
                let source_str = re_source.value.to_string();
                // Resolve the source module relative to the intermediate
                // file's dir. Pass alias_map so tsconfig-aliased paths can be
                // followed.
                let Some(resolved) =
                    export_target_module(relative, &source_str, alias_map, workspace_root)
                else {
                    continue;
                };
                for specifier in &export.specifiers {
                    if specifier.export_kind == ImportOrExportKind::Type {
                        continue;
                    }
                    let Some(original_name) = module_export_name_text(&specifier.local) else {
                        continue;
                    };
                    let exported_name = module_export_name_text(&specifier.exported)
                        .unwrap_or_else(|| original_name.clone());
                    // key: what the test would import from the intermediate file
                    let key = (module.clone(), exported_name);
                    // value: what the source file exports under its original name
                    facts.entries.push((key, (original_name, resolved.clone())));
                }
            }
            _ => {}
        }
    }
    // CommonJS barrels (#15284): `module.exports = { n: require('./a') }`,
    // `exports.n = require('./a').n`, `module.exports = require('./a')`.
    let commonjs = super::commonjs_reexports::commonjs_reexports(
        relative,
        body,
        alias_map,
        workspace_root,
        &uses,
    );
    // Every CommonJS edge resolved its `require()` target on disk (a
    // directory's `index`, a `package.json` `main`), so the facts are not
    // persisted across runs, like an ES `export ... from`.
    if !commonjs.entries.is_empty() || !commonjs.forwards.is_empty() {
        facts.re_exports_from_source = true;
    }
    facts.commonjs_entries = commonjs.entries;
    facts.commonjs_forwards = commonjs.forwards;
    facts.commonjs_own_names = commonjs.own_names;
    facts.commonjs_names_complete = commonjs.names_complete;
    facts.commonjs_class_aliases = commonjs.class_aliases;
    facts
}

/// The module's ES import bindings: `local -> (specifier, imported name)`,
/// `None` for a namespace import. Type-only imports bind no value and
/// `require()` bindings are mutable, so neither is listed.
fn es_import_bindings(
    body: &oxc_allocator::Vec<'_, Statement<'_>>,
) -> HashMap<String, (String, Option<String>)> {
    let mut bindings = HashMap::new();
    for statement in body {
        let Statement::ImportDeclaration(import) = statement else {
            continue;
        };
        if import.import_kind == ImportOrExportKind::Type {
            continue;
        }
        let source = import.source.value.to_string();
        for specifier in import.specifiers.iter().flatten() {
            let (local, imported) = match specifier {
                ImportDeclarationSpecifier::ImportSpecifier(specifier) => {
                    if specifier.import_kind == ImportOrExportKind::Type {
                        continue;
                    }
                    let Some(imported) = module_export_name_text(&specifier.imported) else {
                        continue;
                    };
                    (specifier.local.name.as_str(), Some(imported))
                }
                ImportDeclarationSpecifier::ImportDefaultSpecifier(specifier) => {
                    (specifier.local.name.as_str(), Some("default".to_string()))
                }
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(specifier) => {
                    (specifier.local.name.as_str(), None)
                }
            };
            bindings.insert(local.to_string(), (source.clone(), imported));
        }
    }
    bindings
}

/// Value names bound by an exported declaration. Type-only declarations
/// (`interface`, `type`) bind no runtime value and are skipped.
fn push_declaration_export_names(declaration: &Declaration<'_>, names: &mut Vec<String>) {
    match declaration {
        Declaration::VariableDeclaration(variables) => {
            for declarator in &variables.declarations {
                for identifier in declarator.id.get_binding_identifiers() {
                    names.push(identifier.name.as_str().to_string());
                }
            }
        }
        Declaration::TSTypeAliasDeclaration(_) | Declaration::TSInterfaceDeclaration(_) => {}
        other => {
            if let Some(identifier) = other.id() {
                names.push(identifier.name.as_str().to_string());
            }
        }
    }
}

/// Resolve the nearest `package.json` root for `file` by walking up to
/// `workspace_root`.  Returns the package root path (relative to
/// `workspace_root`) when found.
///
/// This is a lightweight path-only walk — it does NOT parse the manifest and
/// does NOT perform full `PackageDiscovery`. It is used only for the
/// package-local ownership filter.
pub(crate) fn package_root_for_file_path(file: &Path, workspace_root: &Path) -> Option<PathBuf> {
    package_root_for_dir(&file_parent_dir(file, workspace_root)?, workspace_root)
}

/// The directory `package_root_for_file_path` starts its walk from; `None`
/// when the file has no parent.
fn file_parent_dir(file: &Path, workspace_root: &Path) -> Option<PathBuf> {
    let absolute_file = if file.is_absolute() {
        file.to_path_buf()
    } else {
        workspace_root.join(file)
    };
    absolute_file.parent().map(Path::to_path_buf)
}

/// The walk behind `package_root_for_file_path`, from the file's directory.
fn package_root_for_dir(start: &Path, workspace_root: &Path) -> Option<PathBuf> {
    let mut current = start.to_path_buf();
    loop {
        if crate::analysis::committed_source::is_file_at(&current.join("package.json")) {
            // Convert back to workspace-relative.
            return current.strip_prefix(workspace_root).ok().map(|rel| {
                if rel == Path::new("") {
                    PathBuf::from(".")
                } else {
                    rel.to_path_buf()
                }
            });
        }
        if current == workspace_root {
            break;
        }
        match current.parent() {
            Some(parent) => current = parent.to_path_buf(),
            None => break,
        }
    }
    // Check workspace root itself.
    if crate::analysis::committed_source::is_file_at(&workspace_root.join("package.json")) {
        return Some(PathBuf::from("."));
    }
    None
}

/// `same_package_root` for one owner file against many test files. The
/// owner's root is resolved once and each test directory's root at most
/// once, instead of two filesystem walks per test: an owner is checked
/// against every test in the workspace, and those walks were ~64% of a
/// `ripr check` on a vite commit. Answers match `same_package_root` as long
/// as no `package.json` appears or disappears while the scope lives.
pub(crate) struct OwnerPackageScope<'r> {
    workspace_root: &'r Path,
    owner_package: Option<PathBuf>,
    package_by_dir: std::cell::RefCell<std::collections::BTreeMap<PathBuf, Option<PathBuf>>>,
}

impl<'r> OwnerPackageScope<'r> {
    pub(crate) fn new(owner_file: &Path, workspace_root: &'r Path) -> Self {
        Self {
            workspace_root,
            owner_package: package_root_for_file_path(owner_file, workspace_root),
            package_by_dir: std::cell::RefCell::default(),
        }
    }

    /// Whether the owner and `test_file` stand in one known package. Unlike
    /// [`Self::contains`], a file outside every package is in none.
    pub(crate) fn known_to_contain(&self, test_file: &Path) -> bool {
        self.owner_package.is_some()
            && package_root_for_file_path(test_file, self.workspace_root) == self.owner_package
    }

    /// `same_package_root(owner_file, test_file, workspace_root)`.
    pub(crate) fn contains(&self, test_file: &Path) -> bool {
        let Some(owner_package) = &self.owner_package else {
            return true;
        };
        let Some(dir) = file_parent_dir(test_file, self.workspace_root) else {
            return true;
        };
        if let Some(test_package) = self.package_by_dir.borrow().get(&dir) {
            return test_package
                .as_ref()
                .is_none_or(|test| test == owner_package);
        }
        let test_package = package_root_for_dir(&dir, self.workspace_root);
        let same = test_package
            .as_ref()
            .is_none_or(|test| test == owner_package);
        self.package_by_dir.borrow_mut().insert(dir, test_package);
        same
    }
}

/// Return `true` when `owner_file` and `test_file` both resolve to the same
/// package root under `workspace_root`, or when either file's package root
/// cannot be determined (fail-open: preserve existing behaviour when no
/// `package.json` hierarchy exists).
///
/// A cross-package candidate is one where the owner lives in
/// `packages/a/` and the test lives in `packages/b/`.  Such a candidate
/// MUST NOT be selected as an owned relation.
#[cfg(test)]
pub(crate) fn same_package_root(
    owner_file: &Path,
    test_file: &Path,
    workspace_root: &Path,
) -> bool {
    let owner_pkg = package_root_for_file_path(owner_file, workspace_root);
    let test_pkg = package_root_for_file_path(test_file, workspace_root);
    match (owner_pkg, test_pkg) {
        // Both found: they must agree.
        (Some(a), Some(b)) => a == b,
        // If either is unresolved, fail-open (preserve existing behaviour).
        _ => true,
    }
}

#[cfg(test)]
thread_local! {
    /// Import source / owner comparisons, including resolver memo hits.
    static IMPORT_SOURCE_CHECKS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
    /// Full `related_test_candidates` scans run on this thread: one owner's
    /// line context must cost exactly one.
    pub(crate) static RELATED_CANDIDATE_SCANS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// Collect related test candidates for `owner` from `all_tests`.
///
/// `workspace_root` enables package-local ownership filtering when `Some`:
/// a test in `packages/b/` that only shares the owner's name or path tokens
/// cannot be selected as a relation for a source file in `packages/a/`.
/// Owner-call relations are exempt (#4552): every `owner_call_relation` arm
/// is anchored to the owner's own file (same file, an import whose specifier
/// resolves to it, or a resolved re-export chain), so a sibling-package test
/// that imports the changed file is file identity, not a name guess.  Pass
/// `None` to preserve the previous behaviour (used in unit tests that do not
/// have a real filesystem).
///
/// `reexport_index` enables bounded re-export tracing: tests that import
/// the owner through a barrel file are credited when the chain resolves
/// in-source within `MAX_REEXPORT_HOPS` hops.  Pass `&ReExportIndex::empty()`
/// to disable re-export tracing (backward-compatible default for unit tests).
///
/// `alias_map` enables tsconfig.json path alias resolution for non-relative
/// specifiers.  Pass `None` when `resolve_tsconfig_paths` is `false` (explicit opt-out).
///
/// `relation_index` pre-filters pass 1 to the tests that can possibly relate
/// to the owner (body-name, import-shape, or re-export-exposure keys;
/// #10028). Every identity guard still runs on each survivor, so this is a
/// scan restriction, not a semantic change; the module-entry and heuristic
/// fallback passes only run when pass 1 found nothing and keep their
/// previous scans.  Pass `&RelationIndex::empty()` (test-only) to preserve
/// the unindexed full scan.
pub(crate) fn related_test_candidates<'a>(
    owner: &TypeScriptOwner,
    all_tests: &'a [TypeScriptTest],
    workspace_root: Option<&Path>,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    relation_index: &RelationIndex,
) -> Vec<TypeScriptRelatedCandidate<'a>> {
    #[cfg(test)]
    RELATED_CANDIDATE_SCANS.with(|count| count.set(count.get() + 1));
    // A later same-key member replaced this body, a same-key field shadows
    // it, or an assignment replaces it: no test call runs it.
    if matches!(
        owner.method_kind,
        TypeScriptMethodKind::Overwritten
            | TypeScriptMethodKind::FieldShadowed
            | TypeScriptMethodKind::ReplacedInConstructor
            | TypeScriptMethodKind::ReplacedByAssignment
    ) {
        return Vec::new();
    }
    // #20492: a prototype write in the owner's file may replace this body,
    // so its related tests are kept and the classifier reads the finding
    // `static_unknown` rather than `no_static_path`, which says none exist.
    let package_scope = workspace_root.map(|root| OwnerPackageScope::new(&owner.file, root));
    let in_owner_package = |test: &&TypeScriptTest| {
        package_scope
            .as_ref()
            .is_none_or(|scope| scope.contains(&test.file))
    };
    let indexed = relation_index.candidate_indices(owner, all_tests.len());
    let mut candidates: Vec<TypeScriptRelatedCandidate<'a>> = indexed
        .iter()
        .filter_map(|&i| {
            let test = &all_tests[i as usize];
            let positions = relation_index.call_imports.get(&i).map(Vec::as_slice);
            owner_call_relation_with_imports(
                test,
                owner,
                reexport_index,
                alias_map,
                workspace_root,
                positions,
            )
            .map(|relation| {
                related_candidate(
                    test,
                    relation,
                    owner,
                    reexport_index,
                    alias_map,
                    workspace_root,
                )
            })
        })
        .collect();
    let heuristic_candidates = || -> Vec<TypeScriptRelatedCandidate<'a>> {
        all_tests
            .iter()
            .filter(in_owner_package)
            .filter_map(|test| {
                heuristic_relation(test, owner, reexport_index, alias_map, workspace_root).map(
                    |relation| {
                        related_candidate(
                            test,
                            relation,
                            owner,
                            reexport_index,
                            alias_map,
                            workspace_root,
                        )
                    },
                )
            })
            .collect()
    };
    // A test that names a `ModuleFunction` owner itself (a call-built
    // constant, or a #13719 module value a same-file test can name) keeps
    // the `module_value_use` reading (#8568): a direct value use is nearer
    // evidence than an entry path through a function that reads it, so its
    // entries apply only when no test names it (#13592).
    let mut heuristic_tried = false;
    if candidates.is_empty() && owner.owner_kind == OwnerKind::ModuleFunction {
        candidates = heuristic_candidates();
        heuristic_tried = true;
    }
    // Same-module entry reach is admitted only when no test calls the owner
    // itself, so a direct relation's oracle alone decides exposure.
    if candidates.is_empty() {
        candidates = module_entry_candidates(
            owner,
            all_tests,
            workspace_root,
            reexport_index,
            alias_map,
            relation_index,
        );
    }
    if candidates.is_empty()
        && let (Some(map), Some(scope)) = (alias_map, &package_scope)
        && let Some(package) = &scope.owner_package
        && let Some(source) = map.build_source_in(package)
        && normalized_path_eq(&owner.file, source)
    {
        candidates = indexed
            .into_iter()
            .map(|i| &all_tests[i as usize])
            .filter_map(|test| {
                build_entry_call(test, owner, reexport_index, map, scope.workspace_root).map(
                    |relation| {
                        related_candidate(
                            test,
                            relation,
                            owner,
                            reexport_index,
                            alias_map,
                            workspace_root,
                        )
                    },
                )
            })
            .collect();
    }
    if candidates.is_empty() && !heuristic_tried {
        candidates = heuristic_candidates();
    }
    if !relation_index.local_mock_counts.is_empty() {
        for candidate in &mut candidates {
            if let Some(count) = relation_index.local_mock_counts.get(&candidate.test.file) {
                candidate.local_mock_count = *count;
            }
        }
    }
    sort_related_candidates(&mut candidates, &owner.file);
    candidates
}

/// The tests that reach `owner` through one of its module entries: an export
/// of the same module, or of another one, whose call runs the owner.
fn module_entry_candidates<'a>(
    owner: &TypeScriptOwner,
    all_tests: &'a [TypeScriptTest],
    workspace_root: Option<&Path>,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    relation_index: &RelationIndex,
) -> Vec<TypeScriptRelatedCandidate<'a>> {
    if owner.module_entries.is_empty() {
        return Vec::new();
    }
    let package_scope = workspace_root.map(|root| OwnerPackageScope::new(&owner.file, root));
    // Each entry's stand-in owner has its own name/import keys. Index the
    // entries by the tests that can relate to them, so each test checks
    // only the entries it could call (entries x tests never runs), and
    // build every stand-in once per owner instead of once per test.
    let stand_ins = module_entry_stand_ins(owner);
    let mut entries_by_test: std::collections::BTreeMap<u32, Vec<usize>> =
        std::collections::BTreeMap::new();
    for (position, stand_in) in stand_ins.iter().enumerate() {
        for index in relation_index.candidate_indices(stand_in, all_tests.len()) {
            entries_by_test.entry(index).or_default().push(position);
        }
    }
    entries_by_test
        .into_iter()
        .filter_map(|(index, positions)| {
            let test = &all_tests[index as usize];
            let reached = reaching_module_entry_positions(
                test,
                owner,
                &stand_ins,
                &positions,
                reexport_index,
                alias_map,
                package_scope.as_ref(),
            );
            let relation = module_entry_relation_kind(owner, &reached)?;
            Some(
                related_candidate(
                    test,
                    relation,
                    owner,
                    reexport_index,
                    alias_map,
                    workspace_root,
                )
                .with_reached_entries(entry_position_mask(&reached)),
            )
        })
        .collect()
}

/// Names a related test may call `owner` by in its file.
fn callee_names_for_owner_in_test(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    reexport_index: Option<&ReExportIndex>,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<String> {
    let mut names = vec![owner.name.clone()];
    names.extend(
        import_alias_owner_locals(test, owner, alias_map, workspace_root)
            .into_iter()
            .map(str::to_owned),
    );
    names.extend(
        default_import_owner_locals(test, owner, alias_map, workspace_root)
            .into_iter()
            .map(str::to_owned),
    );
    if let Some(reexport_index) = reexport_index {
        names.extend(
            reexport_owner_call_locals(test, owner, reexport_index, alias_map, workspace_root)
                .into_iter()
                .map(str::to_owned),
        );
    }
    names.sort();
    names.dedup();
    names
}

/// Whether an assertion reads the result of a module entry the test also calls
/// (#21353): a direct or locally bound assertion on the entry, or a bare call
/// whose side effects an assertion may observe, but not an unrelated assertion
/// in the same body (`expect(f(0))` beside `g(5);`).
pub(crate) fn module_entry_test_assertion_reads_result(
    test: &TypeScriptTest,
    entry_owner: &TypeScriptOwner,
    changed_owner: &TypeScriptOwner,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    use super::classifier::{
        entry_calls_only_plain_assertions, has_dropped_calls_to_names,
        ts_observed_owner_call_arguments,
    };

    let entry_names = callee_names_for_owner_in_test(
        test,
        entry_owner,
        Some(reexport_index),
        alias_map,
        workspace_root,
    );
    let entry_set: BTreeSet<String> = entry_names.iter().cloned().collect();
    let entry_name_refs: Vec<&str> = entry_names.iter().map(String::as_str).collect();
    let owner_names =
        callee_names_for_owner_in_test(test, changed_owner, None, alias_map, workspace_root);
    let owner_name_refs: Vec<&str> = owner_names.iter().map(String::as_str).collect();
    let receivers: [String; 0] = [];
    if test.assertions.iter().any(|assertion| {
        ts_observed_owner_call_arguments(test, assertion, &entry_name_refs, entry_owner, &receivers)
            .is_some()
    }) {
        return true;
    }
    if entry_calls_only_plain_assertions(&test.body_text, &entry_set) {
        return false;
    }
    if !has_dropped_calls_to_names(&test.body_text, &entry_name_refs) {
        return false;
    }
    test.assertions.iter().any(|assertion| {
        ts_observed_owner_call_arguments(
            test,
            assertion,
            &owner_name_refs,
            changed_owner,
            &receivers,
        )
        .is_none()
            && may_read_a_call(assertion)
            && ts_observed_owner_call_arguments(
                test,
                assertion,
                &entry_name_refs,
                entry_owner,
                &receivers,
            )
            .is_none()
    })
}

/// changed (`g(5); expect(store.total).toBe(11)`). `expect(1 + 1).toBe(2)`
/// holds whatever the call did.
fn may_read_a_call(assertion: &TypeScriptAssertion) -> bool {
    let Some(observed) = assertion.observed_expression.as_deref() else {
        return true;
    };
    [Some(observed), assertion.dynamic_expected_text.as_deref()]
        .into_iter()
        .flatten()
        .any(|text| {
            text.contains("${")
                || mask_comments_and_strings_text(text)
                    .split(|c: char| !super::mock_payload_guard::is_identifier_part(c))
                    .any(|word| {
                        word.starts_with(|c: char| !c.is_ascii_digit())
                            && !matches!(word, "true" | "false" | "null" | "undefined" | "NaN")
                    })
        })
}

/// Exports that call `owner` and that a test calls and asserts on, beside
/// the tests that call the owner itself. `candidates` holds only the latter
/// when there are any, so a rule that finds them blind to an edit reads this
/// before it says that no test notices.
pub(crate) fn tested_callers(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    all_tests: &[TypeScriptTest],
    workspace_root: Option<&Path>,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    relation_index: &RelationIndex,
) -> Vec<String> {
    if !candidates.iter().any(|candidate| {
        candidate.relation.uses_oracle()
            && candidate.relation != TypeScriptRelationKind::ModuleEntryCall
    }) {
        return Vec::new();
    }
    let stand_ins = module_entry_stand_ins(owner);
    let callers: std::collections::BTreeSet<String> = module_entry_candidates(
        owner,
        all_tests,
        workspace_root,
        reexport_index,
        alias_map,
        relation_index,
    )
    .iter()
    .flat_map(|candidate| {
        candidate_reached_entries(candidate, owner, reexport_index, alias_map, workspace_root)
            .into_iter()
            .filter_map(|entry| {
                if entry.decorated.is_some() {
                    return None;
                }
                let position = owner
                    .module_entries
                    .iter()
                    .position(|stored| stored == entry)?;
                let entry_owner = stand_ins.get(position)?;
                {
                    use super::classifier::body_calls_names;
                    let owner_names = callee_names_for_owner_in_test(
                        candidate.test,
                        owner,
                        None,
                        alias_map,
                        workspace_root,
                    );
                    let owner_name_refs: Vec<&str> =
                        owner_names.iter().map(String::as_str).collect();
                    let entry_reads = module_entry_test_assertion_reads_result(
                        candidate.test,
                        entry_owner,
                        owner,
                        reexport_index,
                        alias_map,
                        workspace_root,
                    );
                    let legacy_caller_assertion =
                        candidate.test.assertions.iter().any(may_read_a_call)
                            && !body_calls_names(&candidate.test.body_text, &owner_name_refs);
                    (entry_reads || legacy_caller_assertion).then(|| entry.display_name())
                }
            })
    })
    .collect();
    callers.into_iter().collect()
}

/// Only the source relationship is known. Reuse the direct-call binding guards
/// on a view of the import; never expose the redirect to the oracle, barrel or
/// module-entry graph as an ordinary runtime module identity.
fn build_entry_call(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    reexports: &ReExportIndex,
    map: &TsAliasMap,
    root: &Path,
) -> Option<TypeScriptRelationKind> {
    if !test.mocks_in_file.is_empty() {
        return None;
    }
    for (index, import) in test.imports_in_file.iter().enumerate() {
        if import.namespace || !is_relative_specifier(&import.source) {
            continue;
        }
        let Some(base) = relative_import_base(&test.file, &import.source) else {
            continue;
        };
        let module = normalized_path(&base);
        let Some(source) = map
            .own_build_entry(&test.file, &module)
            .and_then(|entry| entry.source.as_deref())
        else {
            continue;
        };
        if !normalized_path_eq(&owner.file, source) || file_module_exists(root, &module) {
            continue;
        }
        let mut imports = test.imports_in_file.to_vec();
        imports[index].source = relative_module_specifier(&test.file, source);
        let mut view = test.clone();
        view.imports_in_file = imports.into();
        if matches!(
            owner_call_relation(&view, owner, reexports, Some(map), Some(root)),
            Some(
                TypeScriptRelationKind::DirectOwnerCall
                    | TypeScriptRelationKind::ImportedOwnerCall
                    | TypeScriptRelationKind::ImportAliasOwnerCall
            )
        ) {
            return Some(TypeScriptRelationKind::PackageBuildSource);
        }
    }
    None
}

/// What decides the order of related tests before any tie-break: how the test
/// is related to the owner, then its strongest assertion.
pub(super) fn candidate_rank(candidate: &TypeScriptRelatedCandidate<'_>) -> (u8, u8) {
    (
        candidate.relation.rank(),
        strongest_assertion(&candidate.test.assertions)
            .map_or(0, |assertion| assertion.oracle_strength.rank()),
    )
}

pub(crate) fn sort_related_candidates(
    candidates: &mut [TypeScriptRelatedCandidate<'_>],
    owner_file: &Path,
) {
    candidates.sort_by(|left, right| {
        // Candidate ordering has no changed line here, so it keeps the
        // strength-only rank (#5525 changes the row projection, not the
        // related-test ranking).
        candidate_rank(right)
            .cmp(&candidate_rank(left))
            // #15626: among equally related, equally strong tests, the
            // owner's own module directory comes before a sibling module's
            // tests, so the first row and the `verify:` target name the
            // owner's tests rather than the alphabetically first directory.
            .then_with(|| {
                shared_directory_depth(owner_file, &right.test.file)
                    .cmp(&shared_directory_depth(owner_file, &left.test.file))
            })
            .then_with(|| left.test.file.cmp(&right.test.file))
            .then_with(|| left.test.line.cmp(&right.test.line))
            .then_with(|| left.test.name.cmp(&right.test.name))
    });
}

/// Number of leading directory components the owner file and a test file
/// share (`src/startOfWeek/index.ts` and `src/startOfWeek/test.ts` share two;
/// `src/getDefaultOptions/test.ts` shares one). Separators are normalized so
/// a Windows-shaped path ranks the same as its POSIX form.
pub(super) fn shared_directory_depth(owner_file: &Path, test_file: &Path) -> usize {
    let owner = normalized_path(owner_file);
    let test = normalized_path(test_file);
    let owner_dirs = owner.rsplit_once('/').map_or("", |(dir, _)| dir);
    let test_dirs = test.rsplit_once('/').map_or("", |(dir, _)| dir);
    owner_dirs
        .split('/')
        .zip(test_dirs.split('/'))
        .take_while(|(left, right)| !left.is_empty() && left == right)
        .count()
}

fn namespace_function_relation(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    namespace: &str,
    member: &str,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<TypeScriptRelationKind> {
    let view = test.reach_view();
    let test = view.as_ref().unwrap_or(test);
    let mocked = reexport_index.mocked_module_names(test, alias_map, workspace_root)?;
    let owner_module = normalized_module_path(&owner.file);
    test.imports_in_file.iter().find_map(|import| {
        let local = &import.local;
        if import.namespace
            || test.written_locals_in_file.contains(local)
            || !test
                .default_member_only_locals_in_file
                .iter()
                .any(|(root, called)| root == local && called == member)
        {
            return None;
        }
        let imported = import.imported.as_deref()?;
        let module = normalized_relative_import_module(
            &test.file,
            &import.source,
            alias_map,
            workspace_root,
        )?;
        let ExportResolution::Found(file, found) =
            reexport_index.resolve_export(&module, imported, 0, &mut Vec::new(), &|path| {
                mock_names_module(test, &mocked, path)
            })
        else {
            return None;
        };
        if file != owner_module
            || found != namespace
            || enclosing_scope_shadows(test, local)
            || local_identifier_declared_in_test_body(&test.body_text, local)
            || !namespace_functions::calls_member(&test.body_text, local, member)
        {
            return None;
        }
        Some(
            if reexport_index.canonical_module(&module) == owner_module {
                TypeScriptRelationKind::ImportedOwnerCall
            } else {
                TypeScriptRelationKind::ReExportChainFollowed
            },
        )
    })
}

pub(crate) fn owner_call_relation(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<TypeScriptRelationKind> {
    owner_call_relation_with_imports(test, owner, reexport_index, alias_map, workspace_root, None)
}

fn owner_call_relation_with_imports(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    positions: Option<&[usize]>,
) -> Option<TypeScriptRelationKind> {
    let view = test.reach_view();
    let test = view.as_ref().unwrap_or(test);
    if owner.source_text.is_some()
        && let Some((namespace, member)) = namespace_functions::member_name(owner)
    {
        return namespace_function_relation(
            test,
            owner,
            namespace,
            member,
            reexport_index,
            alias_map,
            workspace_root,
        );
    }
    if owner.owner_kind == OwnerKind::ModuleFunction {
        return module_initializer_observer_relation(test, owner, alias_map, workspace_root)
            .then_some(TypeScriptRelationKind::ModuleValueReference);
    }
    if owner.owner_kind == OwnerKind::Method {
        // A setter that defines the property on its instance leaves no getter
        // to read after `cart.total = 3` (#23432).
        if owner.method_kind == TypeScriptMethodKind::Getter
            && only_assigned_in_file(test, &owner.name)
            && reexport_index
                .prototype_writing_modules
                .contains(&normalized_module_path(&owner.file))
        {
            return None;
        }
        return receiver_owner_call_relation(test, owner, alias_map, workspace_root).then(|| {
            // A class reached through a barrel (#13592 B3) discloses the hop.
            if reexport_index.class_import_followed_barrel(test, owner, alias_map, workspace_root) {
                TypeScriptRelationKind::ReExportChainFollowed
            } else {
                TypeScriptRelationKind::ReceiverOwnerCall
            }
        });
    }
    if owner.owner_kind == OwnerKind::ClassMethod {
        return class_method_owner_call_relation(test, owner, alias_map, workspace_root).then(
            || {
                if reexport_index.class_import_followed_barrel(
                    test,
                    owner,
                    alias_map,
                    workspace_root,
                ) {
                    TypeScriptRelationKind::ReExportChainFollowed
                } else {
                    TypeScriptRelationKind::ClassMethodCall
                }
            },
        );
    }
    // Owner-module mock guard (issue #2269): when the test mocks the changed
    // owner's own module, every owner call below executes the mock, not the
    // changed code, so no owner-call relation may be credited — the same
    // guard the Method/ClassMethod/ModuleFunction paths above already apply.
    // The heuristic fallback may still link the test as advisory proximity
    // evidence (fail-closed: at most `weakly_exposed`).
    if test_mocks_owner_module(test, owner, alias_map, workspace_root) {
        return None;
    }
    // A factory owner whose import the barrel rewrite followed (#18349)
    // reaches the owner through the barrel, and discloses the hop as it did
    // before the rewrite made the import direct.
    let through_rewritten_barrel = reexport_index
        .class_barrel_locals
        .get()
        .is_some_and(|locals| !locals.is_empty())
        && test.imports_in_file.iter().any(|import| {
            !import.namespace
                && import.imported.as_deref() == Some(owner.name.as_str())
                && reexport_index.import_local_followed_barrel(test, &import.local)
                && import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
        });
    // #4103 shape 4: a `vi.spyOn`/`jest.spyOn` on the owner name combined
    // with a value fabrication (`.mockReturnValue(...)` /
    // `.mockImplementation(...)`) replaces the owner implementation — the
    // observed value is the fabrication, not the changed sink, so no trusted
    // owner-call relation may be credited. A bare spyOn (call-through) is
    // unaffected and still relates.
    if test_fabricates_owner_spy(test, owner, reexport_index) {
        return None;
    }
    if super::extend_plugin_reach::default_export_installed_by_test(
        test,
        owner,
        alias_map,
        workspace_root,
    ) {
        return Some(TypeScriptRelationKind::ImportedOwnerCall);
    }
    // #15939: the test file swaps the owner function on its
    // module object (`sinon.stub(ns, 'owner')`, `ns.owner = fake`, a spy
    // fabricated in a hook), so the calls below run the substitute.
    if super::function_replacement::owner_function_replaced_in_file(test, owner, reexport_index) {
        return None;
    }
    let observes_generic_call = || {
        test.assertions.iter().any(|assertion| {
            assertion
                .observed_expression
                .as_deref()
                .is_some_and(|observed| {
                    super::classifier::generic_owner_argument_list(observed, &owner.name).is_some()
                })
        })
    };
    if (contains_test_call_name(test, &owner.name)
        || observes_generic_call()
        || observes_wrapped_local_call(test, owner, alias_map, workspace_root))
        && !owner_name_shadowed_by_unrelated_import(test, owner, alias_map, workspace_root)
        // Shadow guard (#4102): a test body that declares its own
        // `function <owner>(...)` / `const <owner> = ...` (or a destructured
        // property binding of the name) calls the local declaration, not the
        // imported owner — do not credit DirectOwnerCall.
        && !local_identifier_declared_in_test_body(&test.body_text, &owner.name)
        && !enclosing_scope_shadows(test, &owner.name)
        && !owner_name_destructured_from_unrelated_source(test, owner, alias_map, workspace_root)
        // #4103 shape 1: a bare `ownerName(...)` only counts when a
        // declaration anchors the name to the owner (same file, or an import
        // of the owner from the owner's module).
        && direct_owner_call_has_declaration_anchor(test, owner, alias_map, workspace_root)
    {
        return Some(if through_rewritten_barrel {
            TypeScriptRelationKind::ReExportChainFollowed
        } else {
            TypeScriptRelationKind::DirectOwnerCall
        });
    }
    // A destructure guard can itself resolve another source, even for
    // an uncalled binding. Keep the full walk in that case. Positions
    // reference the original imports so identity guards still see all
    // siblings, including an uncalled second binding of a default object.
    let positions =
        positions.filter(|_| owner_name_destructure_bindings(test, &owner.name).is_empty());
    let imports = || {
        let all = &test.imports_in_file;
        let len = positions.map_or(all.len(), <[usize]>::len);
        (0..len).map(move |i| &all[positions.map_or(i, |indices| indices[i])])
    };
    // Non-namespace alias-rename: `import { OriginalName as local }` from the
    // owner file and `local(...)` in the test body.  Shadow guard: if `local`
    // is re-declared inside the test body the `cv(...)` call reaches the shadow,
    // not the owner — do NOT credit `ImportAliasOwnerCall` in that case.
    if named_import_owner_locals_from(imports(), test, owner, alias_map, workspace_root)
        .into_iter()
        .any(|local| local != owner.name)
    {
        return Some(if through_rewritten_barrel {
            TypeScriptRelationKind::ReExportChainFollowed
        } else {
            TypeScriptRelationKind::ImportAliasOwnerCall
        });
    }
    let calls_owner = |import: &TypeScriptImport| {
        import_references_owner_call(
            import,
            test,
            owner,
            reexport_index,
            alias_map,
            workspace_root,
        )
    };
    // Named (or namespace) import of the owner from the owner's module with a
    // call through the import's local binding. The same identity guards as the
    // direct-call arm apply: a body-local declaration of the import's local
    // name (#4102 shape 4 / #4103 shape 4 relation side) shadows the call, and
    // a body-local destructure of the owner name from an unrelated source
    // (#4103 shape 1) binds the bare call to that source — neither may be
    // credited as an imported owner call.
    if imports().any(|import| {
        if !import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root) {
            return false;
        }
        if local_identifier_declared_in_test_body(&test.body_text, &import.local)
            || enclosing_scope_shadows(test, &import.local)
        {
            return false;
        }
        if !import.namespace
            && owner_name_destructured_from_unrelated_source(test, owner, alias_map, workspace_root)
        {
            return false;
        }
        if default_object_second_binding(import, test, owner, alias_map, workspace_root) {
            return false;
        }
        calls_owner(import)
    }) {
        // A namespace import synthesized from `export * as ns from` reached
        // the owner through a re-export, so it discloses as one.
        let through_namespace_reexport = test.imports_in_file.iter().any(|import| {
            import.imported.as_deref() == Some(NAMESPACE_REEXPORT_IMPORTED)
                && import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
                && calls_owner(import)
        });
        return Some(if through_namespace_reexport || through_rewritten_barrel {
            TypeScriptRelationKind::ReExportChainFollowed
        } else {
            TypeScriptRelationKind::ImportedOwnerCall
        });
    }
    // Dynamic `const m = await import("./owner")` member access (#4103
    // under-credit): the import expression produces no static import record,
    // so the namespace arm above cannot see it. When the test body itself
    // binds the awaited import to a local and calls the owner through that
    // local, the resolved specifier anchors the same identity the require()
    // namespace form already credits.
    // Default-import credit (`import ride from './owner'` + `ride(...)`,
    // #4104-B) is owned by `import_references_owner_call` above via
    // `owner.exported_as_default` (landed with #4137); a separate arm here
    // would duplicate it.
    if dynamic_import_member_call(test, owner, alias_map, workspace_root) {
        return Some(TypeScriptRelationKind::ImportedOwnerCall);
    }
    // Bounded re-export tracing (RIPR-SPEC-0095):
    // If the test imports a name from a barrel (named `export { N } from` or
    // `export * from` hops, including a directory specifier that resolves to
    // its `index` module) whose chain lands on the owner's own export, credit
    // the test via re_export_chain_followed. At most `MAX_REEXPORT_HOPS` hops
    // are followed; deeper, cyclic or ambiguous chains stay uncredited
    // (fail-closed). The index also carries the owner file's OWN rename exports
    // (`export { ownerName as alias }`), so `import { alias } from
    // './owner-file'` resolves back to the owner name (#4104-B).
    if !reexport_owner_call_locals_from(
        imports(),
        test,
        owner,
        reexport_index,
        alias_map,
        workspace_root,
    )
    .is_empty()
    {
        return Some(TypeScriptRelationKind::ReExportChainFollowed);
    }
    // ES namespace import of a barrel, `lib.owner(...)` (#15923).
    if barrel_namespace_receivers(test, owner).iter().any(|local| {
        contains_member_call_name(&test.body_text, local, &owner.name)
            && !local_identifier_declared_in_test_body(&test.body_text, local)
            && !enclosing_scope_shadows(test, local)
    }) {
        return Some(TypeScriptRelationKind::ReExportChainFollowed);
    }
    // A call through `export * as ns` links, `z.core.util.owner(...)` (#18086).
    if barrel_namespace_chain_calls(test, owner)
        .iter()
        .any(|(local, path)| {
            contains_namespace_chain_call(&test.body_text, local, path)
                && !local_identifier_declared_in_test_body(&test.body_text, local)
                && !enclosing_scope_shadows(test, local)
        })
    {
        return Some(TypeScriptRelationKind::ReExportChainFollowed);
    }
    // CommonJS barrel reached through a `require()` namespace (#15284).
    if imports().any(|import| {
        reexport_index.require_namespace_reaches_owner(
            test,
            import,
            owner,
            alias_map,
            workspace_root,
        )
    }) {
        return Some(TypeScriptRelationKind::ReExportChainFollowed);
    }
    // CommonJS `const { owner } = require('<barrel>')` in the test body
    // (#6940): the body-local twin of a named import of the barrel.
    if owner_name_required_through_reexport(test, owner, reexport_index, alias_map, workspace_root)
    {
        return Some(TypeScriptRelationKind::ReExportChainFollowed);
    }
    None
}

/// The locals of every named or default import that reaches `owner` through a
/// bounded re-export chain (RIPR-SPEC-0095): a barrel (`export { owner } from`,
/// `export * from`, a directory `index`), a renamed re-export (`export { owner
/// as alias } from`), or the owner file's own rename export. Each local is
/// called as `local(` (or, in a `.tsx`/`.jsx` test, rendered as `<Local .../>`,
/// #18082) in the body and not shadowed. These calls give the test
/// its `ReExportChainFollowed` relation, and the predicate boundary witness
/// reads the same locals as owner spellings (#16470): one binding rule.
pub(crate) fn reexport_owner_call_locals<'t>(
    test: &'t TypeScriptTest,
    owner: &TypeScriptOwner,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<&'t str> {
    reexport_owner_call_locals_from(
        test.imports_in_file.iter(),
        test,
        owner,
        reexport_index,
        alias_map,
        workspace_root,
    )
}

fn reexport_owner_call_locals_from<'t>(
    imports: impl Iterator<Item = &'t TypeScriptImport>,
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<&'t str> {
    imports
        .filter(|import| {
            if import.namespace {
                return false; // namespace imports don't map cleanly to a single exported name
            }
            let Some(imported_name) = import.imported.as_deref() else {
                return false;
            };
            if imported_name == "default"
                && (!owner.exported_as_default || owner.commonjs_default_export)
            {
                return false;
            }
            // The local alias in the test is what gets called; check the call
            // site. A `.tsx`/`.jsx` test may render it as `<Local .../>`,
            // the same call the direct-import arm credits (#15295, #18082).
            let local = &import.local;
            if !contains_call_or_jsx_name(test, local) {
                return false;
            }
            // Shadow guard (#4102): a test-body declaration of the local name
            // reaches the shadow, not the re-exported owner.
            // A body-local destructuring that names the local (`const { d }
            // = helpers`) shadows it too, for a named import as for a default
            // one (#16470).
            if local_identifier_declared_in_test_body(&test.body_text, local)
                || local_destructured_in_test_body(&test.body_text, local)
                || (imported_name == "default" && body_declares_class_named(&test.body_text, local))
            {
                return false;
            }
            // An enclosing `describe`/`beforeEach` binding of the local name
            // shadows the import for every test in that scope.
            if enclosing_scope_shadows(test, local) {
                return false;
            }
            // `vi.spyOn(module, 'alias').mockReturnValue(..)` replaces what a
            // call of the alias returns (#21415).
            if imported_name != owner.name
                && (test_spies_owner_with_fabrication_for_owner(test, imported_name, false)
                    || super::function_replacement::exported_name_replaced_in_file(
                        test,
                        imported_name,
                    ))
            {
                return false;
            }
            reexport_index.resolve_to_owner(
                test,
                &import.source,
                imported_name,
                owner,
                alias_map,
                workspace_root,
            )
        })
        .map(|import| import.local.as_str())
        .collect()
}

/// Whether the test calls an exported name of the owner's module that reaches
/// the owner (`TypeScriptOwner::module_entries`). Each entry is checked as if
/// it were the changed owner, so the test must satisfy every identity gate a
/// direct or imported owner call does (declaration anchor, shadowing, mocks,
/// spy fabrication, import source). The stand-in owner carries no entries of
/// its own: chains across modules are resolved once, up front, by
/// [`ReExportIndex::cross_module_entries`] (#13592).
fn module_entry_relation_kind(
    owner: &TypeScriptOwner,
    reached: &[usize],
) -> Option<TypeScriptRelationKind> {
    // A test that reaches the owner through any ordinary entry keeps the weak
    // `ModuleEntryCall` reading; `DecoratedMethodCall` holds only when every
    // entry the test reaches is a decorated method.
    let entries = || {
        reached
            .iter()
            .filter_map(|position| owner.module_entries.get(*position))
    };
    let ordinary = entries().any(|entry| entry.decorated.is_none());
    let decorated = entries().any(|entry| entry.decorated.is_some());
    match (ordinary, decorated) {
        (true, _) => Some(TypeScriptRelationKind::ModuleEntryCall),
        (false, true) => Some(TypeScriptRelationKind::DecoratedMethodCall),
        (false, false) => None,
    }
}

/// Bit set over `owner.module_entries` positions; `None` when a position does
/// not fit, so a consumer recomputes instead of reading a truncated set.
pub(crate) fn entry_position_mask(positions: &[usize]) -> Option<u64> {
    positions.iter().try_fold(0u64, |mask, position| {
        u32::try_from(*position)
            .ok()
            .and_then(|shift| 1u64.checked_shl(shift))
            .map(|bit| mask | bit)
    })
}

/// The owner's module entries a candidate reaches: the positions recorded
/// when the candidate was related, or, for a candidate built without them,
/// recomputed through the same gates.
///
/// Invariant: admission evaluates only the positions whose stand-in lists the
/// test in `RelationIndex::candidate_indices`, and the fallback evaluates every
/// position. The two agree because `candidate_indices` is a complete
/// pre-filter (#10028): it drops only tests that `owner_call_relation` cannot
/// relate to that stand-in, so the extra positions the fallback checks all
/// fail the same gate.
pub(crate) fn candidate_reached_entries<'o>(
    candidate: &TypeScriptRelatedCandidate<'_>,
    owner: &'o TypeScriptOwner,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<&'o TypeScriptModuleEntry> {
    if let Some(mask) = candidate.reached_entries() {
        return owner
            .module_entries
            .iter()
            .enumerate()
            .filter(|(position, _)| {
                u32::try_from(*position)
                    .ok()
                    .and_then(|shift| 1u64.checked_shl(shift))
                    .is_some_and(|bit| mask & bit != 0)
            })
            .map(|(_, entry)| entry)
            .collect();
    }
    let stand_ins = module_entry_stand_ins(owner);
    let all: Vec<usize> = (0..owner.module_entries.len()).collect();
    let package_scope = workspace_root.map(|root| OwnerPackageScope::new(&owner.file, root));
    reaching_module_entry_positions(
        candidate.test,
        owner,
        &stand_ins,
        &all,
        reexport_index,
        alias_map,
        package_scope.as_ref(),
    )
    .into_iter()
    .filter_map(|position| owner.module_entries.get(position))
    .collect()
}

/// `true` when the candidate reaches the owner only through exports of OTHER
/// modules that call it by an imported binding (#13592): every entry the test
/// reaches is cross-module. Such reach is two modules removed from the
/// assertion, so the classifier reads it as unknown whatever the oracle.
pub(crate) fn module_entry_reach_is_cross_module_only(
    candidate: &TypeScriptRelatedCandidate<'_>,
    owner: &TypeScriptOwner,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let reached =
        candidate_reached_entries(candidate, owner, reexport_index, alias_map, workspace_root);
    !reached.is_empty() && reached.iter().all(|entry| entry.cross_module.is_some())
}

/// `true` when every entry the candidate reaches is one whose reach static
/// evidence cannot follow to the assertion: an export of another module, or
/// a path through a closure edge (#13592). A weak oracle there is unknown
/// too, never an actionable gap.
pub(crate) fn module_entry_reach_is_opaque_only(
    candidate: &TypeScriptRelatedCandidate<'_>,
    owner: &TypeScriptOwner,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let reached =
        candidate_reached_entries(candidate, owner, reexport_index, alias_map, workspace_root);
    !reached.is_empty()
        && reached
            .iter()
            .all(|entry| entry.cross_module.is_some() || entry.closure)
}

/// `true` when the candidate reaches the owner through at least one entry
/// whose path passes a closure edge (#13592).
pub(crate) fn module_entry_reach_includes_closure(
    candidate: &TypeScriptRelatedCandidate<'_>,
    owner: &TypeScriptOwner,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    candidate_reached_entries(candidate, owner, reexport_index, alias_map, workspace_root)
        .iter()
        .any(|entry| entry.closure)
}

/// `true` when the candidate reaches the owner through at least one export of
/// another module (#13592); with [`module_entry_reach_is_cross_module_only`]
/// false for some candidate, the reach is mixed.
pub(crate) fn module_entry_reach_includes_cross_module(
    candidate: &TypeScriptRelatedCandidate<'_>,
    owner: &TypeScriptOwner,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    candidate_reached_entries(candidate, owner, reexport_index, alias_map, workspace_root)
        .iter()
        .any(|entry| entry.cross_module.is_some())
}

/// The owner with what a stand-in never reads dropped (its entries, source
/// text and parameters), so building a stand-in per entry clones only names
/// and paths.
fn owner_skeleton(owner: &TypeScriptOwner) -> TypeScriptOwner {
    let mut skeleton = owner.clone();
    skeleton.module_entries = Vec::new();
    skeleton.source_text = None;
    skeleton.params = Vec::new();
    skeleton
}

/// One stand-in owner per `owner.module_entries` position, built once.
pub(crate) fn module_entry_stand_ins(owner: &TypeScriptOwner) -> Vec<TypeScriptOwner> {
    let skeleton = owner_skeleton(owner);
    owner
        .module_entries
        .iter()
        .map(|entry| module_entry_owner(&skeleton, entry))
        .collect()
}

/// The positions, among `positions`, of the owner's module entries this test
/// calls through every identity gate. `stand_ins` is
/// [`module_entry_stand_ins`] of `owner`.
fn reaching_module_entry_positions(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    stand_ins: &[TypeScriptOwner],
    positions: &[usize],
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    package_scope: Option<&OwnerPackageScope<'_>>,
) -> Vec<usize> {
    let workspace_root = package_scope.map(|scope| scope.workspace_root);
    let in_owner_package = package_scope.is_none_or(|scope| scope.contains(&test.file));
    // A factory requires a getter read. Outside the owner package only a verified
    // cross-module entry can carry the call. Apply these gates before comparing
    // test bodies for replacements, including when a position mask overflows.
    let mut eligible = positions
        .iter()
        .filter_map(|&position| {
            let entry = owner.module_entries.get(position)?;
            if entry.instance_factory || (!in_owner_package && entry.cross_module.is_none()) {
                return None;
            }
            Some((position, entry, stand_ins.get(position)?))
        })
        .peekable();
    if eligible.peek().is_none() {
        return Vec::new();
    }
    // A test that replaces the changed method, or a sibling on the chain to it,
    // runs the replacement and not the class code (#9942): a spy that fabricates
    // the value, an assignment on an instance or the prototype, or a
    // `defineProperty`. A bare call-through spy still runs the real method.
    // Asked last, because it searches the body once for every sibling and most
    // tests reach no entry (#11613).
    let replaced = || {
        owner
            .module_entries
            .iter()
            .any(|entry| entry.class_member.is_some())
            && std::iter::once(owner.name.as_str())
                .chain(
                    owner
                        .module_entries
                        .iter()
                        .filter(|entry| entry.class_member.is_some())
                        .map(|entry| entry.name.as_str()),
                )
                .any(|name| {
                    test_spies_owner_with_fabrication_for_owner(test, name, false)
                        || super::method_replacement_guard::class_entry_replaced_in_test(test, name)
                })
    };
    let reached: Vec<usize> = eligible
        .filter_map(|(position, entry, stand_in)| {
            // A function-valued property of an exported object (#18333) is
            // reached by `local.property(...)`, never by calling the object.
            if let Some(property) = entry.object_property.as_deref() {
                return object_property_entry_called(
                    test,
                    stand_in,
                    property,
                    alias_map,
                    workspace_root,
                )
                .then_some(position);
            }
            // A test that fabricates the exported class or the member
            // (`vi.spyOn(mod, "Queue").mockImplementation(...)`) runs the
            // fabrication, not the member's code (#17560).
            if let Some(member) = entry.exported_class.as_ref() {
                let class_file = entry
                    .cross_module
                    .as_ref()
                    .map(|link| link.file.as_path())
                    .unwrap_or(owner.file.as_path());
                if test_fabricated_spy_targets_exported_class_module(
                    test,
                    &member.class_name,
                    member.default_export,
                    class_file,
                    alias_map,
                    workspace_root,
                ) || test_spies_owner_with_fabrication_for_owner(test, &entry.name, false)
                {
                    return None;
                }
            }
            // A test that mocks or fabricates a module or binding on the
            // cross-module chain runs the replacement, not the changed code.
            if let Some(link) = entry.cross_module.as_ref()
                && (link
                    .via_modules
                    .iter()
                    .any(|module| test_mocks_module(test, module, alias_map, workspace_root))
                    || link
                        .chain_names
                        .iter()
                        .any(|name| test_spies_owner_with_fabrication_for_owner(test, name, false)))
            {
                return None;
            }
            if entry.callback_factory.as_ref().is_some_and(|factory| {
                callback_product_passed(
                    test,
                    owner,
                    stand_in,
                    factory,
                    reexport_index,
                    alias_map,
                    workspace_root,
                )
            }) {
                return Some(position);
            }
            let receiver = entry
                .cross_module
                .as_ref()
                .and_then(|link| link.receiver.as_ref());
            if let Some(TypeScriptImportReceiver::StaticClass(_)) = receiver {
                let view = test.reach_view();
                let test = view.as_ref().unwrap_or(test);
                let receiver_names =
                    class_names_for_class_method_owner(test, stand_in, alias_map, workspace_root);
                let masked = classifier::ts_mask_literals_and_comments(&test.body_text);
                if !receiver_names.iter().any(|name| {
                    test.stable_static_class_imports
                        .iter()
                        .any(|stable| stable == name)
                        && mock_payload_guard::identifier_offsets(&masked, name)
                            .into_iter()
                            .any(|at| {
                                let tail = &masked[at + name.len()..];
                                [".", "?.", "!."].into_iter().any(|dot| {
                                    tail.strip_prefix(dot)
                                        .and_then(|member| member.strip_prefix(&stand_in.name))
                                        .is_some_and(|rest| rest.starts_with('('))
                                })
                            })
                }) {
                    return None;
                }
            }
            if let Some(TypeScriptImportReceiver::Namespace) = receiver {
                let (namespace, member) = entry.name.split_once('.')?;
                return namespace_function_relation(
                    test,
                    stand_in,
                    namespace,
                    member,
                    reexport_index,
                    alias_map,
                    workspace_root,
                )
                .map(|_| position);
            }
            owner_call_relation(test, stand_in, reexport_index, alias_map, workspace_root)
                .is_some_and(TypeScriptRelationKind::uses_oracle)
                .then_some(position)
        })
        .collect();
    if reached.is_empty() || replaced() {
        return Vec::new();
    }
    reached
}

/// A test passes the product of `factory(owner)` to another call (#18334).
/// The consumer may invoke the callback. This is only a closure path.
fn callback_product_passed(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    entry: &TypeScriptOwner,
    factory: &super::module_entries::CallbackFactory,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    if !matches!(
        owner.owner_kind,
        OwnerKind::Function | OwnerKind::ArrowFunction
    ) || test_mocks_owner_module(test, owner, alias_map, workspace_root)
        || test.member_replacements_in_file.iter().any(|name| {
            name == super::tests_extract::MEMBER_REPLACEMENT_ANY
                || name == &owner.name
                || name == &entry.name
                || name == &factory.name
                || factory
                    .decorator
                    .as_ref()
                    .is_some_and(|decorator| &decorator.name == name)
                || (factory.decorator.is_some() && matches!(name.as_str(), "Object" | "assign"))
        })
    {
        return false;
    }
    if let Some((source, key)) = factory
        .decorator
        .as_ref()
        .and_then(|d| d.symbol_import.as_ref())
    {
        let Some(module) =
            normalized_relative_import_module(&owner.file, source, alias_map, workspace_root)
        else {
            return false;
        };
        let mocked = |module: &str| test_mocks_module(test, module, alias_map, workspace_root);
        let ExportResolution::Found(module, name) =
            reexport_index.resolve_export(&module, key, 0, &mut Vec::new(), &mocked)
        else {
            return false;
        };
        if test.member_replacements_in_file.iter().any(|replaced| {
            replaced == key || replaced == &name || matches!(replaced.as_str(), "Symbol" | "for")
        }) || !reexport_index.symbol_exports.contains(&(module, name))
        {
            return false;
        }
    }
    let body = test.reach_body_text.as_deref().unwrap_or(&test.body_text);
    let masked = super::classifier::ts_mask_literals_and_comments(body);
    test.imports_in_file.iter().any(|import| {
        if !import_source_matches_owner(import, &test.file, entry, alias_map, workspace_root)
            || !callback_import_is_stable(test, &masked, &import.local)
        {
            return false;
        }
        let binding = if import.namespace && !entry.commonjs_whole_function {
            format!("{}.{}", import.local, entry.name)
        } else if !import.namespace && import.imported.as_deref() == Some(&entry.name) {
            import.local.clone()
        } else {
            return false;
        };
        masked.match_indices(&binding).any(|(start, _)| {
            let head = masked[..start].trim_end();
            let tail = masked[start + binding.len()..].trim_start();
            head.ends_with('(')
                && (tail.starts_with([')', ','])
                    && factory.result == super::module_entries::CallbackProductKind::Callback
                    && class_entries::callback_runs_synchronously(head)
                    || tail.starts_with(',')
                        && match_pattern_slot(
                            head,
                            &masked,
                            test,
                            reexport_index,
                            alias_map,
                            workspace_root,
                        ))
        })
    })
}

fn callback_import_is_stable(test: &TypeScriptTest, masked: &str, local: &str) -> bool {
    !enclosing_scope_shadows(test, local)
        && !local_identifier_declared_in_test_body(masked, local)
        && !super::tests_extract::identifier_written_strictly(masked, local)
        && !test
            .written_locals_in_file
            .iter()
            .any(|written| written == local)
}

/// The first pattern in `match(input).with(pattern, handler)`. A plain
/// `.with` on an array or a test-local object is a different consumer.
fn match_pattern_slot(
    head: &str,
    masked: &str,
    test: &TypeScriptTest,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let Some(receiver) = head
        .strip_suffix('(')
        .and_then(|head| head.trim_end().strip_suffix("with"))
        .and_then(|head| head.trim_end().strip_suffix('.'))
        .map(str::trim_end)
        .filter(|head| head.ends_with(')'))
    else {
        return false;
    };
    let Some(open) = class_entries::matching_open_paren(receiver, receiver.len() - 1) else {
        return false;
    };
    let callee = class_entries::before_type_arguments(receiver[..open].trim_end());
    test.imports_in_file.iter().any(|import| {
        if import.namespace
            || import.imported.as_deref() != Some("match")
            || !callee.ends_with(&import.local)
            || !has_member_call_boundary(callee, callee.len() - import.local.len())
            || callee[..callee.len() - import.local.len()]
                .trim_end()
                .ends_with('.')
            || !callback_import_is_stable(test, masked, &import.local)
            || test
                .member_replacements_in_file
                .iter()
                .any(|name| name == "with" || name == "match" || name == &import.local)
        {
            return false;
        }
        let Some(module) = normalized_relative_import_module(
            &test.file,
            &import.source,
            alias_map,
            workspace_root,
        ) else {
            return false;
        };
        let mocked = |module: &str| test_mocks_module(test, module, alias_map, workspace_root);
        matches!(
            reexport_index.resolve_export(&module, "match", 0, &mut Vec::new(), &mocked),
            ExportResolution::Found(_, _)
        )
    })
}

/// Whether `test` calls `property` of the exported object `stand_in` names
/// (an object property entry, #18333). The test file must bind the owner's
/// module exactly once, by a named import of the object, with no dynamic load
/// or barrel binding of it beside; must not mock the module; and must use the
/// import's local, across the whole file, only for static member calls and
/// reads (`stable_member_calls`), so no assignment, `Object.assign`, spy,
/// alias or argument can replace the property first. The test itself must
/// call `local.property(` with no local or enclosing binding of the name: a
/// call of another property, or of a shadowing object, runs other code.
pub(super) fn object_property_entry_called(
    test: &TypeScriptTest,
    stand_in: &TypeScriptOwner,
    property: &str,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let view = test.reach_view();
    let test = view.as_ref().unwrap_or(test);
    if test_mocks_owner_module(test, stand_in, alias_map, workspace_root) {
        return false;
    }
    let mut bindings = test.imports_in_file.iter().filter(|import| {
        import_source_matches_owner(import, &test.file, stand_in, alias_map, workspace_root)
    });
    let (Some(import), None) = (bindings.next(), bindings.next()) else {
        return false;
    };
    !import.namespace
        && import.imported.as_deref() == Some(stand_in.name.as_str())
        && !file_loads_owner_module(test, stand_in, alias_map, workspace_root)
        && !barrel_reaches_owner_module(import, test, stand_in)
        && test
            .default_member_only_locals_in_file
            .iter()
            .any(|(local, member)| *local == import.local && member == property)
        && !enclosing_scope_shadows(test, &import.local)
        && !local_identifier_declared_in_test_body(&test.body_text, &import.local)
        && contains_member_call_name(&test.body_text, &import.local, property)
}

/// The owner as a test of `entry` sees it: same module, the entry's exported
/// name, a plain callable, and no entries of its own.
pub(crate) fn module_entry_owner(
    owner: &TypeScriptOwner,
    entry: &TypeScriptModuleEntry,
) -> TypeScriptOwner {
    if let Some(decorated) = entry.decorated.as_ref() {
        // A method the decorator wraps: a test reaches it through a receiver
        // the test constructs, like any instance method of that class.
        return TypeScriptOwner {
            name: entry.name.clone(),
            owner_kind: OwnerKind::Method,
            class_name: Some(decorated.class_name.clone()),
            class_default_export: decorated.default_export,
            exported_as_default: false,
            default_object_keys: Vec::new(),
            default_object_unsafe_siblings: Vec::new(),
            method_kind: TypeScriptMethodKind::Ordinary,
            module_entries: Vec::new(),
            params: Vec::new(),
            arity: None,
            source_text: None,
            ..owner.clone()
        };
    }
    if let Some(member) = entry.exported_class.as_ref() {
        // A member of an exported class (#17560): a test reaches it by
        // constructing the class, calling the method or reading the getter on
        // a receiver it built, in the importing module for a cross-module
        // entry.
        return TypeScriptOwner {
            name: entry.name.clone(),
            file: entry
                .cross_module
                .as_ref()
                .map_or_else(|| owner.file.clone(), |link| link.file.clone()),
            owner_kind: OwnerKind::Method,
            class_name: Some(member.class_name.clone()),
            decorated: false,
            class_default_export: member.default_export,
            exported_as_default: false,
            default_object_keys: Vec::new(),
            default_object_unsafe_siblings: Vec::new(),
            commonjs_default_export: false,
            commonjs_whole_function: false,
            rebound_export_slots: Vec::new(),
            constructor_callback: false,
            method_kind: member.method_kind,
            module_entries: Vec::new(),
            params: Vec::new(),
            arity: None,
            source_text: None,
            ..owner.clone()
        };
    }
    if let Some(method_kind) = entry.class_member {
        // A sibling method of the owner's own class: a test reaches it
        // through a receiver the test constructs, like any instance method.
        return TypeScriptOwner {
            name: entry.name.clone(),
            owner_kind: OwnerKind::Method,
            exported_as_default: false,
            default_object_keys: Vec::new(),
            default_object_unsafe_siblings: Vec::new(),
            method_kind,
            module_entries: Vec::new(),
            params: Vec::new(),
            arity: None,
            source_text: None,
            ..owner.clone()
        };
    }
    let static_class = match entry
        .cross_module
        .as_ref()
        .and_then(|link| link.receiver.as_ref())
    {
        Some(TypeScriptImportReceiver::StaticClass(name)) => Some(name.clone()),
        _ => None,
    };
    TypeScriptOwner {
        name: entry.name.clone(),
        // A cross-module entry is an export of the importing module.
        file: entry
            .cross_module
            .as_ref()
            .map_or_else(|| owner.file.clone(), |link| link.file.clone()),
        owner_kind: if static_class.is_some() {
            OwnerKind::ClassMethod
        } else {
            OwnerKind::Function
        },
        class_name: static_class,
        exported_as_default: entry.exported_as_default,
        class_default_export: false,
        default_object_keys: Vec::new(),
        default_object_unsafe_siblings: Vec::new(),
        // A CommonJS whole export is bound by `require(...)` itself (#16369).
        commonjs_default_export: entry.commonjs_whole,
        commonjs_whole_function: entry.commonjs_whole,
        rebound_export_slots: Vec::new(),
        constructor_callback: false,
        method_kind: TypeScriptMethodKind::Ordinary,
        module_entries: Vec::new(),
        params: Vec::new(),
        arity: None,
        source_text: None,
        ..owner.clone()
    }
}

pub(crate) fn module_initializer_observer_relation(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    if owner.owner_kind != OwnerKind::ModuleFunction
        || test_mocks_owner_module(test, owner, alias_map, workspace_root)
    {
        return false;
    }
    if normalized_module_path(&test.file) == normalized_module_path(&owner.file)
        && !local_identifier_declared_in_test_body(&test.body_text, &owner.name)
        && expect_actual_references_identifier(&test.body_text, &owner.name)
    {
        return true;
    }
    test.imports_in_file.iter().any(|import| {
        if !import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root) {
            return false;
        }
        if binds_whole_value(import, owner) {
            return !local_identifier_declared_in_test_body(&test.body_text, &import.local)
                && expect_actual_references_identifier(&test.body_text, &import.local);
        }
        if import.namespace {
            return import_of_owner_name_reaches_declaration(&owner.name, owner)
                && expect_actual_references_member(&test.body_text, &import.local, &owner.name);
        }
        import.imported.as_deref() == Some(owner.name.as_str())
            && import_of_owner_name_reaches_declaration(&owner.name, owner)
            && !local_identifier_declared_in_test_body(&test.body_text, &import.local)
            && expect_actual_references_identifier(&test.body_text, &import.local)
    })
}

/// Whether the import binds the whole export of the owner's module, and that is
/// the constant `owner` (#22713): `import codes from`, or `const codes =
/// require(...)` of a file that ends with `module.exports = codes`.
fn binds_whole_value(import: &TypeScriptImport, owner: &TypeScriptOwner) -> bool {
    owner.owner_kind == OwnerKind::ModuleFunction
        && owner.exported_as_default
        && import.imported.as_deref() == Some("default")
        && (!import.namespace || owner.commonjs_default_export)
}

/// Heuristic reach for a module-level value (`export const stop =
/// Symbol('stop')`, #8568): the test imports the changed binding from the
/// owner's own module and uses it as a value anywhere in its body (an
/// argument, an array element, a return value), not only as the direct
/// subject of `expect(...)` (which `module_initializer_observer_relation`
/// credits as an oracle). The use proves the test loads and consumes the
/// binding; it does not prove an assertion observes the initializer, so the
/// relation is uncertain and never lends oracle credit.
///
/// Identity gates: the import specifier must resolve to the owner module, the
/// imported name must be the owner (or the module default when the owner is
/// the default export), the local must not be re-declared in the test body,
/// the owner module must not be mocked, and the reference must sit outside
/// comments and string literals and not be a member property or object key.
fn module_value_use_relation(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    if test_mocks_owner_module(test, owner, alias_map, workspace_root) {
        return false;
    }
    // Mask comments, string/template text and regexes (including trailing
    // `//` and multi-line forms) so only code references count.
    let masked = super::classifier::ts_mask_literals_and_comments(&test.body_text);
    let body = masked.as_str();
    test.imports_in_file.iter().any(|import| {
        let direct =
            import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root);
        if (!direct && !import.namespace) || enclosing_scope_shadows(test, &import.local) {
            return false;
        }
        if direct && binds_whole_value(import, owner) {
            return !local_identifier_declared_in_test_body(body, &import.local)
                && contains_identifier_reference(body, &import.local);
        }
        if import.namespace {
            if !import_of_owner_name_reaches_declaration(&owner.name, owner) {
                return false;
            }
            if direct && contains_member_reference(body, &import.local, &owner.name) {
                return !local_identifier_declared_in_test_body(body, &import.local);
            }
            // nanoid forwards urlAlphabet through both namespace entry points.
            // A bare read of the selected value supplies no call or oracle.
            return destructured_namespace_binding(import, test, owner)
                && contains_identifier_reference(body, &owner.name)
                && !local_identifier_declared_in_test_body(body, &import.local)
                && (direct
                    || reexport_index.resolve_to_owner(
                        test,
                        &import.source,
                        &owner.name,
                        owner,
                        alias_map,
                        workspace_root,
                    ));
        }
        import.imported.as_deref().is_some_and(|imported| {
            (imported == owner.name && import_of_owner_name_reaches_declaration(imported, owner))
                || (imported == "default"
                    && owner.exported_as_default
                    && !owner.commonjs_whole_function)
        }) && !local_identifier_declared_in_test_body(body, &import.local)
            && contains_identifier_reference(body, &import.local)
    })
}

/// `true` when the test imports a binding whose local name is `class_name`
/// and that binding is not the owner's own class: a namespace import, a
/// source that does not resolve to the owner's module, a name imported from
/// the owner's module under a different exported name, or a default import of
/// the owner's module when the owner is not its default export.
fn class_name_bound_to_other_import(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    class_name: &str,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    test.imports_in_file.iter().any(|import| {
        if import.local != class_name {
            return false;
        }
        // A CommonJS whole-export class is bound by the `require()` record
        // alone (a default-named namespace binding); an ES class by a named
        // or default import.
        let is_owner_import =
            import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
                && if owner.class_default_export && owner.commonjs_default_export {
                    import.namespace && import.imported.as_deref() == Some("default")
                } else {
                    !import.namespace
                        && ((!owner.class_default_export
                            && import.imported.as_deref() == Some(class_name))
                            || (owner.class_default_export
                                && import.imported.as_deref() == Some("default")))
                };
        !is_owner_import
    })
}

/// `true` when the body declares `class <name>` (the lexical shadow scan
/// recognizes `const|let|var|function` declarators, not class declarations).
fn body_declares_class_named(body_text: &str, name: &str) -> bool {
    let masked = super::classifier::ts_mask_literals_and_comments(body_text);
    masked.match_indices("class").any(|(at, keyword)| {
        let is_ident = |c: char| crate::analysis::is_name_letter(c) || c == '_' || c == '$';
        let before_ok = masked
            .get(..at)
            .and_then(|before| before.chars().next_back())
            .is_none_or(|c| !is_ident(c));
        let rest = &masked[at + keyword.len()..];
        let trimmed = rest.trim_start();
        before_ok
            && trimmed.len() < rest.len()
            && trimmed.starts_with(name)
            && trimmed[name.len()..]
                .chars()
                .next()
                .is_none_or(|c| !is_ident(c))
    })
}

/// `true` when the test body or an enclosing scope declares its own binding
/// named `class_name` (a local `class`/`const`, a parameter), so a bare
/// `new <name>()` reaches that binding and not the owner's class.
fn class_name_shadowed_in_test(test: &TypeScriptTest, class_name: &str) -> bool {
    local_identifier_declared_in_test_body(&test.body_text, class_name)
        || body_declares_class_named(&test.body_text, class_name)
        || test
            .scope_bindings
            .iter()
            .any(|binding| binding.name == class_name)
}

/// A test may bind `Promise` or replace the method it calls (#22431).
/// Only the built-in wrapper tells us the type of its result.
pub(super) fn test_binds_promise(test: &TypeScriptTest, method: &str) -> bool {
    class_name_shadowed_in_test(test, "Promise")
        || local_destructured_in_test_body(&test.body_text, "Promise")
        || test
            .imports_in_file
            .iter()
            .any(|import| import.local == "Promise")
        || test
            .written_locals_in_file
            .iter()
            .any(|name| name == "Promise")
        || {
            // Member writes leave the binding untouched. A computed key
            // can name either method. Ignore comments, strings and calls.
            let code = super::classifier::ts_mask_literals_and_comments(&test.body_text);
            super::tests_extract::identifier_occurrences(&code, "Promise").any(|at| {
                let path = code[at + "Promise".len()..].trim_start();
                let matches = path.starts_with('[')
                    || path.strip_prefix('.').is_some_and(|member| {
                        member
                            .trim_start()
                            .strip_prefix(method)
                            .is_some_and(|tail| !tail.starts_with(is_javascript_identifier_char))
                    });
                matches && super::commonjs_default_class::member_chain_is_assigned(path)
            })
        }
}

/// Whether the test body holds the method's name at all. Every call form that
/// credits an ordinary or static method spells the name in the body, so a test
/// without it relates to nothing, whatever its imports, receivers and mocks
/// say. The relation index admits every test that names the class: this cheap
/// question comes first (#11613).
fn test_body_spells_method(test: &TypeScriptTest, owner: &TypeScriptOwner) -> bool {
    test.body_text.contains(owner.name.as_str())
}

pub(crate) fn receiver_owner_call_relation(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    if owner.owner_kind != OwnerKind::Method
        || (owner.method_kind == TypeScriptMethodKind::Ordinary
            && !test_body_spells_method(test, owner))
        || test_mocks_owner_module(test, owner, alias_map, workspace_root)
    {
        return false;
    }
    // Constructor owner (#4104-B): the changed constructor body runs on EVERY
    // construction, so a test that executes `new ClassName(...)` exercises it
    // directly — there is no member-call needle for a `constructor` name.
    if owner.method_kind == TypeScriptMethodKind::Constructor {
        // The bare class name below is a name match, not file identity. It
        // is kept inside the owner's package; a test in another workspace
        // package must construct the class through a same-file or resolved
        // import binding, or a same-named class there would lend it its
        // oracle (#4552 review).
        if workspace_root
            .is_some_and(|root| !OwnerPackageScope::new(&owner.file, root).contains(&test.file))
        {
            return constructor_names_for_method_owner(test, owner, alias_map, workspace_root)
                .iter()
                .any(|candidate| contains_new_expression_call(&test.body_text, candidate));
        }
        let mut constructor_names = Vec::new();
        // The bare class name is a name match inside the owner's package. When
        // the test imports a binding with that very name, the binding must be
        // the owner's own class; a same-named class of another module that
        // the test imports and constructs does not run this constructor
        // (#13726). Unbound and same-file names keep the bare-name fallback.
        if let Some(class_name) = owner.class_name.as_deref()
            && !class_name_bound_to_other_import(test, owner, class_name, alias_map, workspace_root)
            && !class_name_shadowed_in_test(test, class_name)
            && !local_destructured_from_elsewhere(
                test,
                class_name,
                &[class_name, "default"],
                // An unbound class name is credited by name alone, so a
                // module load keeps that reading whichever module it names.
                |_| true,
            )
        {
            constructor_names.push(class_name.to_string());
        }
        // Named-import aliases (`import { Url as Link }`) and resolved default
        // imports, exactly as the cross-package branch reads them (#13726).
        // Namespace members (`new shop.Url()`) are named there too but
        // `contains_new_expression_call` never matches a dotted name, so they
        // stay uncredited.
        for name in constructor_names_for_method_owner(test, owner, alias_map, workspace_root) {
            push_unique_string(&mut constructor_names, name);
        }
        // Default-import alias (review #4138): `import Bar from './cart'` +
        // `new Bar(...)` runs the constructor of `export default class Cart`
        // even though the class name never appears. The alias candidate is
        // resolved through the test's own default import of the owner module
        // and only when the owner's class IS that module's default export
        // (`class_default_export`); a locally re-declared alias constructs
        // the shadow, not the owner. A CommonJS whole-export class is not an
        // ES default: its `require()` binding is named by
        // `constructor_names_for_method_owner` above.
        if owner.class_default_export && !owner.commonjs_default_export {
            for import in &test.imports_in_file {
                if !import.namespace
                    && import.imported.as_deref() == Some("default")
                    && import_source_matches_owner(
                        import,
                        &test.file,
                        owner,
                        alias_map,
                        workspace_root,
                    )
                    && !local_identifier_declared_in_test_body(&test.body_text, &import.local)
                    && !body_declares_class_named(&test.body_text, &import.local)
                    && !local_destructured_from_elsewhere(
                        test,
                        &import.local,
                        &["default"],
                        |source| {
                            source_is_owner_module(test, source, owner, alias_map, workspace_root)
                        },
                    )
                {
                    constructor_names.push(import.local.clone());
                }
            }
        }
        return constructor_names
            .iter()
            .any(|candidate| contains_new_expression_call(&test.body_text, candidate));
    }
    let constructor_names =
        constructor_names_for_method_owner(test, owner, alias_map, workspace_root);
    // A replaced member (`c.apply = fake`, a `spyOn`/`stub` naming it) runs
    // the replacement, not the method as written (#15950, #6980). A getter
    // has its own, wider rule below.
    if owner.method_kind != TypeScriptMethodKind::Getter
        && super::method_replacement_guard::method_replaced_in_test(test, &owner.name, || {
            owner_class_names(test, owner, alias_map, workspace_root)
        })
    {
        return false;
    }
    let receiver_names = constructed_method_receivers(test, &constructor_names);
    // A spied, mocked or replaced accessor (`vi.spyOn(Url.prototype,
    // "origin", "get").mockReturnValue(...)`) is not the getter as written,
    // so neither reading nor calling through it can notice a mutation of the
    // getter body (#13726). Checked before any call or read needle: fail
    // closed on any file-wide replacement, spy or member assignment that
    // names the getter.
    if owner.method_kind == TypeScriptMethodKind::Getter && getter_replaced_in_test(test, owner) {
        return false;
    }
    if receiver_names
        .iter()
        .any(|receiver| contains_member_call_name(&test.body_text, receiver, &owner.name))
        || contains_inline_new_member_call(&test.body_text, &constructor_names, &owner.name)
    {
        return true;
    }
    // Getter owner (#4104-B): a getter is INVOKED by reading the property on
    // a constructed receiver (`expect(cart.total).toBe(80)` runs the `get
    // total()` body), so a member READ on the receiver is the honest call
    // needle. Ordinary methods keep the call-only requirement: a bare
    // property read does not execute them.
    if owner.method_kind == TypeScriptMethodKind::Getter {
        return receiver_names
            .iter()
            .any(|receiver| contains_member_read_name(&test.body_text, receiver, &owner.name))
            || contains_inline_new_member_read(&test.body_text, &constructor_names, &owner.name)
            || receiver_matcher_key_getter_read(
                test,
                &receiver_names,
                &constructor_names,
                &owner.name,
            )
            || factory_built_getter_read(test, owner, alias_map, workspace_root);
    }
    factory_built_method_call(test, owner, alias_map, workspace_root)
}

/// Locals that hold an instance built by one of `constructor_names`: a
/// body `const cart = new Cart()` that is never rebound, or a receiver built
/// in the enclosing scope (`const cart = new Cart()` in a `describe`, `cart =
/// new Cart()` in a `beforeEach`) that the body neither declares nor
/// reassigns.
fn constructed_method_receivers(
    test: &TypeScriptTest,
    constructor_names: &[String],
) -> Vec<String> {
    let mut receiver_names = unrebound_constructed_receivers(&test.body_text, constructor_names);
    for binding in test.scope_bindings.iter() {
        let body = binding_scan_body(test, binding);
        if binding
            .constructed_by
            .as_ref()
            .is_some_and(|constructor| constructor_names.contains(constructor))
            && !local_identifier_declared_in_test_body(body, &binding.name)
            && !super::tests_extract::identifier_written_in(body, &binding.name)
        {
            push_unique_string(&mut receiver_names, binding.name.clone());
        }
    }
    for name in testing_module_receivers(test, constructor_names) {
        push_unique_string(&mut receiver_names, name);
    }
    receiver_names
}

/// Body locals a NestJS testing module the test compiles resolved to one of
/// `constructor_names` (#18085 body form). Extraction keeps only names the
/// body writes once, so each still holds the module's instance at a call.
fn testing_module_receivers(test: &TypeScriptTest, constructor_names: &[String]) -> Vec<String> {
    test.testing_module_receivers
        .iter()
        .filter(|(_, class)| constructor_names.contains(class))
        .map(|(name, _)| name.clone())
        .collect()
}

/// Receivers through which a test calls a changed method (#16482).
pub(crate) struct MethodCallReceivers {
    /// Names a call `name.method(...)` goes through: a local bound to `new
    /// C()` for an instance method, the class binding for a static method.
    pub(crate) bound: Vec<String>,
    /// Class bindings an inline `new C(...).method(...)` constructs.
    pub(crate) constructors: Vec<String>,
}

/// The receivers by which `test` calls the ordinary instance or static
/// method `owner`, read by the same identity, shadow, rebinding, mock and
/// replacement gates that give the test its `ReceiverOwnerCall` or
/// `ClassMethodCall` relation. `None` for any other owner, and for a test
/// that mocks the owner's module or replaces the method: those relations
/// credit no call, so no receiver may witness one.
pub(crate) fn method_call_receivers(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<MethodCallReceivers> {
    if owner.method_kind != TypeScriptMethodKind::Ordinary
        || test_mocks_owner_module(test, owner, alias_map, workspace_root)
        || super::method_replacement_guard::method_replaced_in_test(test, &owner.name, || {
            owner_class_names(test, owner, alias_map, workspace_root)
        })
        || super::loaded_module_prototype_writes::static_member_replaced(
            test,
            owner,
            alias_map,
            workspace_root,
        )
    {
        return None;
    }
    match owner.owner_kind {
        OwnerKind::Method => {
            let constructors =
                constructor_names_for_method_owner(test, owner, alias_map, workspace_root);
            // A name declared more than once in the body (`const cart = new
            // Cart()`, then `{ const cart = new Other(); ... }`) may name a
            // different object at the asserted call, so it witnesses nothing.
            // A body declaration witnesses only when its whole initializer is
            // one `new C(...)`: `(new Cart(), new Other())` holds an `Other`.
            // A receiver bound outside the body keeps the relation's reading.
            let mut bound = constructed_method_receivers(test, &constructors);
            bound.retain(|name| match body_declaration_count(&test.body_text, name) {
                0 => true,
                1 => {
                    declared_by_direct_construction(&test.body_text, name, &constructors)
                        || testing_module_receivers(test, &constructors).contains(name)
                }
                _ => false,
            });
            Some(MethodCallReceivers {
                bound,
                constructors,
            })
        }
        OwnerKind::ClassMethod => Some(MethodCallReceivers {
            bound: class_names_for_class_method_owner(test, owner, alias_map, workspace_root),
            constructors: Vec::new(),
        }),
        _ => None,
    }
}

/// `true` when the body's one declaration of `name` (`const name = ...`,
/// also with a type annotation) has an initializer that is exactly one
/// `new C(<args>)` for a constructor in `constructors`, followed by the end of
/// the statement. Anything else, such as a comma expression, a conditional or
/// a chained call, withholds the witness.
fn declared_by_direct_construction(body: &str, name: &str, constructors: &[String]) -> bool {
    ["const", "let", "var"].iter().any(|keyword| {
        body.match_indices(keyword).any(|(at, _)| {
            let rest = &body[at + keyword.len()..];
            let Some(after_name) = rest.trim_start().strip_prefix(name) else {
                return false;
            };
            if body[..at]
                .chars()
                .next_back()
                .is_some_and(is_javascript_identifier_char)
                || after_name
                    .chars()
                    .next()
                    .is_some_and(is_javascript_identifier_char)
            {
                return false;
            }
            let Some((_, initializer)) = after_name.split_once('=') else {
                return false;
            };
            let Some(after_new) = initializer.trim_start().strip_prefix("new") else {
                return false;
            };
            let after_new_trimmed = after_new.trim_start();
            if after_new_trimmed.len() == after_new.len() {
                return false;
            }
            constructors.iter().any(|constructor| {
                let Some(arguments) = after_new_trimmed
                    .strip_prefix(constructor.as_str())
                    .and_then(skip_type_arguments)
                    .and_then(|rest| rest.trim_start().strip_prefix('('))
                else {
                    return false;
                };
                super::classifier::balanced_close_offset(arguments).is_some_and(|close| {
                    let tail = arguments[close + 1..].trim_start_matches([' ', '\t']);
                    if tail.is_empty() || tail.starts_with(';') {
                        return true;
                    }
                    if !(tail.starts_with('\n') || tail.starts_with("\r\n")) {
                        return false;
                    }
                    // A newline ends the statement only when the next line
                    // cannot continue the expression (`new Cart()\n  .other`).
                    next_line_starts_a_statement(tail.trim_start())
                })
            })
        })
    })
}

/// `true` when `rest`, the text after a line break that follows a complete
/// initializer, starts a new statement rather than continuing the expression:
/// the end of the body, a `;` or `}`, or a word that is not an infix keyword.
/// A member access, call, index, operator, template or anything else on the
/// next line reads as a continuation, which can only withhold a witness.
fn next_line_starts_a_statement(rest: &str) -> bool {
    let Some(first) = rest.chars().next() else {
        return true;
    };
    if first == ';' || first == '}' {
        return true;
    }
    if !(first.is_alphabetic() || first == '_' || first == '$') {
        return false;
    }
    let word: String = rest
        .chars()
        .take_while(|ch| is_javascript_identifier_char(*ch))
        .collect();
    !matches!(word.as_str(), "instanceof" | "in" | "as" | "satisfies")
}

/// How many `const`, `let` or `var` declarations of `name` the body text
/// spells. Comments and strings are not masked, so a spelling there only
/// raises the count, which can only withhold a witness.
fn body_declaration_count(body: &str, name: &str) -> usize {
    ["const", "let", "var"]
        .iter()
        .map(|keyword| {
            body.match_indices(keyword)
                .filter(|(at, _)| {
                    let starts_word = body[..*at]
                        .chars()
                        .next_back()
                        .is_none_or(|ch| !is_javascript_identifier_char(ch));
                    let rest = &body[at + keyword.len()..];
                    let declared = rest.trim_start();
                    starts_word
                        && declared.len() < rest.len()
                        && declared.strip_prefix(name).is_some_and(|after| {
                            after
                                .chars()
                                .next()
                                .is_none_or(|ch| !is_javascript_identifier_char(ch))
                        })
                })
                .count()
        })
        .sum()
}

/// Getter owner (#13592-B4) observed only as a literal key of a property
/// matcher on the constructed receiver itself: `expect(url).toMatchObject({
/// origin: "https://host" })` reads `url.origin`, which runs the `get origin()`
/// body, and so does `expect(url).toHaveProperty("origin", "https://host")`.
///
/// Allowlist, fail-closed. The receiver is one `receiver_names` already
/// admitted through the identity, shadow and rebinding gates; the `expect(...)`
/// subject is exactly that name; the matcher is un-negated (a negated matcher
/// carries no expected value); `toMatchObject` carries a flat all-literal
/// object whose top-level literal keys include the getter (nested values,
/// spreads, computed keys and asymmetric matchers are not literal and leave the
/// argument without an expected value); `toHaveProperty` names the getter as a
/// plain identifier string with a value argument (dotted paths refuse). No spy,
/// mock or member replacement in the file may name the getter. The oracle
/// stays `relational_check` / weak, so the verdict is capped at
/// `weakly_exposed` and no repair start follows (#11391).
fn receiver_matcher_key_getter_read(
    test: &TypeScriptTest,
    receiver_names: &[String],
    constructor_names: &[String],
    getter: &str,
) -> bool {
    if !is_safe_javascript_identifier(getter) {
        return false;
    }
    let replaced = |name: &str| test.member_replacements_in_file.iter().any(|n| n == name);
    if replaced(super::tests_extract::MEMBER_REPLACEMENT_ANY) || replaced(getter) {
        return false;
    }
    test.assertions.iter().any(|assertion| {
        let Some(subject) = assertion.observed_expression.as_deref().map(str::trim) else {
            return false;
        };
        if !receiver_names.iter().any(|receiver| receiver == subject) {
            return false;
        }
        // Key, argument count and value literalness all come from the same
        // direct call text, never from the parsed assertion or another call
        // on the same subject.
        let names_getter = direct_matcher_call_args(&test.body_text, subject, &assertion.matcher)
            .iter()
            .any(|args| match assertion.matcher.as_str() {
                "toMatchObject" => args.len() == 1 && literal_object_has_key(&args[0], getter),
                "toHaveProperty" => {
                    args.len() == 2
                        && quoted_literal_text(&args[0]) == Some(getter)
                        && is_plain_literal_value(&args[1])
                }
                _ => false,
            });
        // The body scans run last: a `catch (url)`, parameter or loop binding
        // of the subject name is a different object at the assertion, and a
        // receiver the body writes again (`url = {...}`) may no longer be the
        // constructed instance.
        names_getter && exact_local_constructor_receiver(test, subject, constructor_names)
    })
}

/// A local still bound to exactly the constructed instance at its assertion.
pub(super) fn exact_local_constructor_receiver(
    test: &TypeScriptTest,
    receiver: &str,
    constructor_names: &[String],
) -> bool {
    receiver_initializer_is_exact_constructor(&test.body_text, receiver, constructor_names)
        && !body_binds_shadow_identifier(&test.body_text, receiver)
        && !receiver_written_after_declaration(&test.body_text, receiver)
}

/// Argument texts of every `expect(<subject>).<matcher>(...)` call in `body`
/// whose matcher is chained directly on the `expect(...)` call: a `.not`,
/// `.resolves` or `.rejects` modifier between them leaves the call out, since
/// each changes what the matcher is applied to or what it asserts.
///
/// The call is located on a copy of `body` whose comments and string/template
/// contents are blanked byte for byte, so matcher text inside a comment, a
/// string literal or the test-name string is never a call. The arguments are
/// then cut from the raw `body` at the same byte offsets, keeping quoted keys
/// and literal values readable. A body the masker cannot reproduce yields no
/// call.
fn direct_matcher_call_args(body: &str, subject: &str, matcher: &str) -> Vec<Vec<String>> {
    let masked = super::tests_extract::mask_comments_and_strings_text(body);
    if masked.len() != body.len() {
        return Vec::new();
    }
    let needle = format!("expect({subject})");
    let call = format!(".{matcher}");
    let mut found = Vec::new();
    for (idx, _) in masked.match_indices(&call) {
        let after = &masked[idx + call.len()..];
        let Some(open) = after.trim_start().strip_prefix('(') else {
            continue;
        };
        let open_start = masked.len() - open.len();
        let Some(head) = masked[..idx].trim_end().strip_suffix(&needle) else {
            continue;
        };
        if head
            .chars()
            .next_back()
            .is_some_and(|ch| is_javascript_identifier_char(ch) || ch == '.')
        {
            continue;
        }
        let Some(end) = super::classifier::balanced_close_offset(open) else {
            continue;
        };
        let Some(raw_args) = body.get(open_start..open_start + end) else {
            continue;
        };
        found.push(split_top_level_arguments(raw_args));
    }
    found
}

/// Top-level comma-separated pieces of an argument list (a trailing comma adds
/// no empty argument), string- and bracket-aware.
pub(crate) fn split_top_level_arguments(args: &str) -> Vec<String> {
    let mut pieces = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut start = 0usize;
    for (idx, ch) in args.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                pieces.push(args[start..idx].trim().to_string());
                start = idx + 1;
            }
            _ => {}
        }
    }
    let last = args[start..].trim();
    if !last.is_empty() {
        pieces.push(last.to_string());
    }
    pieces
}

/// The inside of a single- or double-quoted string literal with no escape.
fn quoted_literal_text(text: &str) -> Option<&str> {
    let text = text.trim();
    ['"', '\''].iter().find_map(|quote| {
        text.strip_prefix(*quote)
            .and_then(|rest| rest.strip_suffix(*quote))
            .filter(|inner| !inner.contains([*quote, '\\']))
    })
}

/// `true` when `text` is a flat object whose every value is a scalar literal
/// and whose top-level keys include `key`.
fn literal_object_has_key(text: &str, key: &str) -> bool {
    let text = text.trim();
    let Some(inner) = text
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
    else {
        return false;
    };
    split_top_level_arguments(inner).iter().all(|part| {
        part.split_once(':')
            .is_some_and(|(_, value)| is_plain_literal_value(value))
    }) && flat_object_keys(text).is_some_and(|keys| keys.iter().any(|name| name == key))
}

/// `true` for a scalar literal argument: one quoted string without
/// interpolation or an inner quote, a number, `true`, `false` or `null`. A
/// variable, call, `expect.any(...)` or other asymmetric matcher is not.
fn is_plain_literal_value(text: &str) -> bool {
    let text = text.trim();
    if matches!(text, "true" | "false" | "null") {
        return true;
    }
    if text.parse::<f64>().is_ok() {
        return true;
    }
    ['"', '\'', '`'].iter().any(|quote| {
        text.len() >= 2
            && text.starts_with(*quote)
            && text.ends_with(*quote)
            && !text[1..text.len() - 1].contains([*quote, '\\'])
            && !(text.starts_with('`') && text.contains("${"))
    })
}

/// `true` when every `const`/`let`/`var` declaration of `name` in `body` is
/// initialised by exactly `new <Ctor>(...)` for a constructor in `ctors`: the
/// call is balanced and nothing continues the expression after it (no ternary,
/// `||`/`??`, member chain, `await`, parentheses or `as` cast). A receiver the
/// body does not declare (a scope binding) has no initializer to inspect.
fn receiver_initializer_is_exact_constructor(body: &str, name: &str, ctors: &[String]) -> bool {
    for keyword in ["const", "let", "var"] {
        for (idx, _) in body.match_indices(keyword) {
            let before = body[..idx].chars().next_back();
            if before.is_some_and(|ch| is_javascript_identifier_char(ch) || ch == '.') {
                continue;
            }
            let Some(rest) = body[idx + keyword.len()..].strip_prefix(char::is_whitespace) else {
                continue;
            };
            let Some(rest) = rest.trim_start().strip_prefix(name) else {
                continue;
            };
            if rest
                .chars()
                .next()
                .is_some_and(is_javascript_identifier_char)
            {
                continue;
            }
            let Some(init) = rest
                .trim_start()
                .strip_prefix('=')
                .filter(|init| !init.starts_with('='))
            else {
                return false;
            };
            if !exact_constructor_initializer(init.trim_start(), ctors) {
                return false;
            }
        }
    }
    true
}

fn exact_constructor_initializer(init: &str, ctors: &[String]) -> bool {
    let Some(rest) = init
        .strip_prefix("new")
        .and_then(|rest| rest.strip_prefix(char::is_whitespace))
    else {
        return false;
    };
    let rest = rest.trim_start();
    let len: usize = rest
        .chars()
        .take_while(|ch| is_javascript_identifier_char(*ch))
        .map(char::len_utf8)
        .sum();
    if !ctors.iter().any(|ctor| ctor == &rest[..len]) {
        return false;
    }
    let Some(args) = skip_type_arguments(rest[len..].trim_start())
        .and_then(|after| after.trim_start().strip_prefix('('))
    else {
        return false;
    };
    let Some(end) = super::classifier::balanced_close_offset(args) else {
        return false;
    };
    let tail = args[end + 1..].trim_start_matches([' ', '\t']);
    match tail.chars().next() {
        None | Some(';') => true,
        Some('\n' | '\r') => tail
            .trim_start()
            .chars()
            .next()
            .is_none_or(|ch| !".?|&+-*/%[(`,<>=:".contains(ch)),
        Some(_) => false,
    }
}

/// `true` when `body` writes `name` anywhere but its single `const`/`let`/`var`
/// declaration (`url = other`, `url++`, a second declaration). A receiver
/// declared outside the body has no write in it.
fn receiver_written_after_declaration(body: &str, name: &str) -> bool {
    let writes: Vec<usize> = super::tests_extract::identifier_writes(body)
        .into_iter()
        .filter(|(written, _)| written == name)
        .map(|(_, at)| at)
        .collect();
    match writes.as_slice() {
        [] => false,
        [at] => {
            let before = body[..*at].trim_end();
            !["const", "let", "var"].iter().any(|keyword| {
                before.strip_suffix(keyword).is_some_and(|head| {
                    head.chars()
                        .next_back()
                        .is_none_or(|ch| !is_javascript_identifier_char(ch))
                })
            })
        }
        _ => true,
    }
}

/// Whether the test file replaces no member called `name`, but assigns one
/// (`cart.total = 3`).
fn only_assigned_in_file(test: &TypeScriptTest, name: &str) -> bool {
    test.member_replacements_in_file
        .iter()
        .any(|entry| entry.strip_prefix(super::tests_extract::MEMBER_ONLY_ASSIGNED) == Some(name))
}

/// `true` when anything in the test file may replace the owner's accessor:
/// a file-wide member replacement naming it (or any member), a fabricating
/// spy, a redefinition, or a `spyOn` naming it. An assignment does not: it
/// runs the setter, and throws where the class has none (#23432).
fn getter_replaced_in_test(test: &TypeScriptTest, owner: &TypeScriptOwner) -> bool {
    let masked = super::classifier::ts_mask_literals_and_comments(&test.body_text);
    let only_assigned = only_assigned_in_file(test, &owner.name);
    test.member_replacements_in_file.iter().any(|n| {
        n == super::tests_extract::MEMBER_REPLACEMENT_ANY || (n == &owner.name && !only_assigned)
    }) || test_spies_owner_with_fabrication_for_owner(test, &owner.name, false)
        || class_entries::redefines_member_named(&masked, &owner.name)
        || deletes_member_named(&masked, &owner.name)
        || spies_on_member_named(&test.body_text, &owner.name)
}

/// `true` when `text` (literals and comments masked) has a `delete` whose
/// operand ends in `.name`: `delete cart.total`, `delete new Cart(1).total`.
/// A `delete` of a member does not run its getter, and it may remove an own
/// property that shadowed it, so a getter test that deletes the member is not
/// the getter as written (review of #16360). The operand runs to the first
/// `;`, `,`, newline or unbalanced closing bracket.
fn deletes_member_named(text: &str, name: &str) -> bool {
    if !is_safe_javascript_identifier(name) {
        return false;
    }
    let member = format!(".{name}");
    text.match_indices("delete").any(|(idx, keyword)| {
        let starts_clean = text[..idx]
            .chars()
            .next_back()
            .is_none_or(|ch| !is_javascript_identifier_char(ch) && ch != '.');
        let rest = &text[idx + keyword.len()..];
        if !starts_clean || !rest.starts_with(|ch: char| ch.is_whitespace() || ch == '(') {
            return false;
        }
        let mut depth = 0usize;
        let mut end = rest.len();
        for (offset, ch) in rest.char_indices() {
            match ch {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' if depth == 0 => {
                    end = offset;
                    break;
                }
                ')' | ']' | '}' => depth -= 1,
                ';' | ',' | '\n' if depth == 0 => {
                    end = offset;
                    break;
                }
                _ => {}
            }
        }
        rest[..end].trim_end().ends_with(&member)
    })
}

/// Getter owner reached through an exported factory that returns a fresh
/// instance of the owner's class (`instance_factories`, #10402): the test
/// binds `const box = factory(...)` once and reads `box.<getter>`.
///
/// Fail-closed identity gates: the factory is one the owner's module establishes
/// (`TypeScriptModuleEntry::instance_factory`) and the test reaches it through
/// a resolved named, renamed or default import or a resolved namespace import;
/// the callee is not rebound; the receiver is bound once in the test body, is
/// never written again, is not a catch, function, arrow or loop binding, and
/// is mentioned only inside the block that declares it; the whole initializer
/// is the factory call (no member access, index or operator applied to its
/// result); the read is the subject of an `expect(...)`; no spy, mock,
/// `defineProperty`, `setPrototypeOf`, `__proto__` or member assignment
/// anywhere in the test file names the getter or the factory; and the owner
/// module is not mocked. Computed access (`box["value"]`), receivers declared
/// outside the test body and reads outside an `expect(...)` subject stay
/// uncredited.
fn factory_built_getter_read(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let masked = super::classifier::ts_mask_literals_and_comments(&test.body_text);
    factory_built_receivers(test, owner, &masked, alias_map, workspace_root)
        .iter()
        .any(|receiver| expect_actual_references_member(&masked, receiver, &owner.name))
}

/// Ordinary method owner called on a receiver a factory of the owner's class
/// built (#15924): `const c = makeCart(); c.apply(...)` or `const c =
/// Cart.make(); c.apply(...)`, or called directly on the factory call
/// (`makeCart().apply(...)`, `match<T>(x)\n.with(...)`, #18389). Every
/// identity gate is [`factory_built_receivers`]'s; the call may sit anywhere
/// in the test body, as it may for a receiver bound to `new Class(...)`.
fn factory_built_method_call(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    if owner.method_kind != TypeScriptMethodKind::Ordinary || !has_instance_factory(owner) {
        return false;
    }
    let masked = super::classifier::ts_mask_literals_and_comments(&test.body_text);
    let callees = owner_factory_callees(test, owner, &masked, alias_map, workspace_root);
    if factory_receivers_for_callees(test, &masked, &callees)
        .iter()
        .any(|receiver| contains_member_call_name(&masked, receiver, &owner.name))
    {
        return true;
    }
    // The method called straight on the factory call (#18389): `match(1)
    // .with(...)` reads as `const m = match(1); m.with(...)` does, through the
    // same callee gates.
    // Type arguments exist only in a TypeScript test file: in JavaScript
    // `makeCart < limit > (other).apply()` compares values.
    let type_arguments = test
        .file
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| matches!(extension, "ts" | "tsx" | "mts" | "cts"));
    super::inline_new_receiver::contains_inline_factory_member_call(
        &masked,
        &callees,
        &owner.name,
        type_arguments,
    )
}

/// Whether the owner's module establishes any factory of the owner's class.
fn has_instance_factory(owner: &TypeScriptOwner) -> bool {
    owner.module_entries.iter().any(|entry| {
        entry.instance_factory && entry.instance_kind != TypeScriptInstanceKind::Subclass
    })
}

/// The locals the test body binds to a fresh instance of the owner's class
/// through a factory the owner's module establishes: an exported function
/// reached through a resolved import, or a static method reached through a
/// resolved binding of the class (`Cart.make()`, #15924). `body` is the
/// test body with literals and comments masked. See
/// [`factory_built_getter_read`] for the gates.
fn factory_built_receivers(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    body: &str,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<String> {
    let callees = owner_factory_callees(test, owner, body, alias_map, workspace_root);
    factory_receivers_for_callees(test, body, &callees)
}

/// The unshadowed locals `body` binds once to a bare call of one of
/// `callees` (see [`factory_built_receivers`]).
fn factory_receivers_for_callees(
    test: &TypeScriptTest,
    body: &str,
    callees: &[String],
) -> Vec<String> {
    if callees.is_empty() {
        return Vec::new();
    }
    factory_receiver_names(body, callees)
        .into_iter()
        .filter(|receiver| {
            !enclosing_scope_shadows(test, receiver)
                && !body_binds_shadow_identifier(&test.body_text, receiver)
                && !method_parameter_binds(body, receiver)
        })
        .collect()
}

/// The callee spellings (`makeCart`, `build`, `shop.makeCart`, `Cart.make`)
/// by which the test calls a factory of the owner's class, after every
/// identity, replacement and rebinding gate of [`factory_built_receivers`].
/// Empty when the test may replace the owner member or no factory is reached.
/// `body` is the test body with literals and comments masked.
fn owner_factory_callees(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    body: &str,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<String> {
    let factories: Vec<&TypeScriptModuleEntry> = owner
        .module_entries
        .iter()
        .filter(|entry| {
            entry.instance_factory && entry.instance_kind != TypeScriptInstanceKind::Subclass
        })
        .collect();
    if factories.is_empty() || !is_safe_javascript_identifier(&owner.name) {
        return Vec::new();
    }
    // Whole-file replacement facts: a spy, mock, redefinition or member
    // assignment anywhere in the test file (a `beforeEach`, a top-level
    // `Object.defineProperty(Class.prototype, ...)`) may replace the getter or
    // the factory, and `__proto__` can rewire any instance.
    let replaced = |name: &str| test.member_replacements_in_file.iter().any(|n| n == name);
    if replaced(super::tests_extract::MEMBER_REPLACEMENT_ANY)
        || replaced(&owner.name)
        || test_spies_owner_with_fabrication_for_owner(test, &owner.name, false)
        || class_entries::assigns_member_named(body, &owner.name)
        || spies_on_member_named(&test.body_text, &owner.name)
    {
        return Vec::new();
    }
    let mut callees: Vec<String> = Vec::new();
    // The names the test binds the owner's own class under, for a static
    // factory; computed only when the owner has one.
    let mut class_names: Option<Vec<String>> = None;
    // Imported locals that hold something other than the export spelled like
    // them (a default, aliased or namespace import).
    let mut renamed: Vec<String> = Vec::new();
    // Locals bound by a whole-module `require` (#20493): that declaration is
    // itself a file-level scope binding, so only an enclosing one shadows it.
    let mut required: Vec<String> = Vec::new();
    for factory in &factories {
        // Any spy, mock or assignment naming the factory refuses it, not only
        // the fabrication shapes (`mockReturnValueOnce` and kin replace the
        // product as well).
        if replaced(&factory.name)
            || spies_on_member_named(&test.body_text, &factory.name)
            || test_spies_owner_with_fabrication_for_owner(
                test,
                &factory.name,
                factory.exported_as_default,
            )
            || class_entries::assigns_member_named(body, &factory.name)
        {
            continue;
        }
        if factory.instance_kind == TypeScriptInstanceKind::StaticFactory {
            let class_names = class_names.get_or_insert_with(|| {
                own_constructor_names_for_method_owner(test, owner, alias_map, workspace_root)
            });
            for class_name in class_names.iter() {
                push_unique_string(&mut callees, format!("{class_name}.{}", factory.name));
            }
            continue;
        }
        for import in &test.imports_in_file {
            if !import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root) {
                continue;
            }
            if factory.commonjs_whole && import.namespace {
                // `const box = require('./box')`: the module's one whole
                // export (#20493). The local must hold that module only.
                if import.imported.as_deref() == Some("default")
                    && !test.written_locals_in_file.contains(&import.local)
                    && !test
                        .imports_in_file
                        .iter()
                        .any(|other| other.local == import.local && other != import)
                {
                    push_unique_string(&mut required, import.local.clone());
                }
            } else if import.namespace {
                if !factory.exported_as_default {
                    push_unique_string(&mut callees, format!("{}.{}", import.local, factory.name));
                    push_unique_string(&mut renamed, import.local.clone());
                }
            } else if import.imported.as_deref() == Some(factory.name.as_str())
                || (factory.exported_as_default && import.imported.as_deref() == Some("default"))
            {
                push_unique_string(&mut callees, import.local.clone());
                if import.imported.as_deref() != Some(import.local.as_str()) {
                    push_unique_string(&mut renamed, import.local.clone());
                }
            }
        }
    }
    // A callee root the test scope or body rebinds names something else.
    callees.retain(|callee| {
        let root = callee.split('.').next().unwrap_or(callee);
        !test
            .scope_bindings
            .iter()
            .any(|binding| binding.name == root)
            && !local_identifier_declared_in_test_body(&test.body_text, root)
            // `const { box } = require(...)` loads the export named `box`:
            // over `import box from ...` that is another value, so there any
            // destructure of the local shadows it.
            && !local_destructured_from_elsewhere(
                test,
                root,
                if renamed.iter().any(|local| local == root) {
                    &[]
                } else {
                    std::slice::from_ref(&root)
                },
                |source| source_is_owner_module(test, source, owner, alias_map, workspace_root),
            )
    });
    required.retain(|local| {
        !enclosing_scope_shadows(test, local)
            && !local_identifier_declared_in_test_body(&test.body_text, local)
            && !local_destructured_in_test_body(&test.body_text, local)
    });
    for local in required {
        push_unique_string(&mut callees, local);
    }
    callees
}

/// `true` when any `spyOn(` call (call-through included, accessor spies such as
/// `spyOn(obj, 'name', 'get')` included) names `name` as a quoted argument in
/// its opening window: the getter may then be replaced or observed through
/// the spy rather than run as written. Fail-closed on the raw text, strings
/// included.
fn spies_on_member_named(body_text: &str, name: &str) -> bool {
    body_text.match_indices("spyOn(").any(|(idx, _)| {
        let window: String = body_text[idx..].chars().take(160).collect();
        ['\'', '"', '`']
            .iter()
            .any(|quote| window.contains(&format!("{quote}{name}{quote}")))
    })
}

/// Locals the body binds exactly once to a bare factory call: `const box =
/// callee(...)` where nothing follows the call's closing parenthesis on its
/// statement, and the local is never written again or declared twice.
fn factory_receiver_names(body: &str, callees: &[String]) -> Vec<String> {
    let writes = super::tests_extract::strict_identifier_writes(body);
    let mut receivers = Vec::new();
    for keyword in ["const", "let", "var"] {
        for (idx, _) in body.match_indices(keyword) {
            let before = body[..idx].chars().next_back();
            if before.is_some_and(|ch| is_javascript_identifier_char(ch) || ch == '.') {
                continue;
            }
            let Some(after) = body[idx + keyword.len()..].strip_prefix(char::is_whitespace) else {
                continue;
            };
            let after = after.trim_start();
            let name_len: usize = after
                .chars()
                .take_while(|ch| is_javascript_identifier_char(*ch))
                .map(char::len_utf8)
                .sum();
            let name = &after[..name_len];
            let Some(initializer) = after[name_len..].trim_start().strip_prefix('=') else {
                continue;
            };
            if !is_safe_javascript_identifier(name)
                || initializer.starts_with(['=', '>'])
                || !initializer_is_bare_factory_call(initializer, callees)
            {
                continue;
            }
            if !mentioned_only_in_declaring_block(body, body.len() - after.len(), name) {
                continue;
            }
            let declarations = ["const", "let", "var"]
                .iter()
                .map(|kw| word_declaration_count(body, kw, name))
                .sum::<usize>();
            let written = writes.iter().filter(|(written, _)| written == name).count();
            if declarations == 1 && written == 1 {
                push_unique_string(&mut receivers, name.to_string());
            }
        }
    }
    receivers
}

/// `true` when a method definition inside `body` (an object-literal or class
/// method `m(box) { ... }`, with an optional return type) takes `name` among
/// its parameters, so a read inside it is another binding. Control statements
/// (`if (...) {`) and `function`/`catch` heads are not methods.
fn method_parameter_binds(body: &str, name: &str) -> bool {
    const NOT_METHODS: [&str; 8] = [
        "if", "for", "while", "switch", "catch", "with", "function", "return",
    ];
    body.match_indices(')').any(|(close, _)| {
        let rest = &body[close + 1..];
        let Some(brace) = rest.find('{') else {
            return false;
        };
        let between = rest[..brace].trim();
        if !(between.is_empty()
            || (between.starts_with(':') && !between.replace("=>", "->").contains([';', '='])))
        {
            return false;
        }
        let mut depth = 0usize;
        let mut open = None;
        for (at, ch) in body[..=close].char_indices().rev() {
            match ch {
                ')' => depth += 1,
                '(' => {
                    depth -= 1;
                    if depth == 0 {
                        open = Some(at);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(open) = open else {
            return true;
        };
        let head = body[..open].trim_end();
        let word: String = head
            .chars()
            .rev()
            .take_while(|ch| is_javascript_identifier_char(*ch))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        if NOT_METHODS.contains(&word.as_str()) {
            return false;
        }
        let params = &body[open + 1..close];
        params.match_indices(name).any(|(idx, _)| {
            params[..idx]
                .chars()
                .next_back()
                .is_none_or(|ch| !is_javascript_identifier_char(ch) && ch != '.')
                && params[idx + name.len()..]
                    .chars()
                    .next()
                    .is_none_or(|ch| !is_javascript_identifier_char(ch))
        })
    })
}

/// `true` when every mention of `name` in `body` lies inside the innermost
/// `{ }` block that holds the declaration at byte `declared_at`: a block-scoped
/// declaration never reaches a later mention outside its block, where the name
/// is another binding.
fn mentioned_only_in_declaring_block(body: &str, declared_at: usize, name: &str) -> bool {
    let mut open: Vec<usize> = Vec::new();
    for (idx, ch) in body.char_indices() {
        if idx >= declared_at {
            break;
        }
        match ch {
            '{' => open.push(idx),
            '}' => {
                open.pop();
            }
            _ => {}
        }
    }
    let start = open.last().copied().unwrap_or(0);
    let mut depth = 0usize;
    let mut end = body.len();
    if !open.is_empty() {
        for (offset, ch) in body[start..].char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        end = start + offset;
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    body.match_indices(name).all(|(idx, _)| {
        let before = body[..idx].chars().next_back();
        let after = body[idx + name.len()..].chars().next();
        let mention = before.is_none_or(|ch| !is_javascript_identifier_char(ch) && ch != '.')
            && after.is_none_or(|ch| !is_javascript_identifier_char(ch));
        !mention || (idx >= start && idx < end)
    })
}

/// Occurrences of `keyword name` as a declaration head in `body`.
fn word_declaration_count(body: &str, keyword: &str, name: &str) -> usize {
    body.match_indices(keyword)
        .filter(|(idx, _)| {
            body[..*idx]
                .chars()
                .next_back()
                .is_none_or(|ch| !is_javascript_identifier_char(ch) && ch != '.')
        })
        .filter(|(idx, _)| {
            body[idx + keyword.len()..]
                .strip_prefix(char::is_whitespace)
                .map(str::trim_start)
                .and_then(|rest| rest.strip_prefix(name))
                .is_some_and(|rest| {
                    rest.chars()
                        .next()
                        .is_none_or(|ch| !is_javascript_identifier_char(ch))
                })
        })
        .count()
}

/// `true` when `initializer` (the text after `=`) is exactly one call to one
/// of `callees`, with nothing chained or combined after the call.
fn initializer_is_bare_factory_call(initializer: &str, callees: &[String]) -> bool {
    let initializer = initializer.trim_start();
    callees.iter().any(|callee| {
        let Some(rest) = initializer.strip_prefix(callee.as_str()) else {
            return false;
        };
        let Some(args) = rest.trim_start().strip_prefix('(') else {
            return false;
        };
        let Some(close) = super::classifier::balanced_close_offset(args) else {
            return false;
        };
        let tail = &args[close + 1..];
        let trimmed = tail.trim_start();
        let crossed_newline = tail[..tail.len() - trimmed.len()].contains('\n');
        match trimmed.chars().next() {
            None | Some(';' | '}') => true,
            // ASI ends the statement at a newline unless the next line
            // continues the expression.
            Some(next) => {
                crossed_newline
                    && !".?[(`+-*/%<>=&|,:!^".contains(next)
                    && !trimmed.starts_with("as ")
                    && !trimmed.starts_with("satisfies ")
                    && !trimmed.starts_with("instanceof ")
                    && !trimmed.starts_with("in ")
            }
        }
    })
}

/// The receivers the test authenticates for a method owner: locals built from
/// the owner's class (`const svc = new Svc()`, in the body or an enclosing
/// scope) for an instance method, the class names for a static one. A member
/// call through any other receiver is another binding.
pub(crate) fn owner_method_receiver_names(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<String> {
    match owner.owner_kind {
        OwnerKind::ClassMethod => {
            class_names_for_class_method_owner(test, owner, alias_map, workspace_root)
        }
        OwnerKind::Method => {
            let constructor_names =
                constructor_names_for_method_owner(test, owner, alias_map, workspace_root);
            let mut receivers =
                unrebound_constructed_receivers(&test.body_text, &constructor_names);
            for binding in test.scope_bindings.iter() {
                if binding
                    .constructed_by
                    .as_ref()
                    .is_some_and(|constructor| constructor_names.contains(constructor))
                    && !local_identifier_declared_in_test_body(
                        binding_scan_body(test, binding),
                        &binding.name,
                    )
                    && !super::tests_extract::identifier_written_in(
                        binding_scan_body(test, binding),
                        &binding.name,
                    )
                {
                    push_unique_string(&mut receivers, binding.name.clone());
                }
            }
            // A body local a NestJS testing module resolved (#18085).
            for name in testing_module_receivers(test, &constructor_names) {
                push_unique_string(&mut receivers, name);
            }
            // An inline `new Cls().method()` is authenticated by its class.
            for constructor in &constructor_names {
                push_unique_string(&mut receivers, format!("new {constructor}"));
            }
            // A receiver a factory of the owner's class built (#15924), and
            // an inline `factory(...).method()` call, listed as `factory()`
            // (#18389).
            if owner.method_kind == TypeScriptMethodKind::Ordinary && has_instance_factory(owner) {
                let masked = super::classifier::ts_mask_literals_and_comments(&test.body_text);
                let callees =
                    owner_factory_callees(test, owner, &masked, alias_map, workspace_root);
                for receiver in factory_receivers_for_callees(test, &masked, &callees) {
                    push_unique_string(&mut receivers, receiver);
                }
                for callee in &callees {
                    push_unique_string(&mut receivers, format!("{callee}()"));
                }
            }
            receivers
        }
        _ => Vec::new(),
    }
}

/// The text a shadow or write scan of `binding` covers. A destructured
/// fixture parameter is the binding itself, not a declaration that shadows
/// it, so its scan starts after the parameter list.
fn binding_scan_body<'t>(test: &'t TypeScriptTest, binding: &TypeScriptScopeBinding) -> &'t str {
    binding
        .parameter_end
        .and_then(|end| test.body_text.get(end..))
        .unwrap_or(&test.body_text)
}

pub(crate) fn class_method_owner_call_relation(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    if owner.owner_kind != OwnerKind::ClassMethod
        || !test_body_spells_method(test, owner)
        || test_mocks_owner_module(test, owner, alias_map, workspace_root)
    {
        return false;
    }
    // A replaced static (`Cart.make = fake`, `spyOn(Cart, 'make')`) is not
    // the method as written (#15950, #6980).
    if super::method_replacement_guard::method_replaced_in_test(test, &owner.name, || {
        owner_class_names(test, owner, alias_map, workspace_root)
    }) || super::loaded_module_prototype_writes::static_member_replaced(
        test,
        owner,
        alias_map,
        workspace_root,
    ) {
        return false;
    }
    let class_names = class_names_for_class_method_owner(test, owner, alias_map, workspace_root);
    if class_names.is_empty() {
        return false;
    }
    // In `obj. /* comment */ Alias.method()`, Alias is a property, not the
    // imported class. Mask the comment before checking the receiver boundary.
    let masked = classifier::ts_mask_literals_and_comments(&test.body_text);
    class_names
        .iter()
        .any(|class_name| contains_member_call_name(&masked, class_name, &owner.name))
}

/// `true` when a binding outside the test body but inside the file-level
/// scope (a `describe` body or parameter, a loop header, a hook write, a
/// test callback parameter) rebinds `name` for this test, so a call through
/// `name` reaches that binding rather than an import or owner of the name.
pub(crate) fn enclosing_scope_shadows(test: &TypeScriptTest, name: &str) -> bool {
    test.scope_bindings
        .iter()
        .any(|binding| binding.name == name && !binding.file_level)
}

/// Every name under which `test` may build or call the class of `owner`, its
/// subclasses included.
fn owner_class_names(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<String> {
    let mut names = constructor_names_for_method_owner(test, owner, alias_map, workspace_root);
    names.extend(class_names_for_class_method_owner(
        test,
        owner,
        alias_map,
        workspace_root,
    ));
    names.extend(owner.class_name.clone());
    // `import Def from './users'` may be the class under a second name.
    names.extend(
        test.imports_in_file
            .iter()
            .filter(|import| {
                import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
            })
            .map(|import| import.local.clone()),
    );
    names
}

pub(crate) fn class_names_for_class_method_owner(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<String> {
    let Some(class_name) = owner.class_name.as_deref() else {
        return Vec::new();
    };
    let mut names = Vec::new();
    if normalized_module_path(&test.file) == normalized_module_path(&owner.file)
        && !local_identifier_declared_in_test_body(&test.body_text, class_name)
        && !body_declares_class_named(&test.body_text, class_name)
        && !enclosing_scope_shadows(test, class_name)
        && !local_destructured_in_test_body(&test.body_text, class_name)
    {
        push_unique_string(&mut names, class_name.to_string());
    }
    // A class that is a CommonJS module's whole export (`module.exports =
    // Cart;` or `module.exports = class Cart {...}`) is the value a
    // whole-module `require` binds, under any local name; a named binding
    // reads a static property of it, not the class (#16252).
    let commonjs_whole_class = owner.class_default_export && owner.commonjs_default_export;
    // For `export default class C`, C is a local declaration name. A
    // separate named export C can even refer to another class (#18991).
    let exported = if owner.class_default_export {
        "default"
    } else {
        class_name
    };
    for import in &test.imports_in_file {
        if import.namespace != commonjs_whole_class
            || import.imported.as_deref() != Some(exported)
            || !import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
        {
            continue;
        }
        // An ES import cannot be reassigned, and a rewritten `require()` of a
        // named or default member is never recorded as an import, so a write
        // of the same name elsewhere in the file is another binding. Only the
        // whole-module `require` local can hold a replacement.
        if owner.class_default_export
            && ((commonjs_whole_class && test.written_locals_in_file.contains(&import.local))
                || test.imports_in_file.iter().any(|other| {
                    other.local == import.local
                        && (other.imported != import.imported
                            || other.namespace != import.namespace)
                }))
        {
            continue;
        }
        if !local_identifier_declared_in_test_body(&test.body_text, &import.local)
            && !body_declares_class_named(&test.body_text, &import.local)
            && !enclosing_scope_shadows(test, &import.local)
            && !local_destructured_from_elsewhere(test, &import.local, &[exported], |source| {
                source_is_owner_module(test, source, owner, alias_map, workspace_root)
            })
        {
            push_unique_string(&mut names, import.local.clone());
        }
    }
    names
}

pub(crate) fn constructor_names_for_method_owner(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<String> {
    let mut names = own_constructor_names_for_method_owner(test, owner, alias_map, workspace_root);
    for name in inheriting_constructor_names(test, owner, alias_map, workspace_root) {
        push_unique_string(&mut names, name);
    }
    names
}

/// The names the test constructs a class that INHERITS the owner under
/// (#15924): `SpecialCart` for `class SpecialCart extends BaseCart` when the
/// owner is a `BaseCart` method `SpecialCart` does not redefine
/// ([`TypeScriptInstanceKind::Subclass`] entries, established by
/// `ReExportIndex::inheriting_subclasses`). Each subclass is named exactly as
/// its own methods' owners would name it (same-file name, resolved named,
/// default or namespace import, minus any rebinding).
///
/// Fail closed: a mock of any module on the `extends` chain, and any spy,
/// mock, redefinition or member assignment in the test file that names the
/// member, withhold every subclass name.
fn inheriting_constructor_names(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<String> {
    let subclasses: Vec<(&TypeScriptModuleEntry, &TypeScriptCrossModuleLink)> = owner
        .module_entries
        .iter()
        .filter(|entry| {
            entry.instance_factory && entry.instance_kind == TypeScriptInstanceKind::Subclass
        })
        .filter_map(|entry| entry.cross_module.as_ref().map(|link| (entry, link)))
        .collect();
    if subclasses.is_empty()
        || !matches!(
            owner.method_kind,
            TypeScriptMethodKind::Ordinary | TypeScriptMethodKind::Getter
        )
    {
        return Vec::new();
    }
    let replaced = |name: &str| test.member_replacements_in_file.iter().any(|n| n == name);
    if replaced(super::tests_extract::MEMBER_REPLACEMENT_ANY)
        || replaced(&owner.name)
        || test_spies_owner_with_fabrication_for_owner(test, &owner.name, false)
        || spies_on_member_named(&test.body_text, &owner.name)
        || class_entries::assigns_member_named(
            &super::classifier::ts_mask_literals_and_comments(&test.body_text),
            &owner.name,
        )
    {
        return Vec::new();
    }
    let skeleton = owner_skeleton(owner);
    let mut names = Vec::new();
    for (entry, link) in subclasses {
        if link
            .via_modules
            .iter()
            .any(|module| test_mocks_module(test, module, alias_map, workspace_root))
        {
            continue;
        }
        let subclass = TypeScriptOwner {
            file: link.file.clone(),
            class_name: Some(entry.name.clone()),
            class_default_export: entry.exported_as_default,
            commonjs_default_export: false,
            ..skeleton.clone()
        };
        for name in
            own_constructor_names_for_method_owner(test, &subclass, alias_map, workspace_root)
        {
            push_unique_string(&mut names, name);
        }
    }
    names
}

/// The names the test constructs the owner's OWN class under.
pub(crate) fn own_constructor_names_for_method_owner(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<String> {
    let Some(class_name) = owner.class_name.as_deref() else {
        return Vec::new();
    };
    let mut names = Vec::new();
    // Locals a named or default import binds to the owner's class.
    let mut imported_class_locals: Vec<String> = Vec::new();
    if normalized_module_path(&test.file) == normalized_module_path(&owner.file) {
        push_unique_string(&mut names, class_name.to_string());
    }
    let mut from_owner = same_source_once(|import| {
        import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
    });
    for import in &test.imports_in_file {
        if !from_owner(import) {
            continue;
        }
        // Two `var` requires may bind one local to different exports
        // (`var { Cart } = require('./cart'); var { Cart } =
        // require('./other')`); which one the test constructs is not read.
        // Two spellings of the owner's module (`'./cart'`, `'./cart.js'`)
        // bind the same export and are not a conflict.
        if test.imports_in_file.iter().any(|other| {
            other.local == import.local
                && (other.imported != import.imported
                    || other.namespace != import.namespace
                    || (other.source != import.source
                        && !import_source_matches_owner(
                            other,
                            &test.file,
                            owner,
                            alias_map,
                            workspace_root,
                        )))
        }) {
            continue;
        }
        if import.namespace {
            if owner.class_default_export
                && owner.commonjs_default_export
                && import.imported.as_deref() == Some("default")
            {
                // `const Cart = require('./cart')` of a module whose whole
                // export is the owner's class (`module.exports = Cart;`):
                // the binding is the class, under any local name. A binding
                // the file rewrites may hold something else.
                if !test.written_locals_in_file.contains(&import.local) {
                    push_unique_string(&mut names, import.local.clone());
                    push_unique_string(&mut imported_class_locals, import.local.clone());
                }
                continue;
            }
            // `import * as shop from './cart'` + `new shop.Cart()`. A
            // default-exported class is `shop.default`, never `shop.Cart`.
            if !owner.class_default_export {
                push_unique_string(&mut names, format!("{}.{class_name}", import.local));
            }
        } else if (!owner.class_default_export && import.imported.as_deref() == Some(class_name))
            || (owner.class_default_export
                && !owner.commonjs_default_export
                && import.imported.as_deref() == Some("default"))
        {
            // A CommonJS whole-export class (`module.exports = Cart;`) is
            // not credited through a default-named binding: `const {
            // default: Cart } = require(...)` reads a property the class
            // does not have, and the record cannot be told apart from an ES
            // `import Cart from` (the function rule 19 refuses both too).
            // A default-exported class is reachable only through the default
            // import: a named import spelled like the class names a
            // different export (`export { Other as Url }`), never this
            // class (#13726).
            // A named import, or a default import of the owner's
            // default-exported class under any local name.
            push_unique_string(&mut names, import.local.clone());
            push_unique_string(&mut imported_class_locals, import.local.clone());
        }
    }
    // `import * as lib from '../src'` + `new lib.Cart()` where the barrel's
    // member `Cart` resolves to the owner's class (#15923). Member-exact: the
    // constructor is spelled with the barrel's exported name, which may
    // differ from the class's (`export { Cart as Basket }`), and a sibling
    // class of the declaring module is not a member unless the barrel
    // exports it. The record already refused a written or passed namespace
    // local and a mocked module on the chain.
    let owner_module = normalized_module_path(&owner.file);
    for member in test.barrel_namespace_members_in_file.iter() {
        let names_class = if owner.class_default_export {
            !owner.commonjs_default_export && member.name == "default"
        } else {
            member.name == class_name
        };
        if names_class && member.module == owner_module {
            push_unique_string(&mut names, format!("{}.{}", member.local, member.member));
        }
    }
    // A constructor name the test scope or body rebinds (`const Cart =
    // class {}`, `const shop = {...}`) constructs something else.
    //
    // A file-level binding of an imported class local is not a rebind: it is
    // the CommonJS import itself (`const { Cart } = require('./cart')`
    // declares the very local the import record names, #14088), as the
    // static-method path reads it (`class_names_for_class_method_owner`). A
    // namespace receiver (`shop.Cart`) and a same-file class name keep the
    // strict rule: a `const shop = require(...)` object is mutable, and a
    // class binding can be reassigned.
    //
    // A body-local `class` declaration is checked here as well as on the bare
    // class name, because the test's own import of the owner would otherwise
    // put the shadowed name straight back. A body-local destructure
    // (`const { Cart } = helpers`) is a rebind too, unless it loads the class
    // from the owner's own module (#20127).
    let exported = if owner.class_default_export {
        "default"
    } else {
        class_name
    };
    names.retain(|name| {
        let local = name.split('.').next().unwrap_or(name);
        let imported_class = imported_class_locals.contains(name);
        !test
            .scope_bindings
            .iter()
            .any(|binding| binding.name == local && !(imported_class && binding.file_level))
            && !local_identifier_declared_in_test_body(&test.body_text, local)
            // The lexical scan reads `const|let|var|function` declarators; a
            // `class Cart {}` in the test body binds the name as well.
            && !body_declares_class_named(&test.body_text, local)
            && !local_destructured_from_elsewhere(test, local, &[exported], |source| {
                source_is_owner_module(test, source, owner, alias_map, workspace_root)
            })
    });
    names
}

pub(crate) fn receiver_names_for_constructor_calls(
    body_text: &str,
    constructor_names: &[String],
) -> Vec<String> {
    let mut receiver_names = Vec::new();
    for line in body_text.lines() {
        let line = strip_trailing_line_comment(line);
        let trimmed = line.trim_start();
        if trimmed.starts_with("//") {
            continue;
        }
        // A declaration is a statement, not a line: one-line tests
        // (`it("x", () => { const c = new C(); ... })`) and `a; const c =
        // new C()` open it after a `{` or `;` boundary.
        for statement in trimmed.split([';', '{', '}']) {
            if let Some(receiver_name) =
                constructed_receiver_declaration(statement, constructor_names)
            {
                push_unique_string(&mut receiver_names, receiver_name);
            }
        }
    }
    receiver_names
}

/// [`receiver_names_for_constructor_calls`] without the receivers the body
/// assigns again (`let c = new Cart(); c = new Other();`, `c ??= x`, `c++`):
/// what such a name holds at the call is not read, so it is no evidence of
/// the owner's class (#15950). A second declaration of the name is a
/// block-scoped shadow, not a write to the receiver: the first binding still
/// holds the instance, so it stays a receiver.
pub(crate) fn unrebound_constructed_receivers(
    body_text: &str,
    constructor_names: &[String],
) -> Vec<String> {
    let mut receivers = receiver_names_for_constructor_calls(body_text, constructor_names);
    if receivers.is_empty() {
        return receivers;
    }
    let writes = super::tests_extract::identifier_writes(body_text);
    receivers.retain(|receiver| {
        !writes
            .iter()
            .any(|(written, at)| written == receiver && !write_is_declaration(body_text, *at))
    });
    receivers
}

/// `true` when the write at byte `at` is the name of a `const`/`let`/`var`
/// declarator rather than an assignment to an existing binding.
fn write_is_declaration(body: &str, at: usize) -> bool {
    let before = body[..at].trim_end();
    ["const", "let", "var"].iter().any(|keyword| {
        before.strip_suffix(keyword).is_some_and(|head| {
            head.chars()
                .next_back()
                .is_none_or(|ch| !is_javascript_identifier_char(ch))
        })
    })
}

/// `line` without a trailing `// comment` (a `//` outside any quote). An
/// unquoted URL scheme separator is stripped too, which can only withhold credit. Quote
/// tracking is per line, so a quote
/// opened earlier on a multi-line template leaves the text untouched: the
/// result only ever drops text, which can withhold credit but not grant it.
fn strip_trailing_line_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut previous = '\0';
    for (idx, ch) in line.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
        } else if matches!(ch, '"' | '\'' | '`') {
            quote = Some(ch);
        } else if ch == '/' && previous == '/' {
            return &line[..idx - 1];
        }
        previous = ch;
    }
    line
}

fn constructed_receiver_declaration(
    statement: &str,
    constructor_names: &[String],
) -> Option<String> {
    let trimmed = statement.trim_start();
    {
        let after_keyword = ["const ", "let ", "var "]
            .into_iter()
            .find_map(|keyword| trimmed.strip_prefix(keyword))?;
        let (declaration, initializer) = after_keyword.split_once('=')?;
        let receiver_name = receiver_name_from_declaration(declaration)?;
        constructor_names
            .iter()
            .any(|constructor| initializer_is_direct_construction(initializer, constructor))
            .then_some(receiver_name)
    }
}

/// `true` when `initializer` is the construction `new C(...)` (with nested
/// arguments, optionally awaited, parenthesized, non-null asserted or cast),
/// or a conditional or logical expression with such an arm (`cond ? fake :
/// new C()`, `x ?? new C()`), so the declared name can hold the `C` instance.
/// A construction passed to another call (`store.add(new C())`) binds whatever
/// that call returns, which is no evidence of the class (#18620). A call
/// chained on the construction (`new C().with(3)`) runs a method of `C`, which
/// often returns the instance, so the name stays a possible receiver; a
/// property read off it (`new C().child`) does not. `Object.assign`, `freeze`
/// and `seal` return their first argument, so that argument is judged in
/// their place. Arguments continued on a
/// later line are still the construction: the statement split only sees this
/// line's text.
fn initializer_is_direct_construction(initializer: &str, constructor_name: &str) -> bool {
    top_level_alternatives(skip_leading_block_comments(initializer))
        .into_iter()
        .any(|arm| arm_is_direct_construction(arm, constructor_name))
}

/// `text` split at the conditional (`?`, `:`) and logical (`||`, `&&`, `??`)
/// operators outside brackets and quotes; optional chaining (`?.`) is kept.
fn top_level_alternatives(text: &str) -> Vec<&str> {
    let mut arms = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut start = 0usize;
    let mut chars = text.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        let next = chars.peek().map(|(_, next)| *next);
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            '?' if next == Some('.') => {}
            '?' | ':' | '|' | '&' if depth == 0 => {
                let doubled = next == Some(ch);
                if matches!(ch, '|' | '&') && !doubled {
                    continue;
                }
                arms.push(&text[start..idx]);
                if doubled {
                    chars.next();
                }
                start = chars.peek().map_or(text.len(), |(next_idx, _)| *next_idx);
            }
            _ => {}
        }
    }
    arms.push(&text[start..]);
    arms
}

/// `text` without leading whitespace and `/* .. */` comments.
fn skip_leading_block_comments(text: &str) -> &str {
    let mut rest = text.trim_start();
    while let Some((_, after)) = rest
        .strip_prefix("/*")
        .and_then(|comment| comment.split_once("*/"))
    {
        rest = after.trim_start();
    }
    rest
}

/// The text after `(` when `text` calls an `Object` method that returns its
/// first argument itself.
fn object_identity_call_arguments(text: &str) -> Option<&str> {
    let member = text.strip_prefix("Object.")?;
    ["assign", "freeze", "seal"]
        .into_iter()
        .find_map(|name| member.strip_prefix(name)?.trim_start().strip_prefix('('))
}

fn arm_is_direct_construction(initializer: &str, constructor_name: &str) -> bool {
    let mut rest = initializer;
    loop {
        rest = skip_leading_block_comments(rest);
        if let Some(inner) = rest.strip_prefix('(') {
            let inner = inner.trim_start();
            let (group, tail) = super::classifier::balanced_close_offset(inner)
                .map_or((inner, ""), |close| (&inner[..close], &inner[close + 1..]));
            // A parenthesized conditional or logical expression holds
            // several arms (`(flag ? fake : new C())`); judge each of them.
            // The text after the group is judged like the text after `new C()`.
            if top_level_alternatives(group).len() > 1 {
                return tail_keeps_constructed_value(tail)
                    && initializer_is_direct_construction(group, constructor_name);
            }
            rest = inner;
        } else if let Some(inner) = rest
            .strip_prefix("await")
            .filter(|inner| inner.starts_with(char::is_whitespace))
        {
            rest = inner;
        } else if let Some(inner) = skip_type_arguments(rest).filter(|_| rest.starts_with('<')) {
            // An angle-bracket cast (`<C>new C()`).
            rest = inner;
        } else if let Some(inner) = object_identity_call_arguments(rest) {
            let (arguments, tail) = super::classifier::balanced_close_offset(inner)
                .map_or((inner, ""), |close| (&inner[..close], &inner[close + 1..]));
            return tail_keeps_constructed_value(tail)
                && split_top_level_arguments(arguments)
                    .first()
                    .is_some_and(|first| {
                        initializer_is_direct_construction(first, constructor_name)
                    });
        } else {
            break;
        }
    }
    // The head `new C(` must name the class right after `new`; the shared
    // constructor-call matcher judges the spelling between them.
    let Some(open) = rest.find('(') else {
        return false;
    };
    let head = &rest[..=open];
    let names_class = head
        .strip_prefix("new ")
        .is_some_and(|after_new| after_new.trim_start().starts_with(constructor_name));
    if !names_class || !contains_new_constructor_call(head, constructor_name) {
        return false;
    }
    let args = &rest[open + 1..];
    let Some(close) = super::classifier::balanced_close_offset(args) else {
        return true;
    };
    tail_keeps_constructed_value(&args[close + 1..])
}

/// Whether the text after a construction, or after the group holding it,
/// leaves that value as the initializer: closing parentheses, a non-null
/// assertion, a cast, the end of the declarator, or a chained method call,
/// which may return the instance.
fn tail_keeps_constructed_value(tail: &str) -> bool {
    let tail = tail.trim_start_matches(|ch: char| ch == ')' || ch == '!' || ch.is_whitespace());
    tail.is_empty()
        || tail.starts_with(',')
        || tail.starts_with("as ")
        || tail.starts_with("satisfies ")
        || (tail.starts_with(['.', '?']) && tail.contains('('))
}

/// `true` when the body calls `method_name` directly on a freshly constructed
/// instance (`new Cart(0, 10).total(`): the receiver's class is explicit in
/// the expression, so it is the same identity evidence as a bound
/// `const cart = new Cart()` receiver.
fn contains_inline_new_member_call(
    body_text: &str,
    constructor_names: &[String],
    method_name: &str,
) -> bool {
    inline_new_member_access(body_text, constructor_names, method_name, |after| {
        after.starts_with('(')
    })
}

/// Getter owner (#16353) read straight off a fresh instance:
/// `expect(new Cart(50).total).toBe(45)` runs the `get total()` body like a
/// read through a named receiver. The property must not be extended into a
/// longer identifier, called (the call needle covers a call) or only assigned.
fn contains_inline_new_member_read(
    body_text: &str,
    constructor_names: &[String],
    getter_name: &str,
) -> bool {
    inline_new_member_access(body_text, constructor_names, getter_name, |after| {
        !after.starts_with(|ch| is_javascript_identifier_char(ch) || ch == '(')
            && !is_plain_assignment(after)
    })
}

/// `true` when `body_text` accesses `member_name` directly on a `new C(...)`
/// expression for one of `constructor_names`, and the text after the member
/// name satisfies `tail_ok`.
fn inline_new_member_access(
    body_text: &str,
    constructor_names: &[String],
    method_name: &str,
    tail_ok: impl Fn(&str) -> bool,
) -> bool {
    if !is_safe_javascript_identifier(method_name) {
        return false;
    }
    let body_text = &body_text
        .lines()
        .map(strip_trailing_line_comment)
        .collect::<Vec<_>>()
        .join("\n");
    constructor_names.iter().any(|constructor| {
        let needle = format!("new {constructor}");
        body_text.match_indices(&needle).any(|(idx, _)| {
            let boundary_ok = body_text[..idx]
                .chars()
                .next_back()
                .is_none_or(|ch| !is_javascript_identifier_char(ch) && ch != '.')
                && !line_prefix_looks_like_comment_or_string(body_text, idx)
                && !inside_block_comment(body_text, idx);
            if !boundary_ok {
                return false;
            }
            let Some(after_name) = skip_type_arguments(&body_text[idx + needle.len()..]) else {
                return false;
            };
            let Some(arguments) = after_name.strip_prefix('(') else {
                return false;
            };
            let args_start = body_text.len() - arguments.len();
            let Some(close) = super::classifier::balanced_close_offset(&body_text[args_start..])
            else {
                return false;
            };
            // A wrapped chain (`new C()\n  .m()`) or a spaced one is still the call.
            let rest = body_text[args_start + close + 1..].trim_start();
            let rest = rest.strip_prefix("?.").or_else(|| rest.strip_prefix('.'));
            rest.and_then(|rest| rest.strip_prefix(method_name))
                .is_some_and(&tail_ok)
        })
    })
}

pub(crate) fn receiver_name_from_declaration(declaration: &str) -> Option<String> {
    if declaration.contains(',') {
        return None;
    }
    let name = declaration.split(':').next()?.trim();
    is_safe_javascript_identifier(name).then(|| name.to_string())
}

pub(crate) fn contains_new_constructor_call(text: &str, constructor_name: &str) -> bool {
    let needle = format!("new {constructor_name}");
    text.match_indices(&needle).any(|(idx, _)| {
        skip_type_arguments(&text[idx + needle.len()..]).is_some_and(|rest| rest.starts_with('('))
            && text[..idx]
                .chars()
                .next_back()
                .is_none_or(|ch| !is_javascript_identifier_char(ch) && ch != '.')
            && !line_prefix_looks_like_comment_or_string(text, idx)
            && !inside_block_comment(text, idx)
    })
}

pub(crate) fn test_mocks_owner_module(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    test_mocks_module(
        test,
        &normalized_module_path(&owner.file),
        alias_map,
        workspace_root,
    )
}

/// Whether the test mocks `module` (a normalized module path), by a resolved
/// or root-relative specifier, a directory mock of its `index`, or any mock
/// specifier the adapter could not resolve.
fn test_mocks_module(
    test: &TypeScriptTest,
    module: &str,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    test.mocks_in_file.iter().any(|mock| {
        specifier_mocks_module(
            mock.specifier(),
            &test.file,
            module,
            alias_map,
            workspace_root,
        )
    })
}

/// [`test_mocks_module`] for one mock specifier written in `test_file`.
pub(super) fn specifier_mocks_module(
    mock: &str,
    test_file: &Path,
    module: &str,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    // A mock of a directory (`../src/cart`) replaces its `index` module.
    let owner_modules = [Some(module), module.strip_suffix("/index")];
    mock == UNRESOLVED_MOCK_SPECIFIER
        || owner_modules.iter().flatten().any(|module| {
            root_relative_mock_names_module(mock, module)
                || normalized_relative_import_module(test_file, mock, alias_map, workspace_root)
                    .is_some_and(|mocked| mocked == *module)
        })
}

/// `true` when a root-relative mock specifier (`/src/cart`) may name
/// `module`. The runner resolves it against its own root, which the adapter
/// does not model, so any whole-segment suffix of the module path matches:
/// an unknown root errs toward withholding the relation (#4294). A query
/// (`?raw`), empty and `.` segments are dropped first, so `//src/./cart`
/// reads as `src/cart`; a `..` segment makes the path unknowable and matches.
pub(crate) fn root_relative_mock_names_module(source: &str, module: &str) -> bool {
    let source = source.replace('\\', "/");
    let Some(rooted) = source.strip_prefix('/') else {
        return false;
    };
    let rooted = rooted.split(['?', '#']).next().unwrap_or_default();
    let segments: Vec<&str> = rooted
        .split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect();
    if segments.contains(&"..") {
        return true;
    }
    let rooted = strip_typescript_module_extension(&segments.join("/"));
    !rooted.is_empty()
        && (module == rooted
            || module
                .strip_suffix(rooted.as_str())
                .is_some_and(|prefix| prefix.ends_with('/')))
}

/// Fabrication method shapes that replace a spy's observed value (#4103
/// shape 4).
const SPY_FABRICATION_SHAPES: [&str; 21] = [
    ".mockReturnValue(",
    ".mockImplementation(",
    ".mockResolvedValue(",
    ".mockRejectedValue(",
    // A `*Once` fabrication still replaces the call a one-call test asserts.
    ".mockReturnValueOnce(",
    ".mockImplementationOnce(",
    ".mockResolvedValueOnce(",
    ".mockRejectedValueOnce(",
    ".mockReturnThis(",
    // Jasmine spy strategies.
    ".and.returnValue(",
    ".and.returnValues(",
    ".and.callFake(",
    ".and.throwError(",
    ".and.resolveTo(",
    ".and.rejectWith(",
    // ubq: `spy.impl = () => 2`, `spy.next.push(() => 3)` (#21703).
    ".impl =",
    ".impl=",
    ".next =",
    ".next=",
    ".next.push(",
    ".next.unshift(",
];

/// #4103 shape 4: `true` when the test body spies on the owner name
/// (`vi.spyOn(module, 'ownerName')` / `jest.spyOn(...)`) AND fabricates a
/// value FOR THAT SPY: the fabrication method is chained directly after the
/// owner `spyOn(...)` call closes (`vi.spyOn(mod, 'owner').mockReturnValue(v)`)
/// or invoked on the variable the spy is bound to
/// (`const spy = spyOn(mod, 'owner'); spy.mockReturnValue(v)`).
///
/// The fabricated value is what an assertion on the spied name observes; the
/// changed sink never executes, so any owner-call credit through this test
/// is mock-fabricated evidence. A bare spyOn without a fabrication on its
/// own value still calls through to the owner and is NOT blocked, and a mock
/// on an unrelated object (`logger.mockReturnValue(...)`) must never refuse
/// the owner relation — the fabrication has to be tied to the owner spy.
/// Includes the #7507 default-export shape `spyOn(mod, "default")` when
/// the owner IS the module's default export. The fabrication (not the
/// changed sink) is what assertions observe, so any owner-call credit
/// through this test is mock-fabricated evidence. Kept conservative: any
/// fabricated `"default"` spy blocks only default-export owners.
/// Whether the test fabricates a spy on the exported class's module object
/// (`vi.spyOn(ns, 'Class')` or, when `default_export`, `vi.spyOn(ns,
/// 'default')`), where `ns` is a namespace import of the class module or the
/// default import binding of that module (#19507). A spy on another module's
/// `default` must not refuse reach through the class.
pub(crate) fn test_fabricated_spy_targets_exported_class_module(
    test: &TypeScriptTest,
    class_name: &str,
    default_export: bool,
    owner_file: &std::path::Path,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let body = &test.body_text;
    if !body.contains("spyOn(") {
        return false;
    }
    let owner_module = normalized_module_path(owner_file);
    ["vi.spyOn(", "jest.spyOn(", "spyOn("].iter().any(|needle| {
        body.match_indices(needle).any(|(idx, _)| {
            let after_open = &body[idx + needle.len()..];
            let property_ok = spy_call_targets_name(after_open, class_name)
                || (default_export && spy_call_targets_name(after_open, "default"));
            if !property_ok || !owner_spy_call_fabricated(body, idx, after_open) {
                return false;
            }
            fabricated_spy_targets_class_owner_module(
                test,
                spy_call_first_argument_local(after_open).as_deref(),
                &owner_module,
                alias_map,
                workspace_root,
            )
        })
    })
}

fn spy_call_first_argument_local(after_open: &str) -> Option<String> {
    let close = spy_call_close_offset(after_open)?;
    let masked = super::tests_extract::mask_comments_and_strings_text(&after_open[..close]);
    super::function_replacement::root_identifier(
        super::function_replacement::top_level_arguments(&masked)
            .first()
            .copied()?,
    )
    .map(str::to_string)
}

/// When a fabricated spy names the class or its default export, withhold unless
/// the spy target is provably a static import of another module.
fn fabricated_spy_targets_class_owner_module(
    test: &TypeScriptTest,
    local: Option<&str>,
    owner_module: &str,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let Some(local) = local else {
        return true;
    };
    if let Some(module) = spy_target_static_import_module(test, local, alias_map, workspace_root) {
        return module == owner_module;
    }
    if dynamic_import_binding_targets_module(test, local, owner_module, alias_map, workspace_root) {
        return true;
    }
    true
}

fn spy_target_static_import_module(
    test: &TypeScriptTest,
    local: &str,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<String> {
    test.imports_in_file.iter().find_map(|import| {
        if import.local != local {
            return None;
        }
        normalized_relative_import_module(&test.file, &import.source, alias_map, workspace_root)
    })
}

fn dynamic_import_binding_targets_module(
    test: &TypeScriptTest,
    local: &str,
    owner_module: &str,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let body = &test.body_text;
    let mut from = 0usize;
    while let Some(rel) = body[from..].find("import(") {
        let at = from + rel;
        from = at + "import(".len();
        if body[..at]
            .chars()
            .next_back()
            .is_some_and(is_javascript_identifier_char)
        {
            continue;
        }
        if line_prefix_looks_like_comment_or_string(body, at) || inside_block_comment(body, at) {
            continue;
        }
        let Some(specifier) = quoted_literal_after(body, from) else {
            continue;
        };
        let Some(binding) = awaited_import_binding_before(body, at) else {
            continue;
        };
        if binding != local {
            continue;
        }
        if normalized_relative_import_module(&test.file, &specifier, alias_map, workspace_root)
            .is_some_and(|resolved| resolved == owner_module)
        {
            return true;
        }
    }
    false
}

pub(crate) fn test_spies_owner_with_fabrication_for_owner(
    test: &TypeScriptTest,
    owner_name: &str,
    exported_as_default: bool,
) -> bool {
    fabricated_spy(test, owner_name, |_| exported_as_default)
}

pub(crate) fn test_fabricates_owner_spy(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    graph: &ReExportIndex,
) -> bool {
    fabricates_owner_spy_beside(test, owner, &|receiver| {
        graph.is_other_default_spy(test, owner, receiver)
    })
}

/// [`test_fabricates_owner_spy`], where `other_default` names the receivers
/// whose `default` is the export of another module.
pub(crate) fn fabricates_owner_spy_beside(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    other_default: &dyn Fn(&str) -> bool,
) -> bool {
    fabricated_spy(test, &owner.name, |args| {
        owner.exported_as_default
            && !args
                .split_once(',')
                .is_some_and(|(receiver, _)| other_default(receiver.trim()))
    })
}

fn fabricated_spy(
    test: &TypeScriptTest,
    owner_name: &str,
    default_applies: impl Fn(&str) -> bool,
) -> bool {
    let body = &test.body_text;
    if !body.contains("spyOn(") {
        return false;
    }
    ["vi.spyOn(", "jest.spyOn(", "spyOn("].iter().any(|needle| {
        body.match_indices(needle).any(|(idx, _)| {
            let after_open = &body[idx + needle.len()..];
            (spy_call_targets_name(after_open, owner_name)
                || (spy_call_targets_name(after_open, "default") && default_applies(after_open)))
                && owner_spy_call_fabricated(body, idx, after_open)
        })
    })
}

/// Whether the owner-targeting `spyOn(...)` call whose needle starts at
/// `call_start` (with `after_open` the body right after the call's open
/// paren) fabricates its value: a fabrication shape chained directly after
/// the call closes, or invoked on the variable the spy result is bound to.
pub(crate) fn owner_spy_call_fabricated(body: &str, call_start: usize, after_open: &str) -> bool {
    let Some(close_rel) = spy_call_close_offset(after_open) else {
        return false;
    };
    // ubq's `spyOn(object, 'name', impl)` runs `impl` instead of the method. In
    // Jest and Vitest the third argument is the accessor kind (`'get'`).
    if super::function_replacement::top_level_arguments(&after_open[..close_rel])
        .get(2)
        .is_some_and(|third| !third.trim_start().starts_with(['\'', '"', '`']))
    {
        return true;
    }
    let tail = after_open[close_rel + 1..].trim_start();
    let tail = tail.strip_prefix('?').unwrap_or(tail).trim_start();
    if SPY_FABRICATION_SHAPES
        .iter()
        .any(|shape| tail.starts_with(shape))
    {
        return true;
    }
    spy_bound_variable_name(body, call_start)
        .is_some_and(|variable| spy_variable_fabricates(body, &variable))
}

/// Byte offset of the `)` closing the call whose argument list starts at the
/// beginning of `after_open` (the call's own open paren sits before it).
/// Strings are skipped; bounded so an unterminated call cannot run away.
fn spy_call_close_offset(after_open: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (offset, ch) in after_open.char_indices().take(2000) {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' => {
                if depth == 0 {
                    return Some(offset);
                }
                depth = depth.saturating_sub(1);
            }
            ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    None
}

/// The variable name the `spyOn(...)` call starting at `call_start` is bound
/// to, when the call is the right-hand side of a simple `name = spyOn(...)`
/// (`const spy = spyOn(...)`, a bare `spy = spyOn(...)` assignment, with an
/// optional `await` and the needle's `vi.` / `jest.` qualifier). A member
/// tail (`obj.spy = ...`), a compound operator (`==`, `=>`), or any other
/// prefix returns `None` (conservative: only clear bindings count).
/// The name a `const` / `let` / `var` declaration with a type annotation
/// binds, when `assigned` (the text before the `=`) ends with one on its
/// last line: `spy` for `const spy: ReturnType<typeof vi.spyOn>`.
fn annotated_declaration_name(assigned: &str) -> Option<String> {
    let line = assigned.rsplit(['\n', ';']).next()?.trim_start();
    let line = line.strip_prefix("export ").unwrap_or(line).trim_start();
    let declarator = ["const ", "let ", "var "]
        .into_iter()
        .find_map(|keyword| line.strip_prefix(keyword))?;
    let (name, annotation) = declarator.split_once(':')?;
    let name = name.trim();
    (!name.is_empty()
        && !annotation.contains('=')
        && name.chars().all(is_javascript_identifier_char))
    .then(|| name.to_string())
}

fn spy_bound_variable_name(body: &str, call_start: usize) -> Option<String> {
    let mut prefix = body[..call_start].trim_end();
    // The qualified needle forms leave the callee qualifier (`vi.` / `jest.`)
    // at the end of the prefix.
    if let Some(stripped) = prefix.strip_suffix('.') {
        let qualifier_bytes = stripped
            .chars()
            .rev()
            .take_while(|ch| is_javascript_identifier_char(*ch))
            .map(char::len_utf8)
            .sum::<usize>();
        prefix = stripped[..stripped.len() - qualifier_bytes].trim_end();
    }
    if let Some(stripped) = strip_trailing_await_keyword(prefix) {
        prefix = stripped;
    }
    let assigned = prefix.strip_suffix('=')?.trim_end();
    // `const spy: ReturnType<typeof vi.spyOn> = ...`: the annotation ends in
    // `>` and hides the name from the scan below.
    if let Some(name) = annotated_declaration_name(assigned) {
        return Some(name);
    }
    // A compound operator ending in `=` (`==`, `===`, `!=`, `<=`, `>=`,
    // `=>`, `+=`, ...) never binds the call result.
    if assigned
        .chars()
        .next_back()
        .is_some_and(|ch| "=!<>+-*/%&|^:".contains(ch))
    {
        return None;
    }
    let variable: String = assigned
        .chars()
        .rev()
        .take_while(|ch| is_javascript_identifier_char(*ch))
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    if variable.is_empty() {
        return None;
    }
    let head = &assigned[..assigned.len() - variable.len()];
    // A member tail (`obj.spy = ...`) or a longer identifier is not a simple
    // binding of the spy result.
    if head
        .chars()
        .next_back()
        .is_some_and(|ch| is_javascript_identifier_char(ch) || ch == '.')
    {
        return None;
    }
    Some(variable)
}

/// Strip a trailing standalone `await` keyword from an assignment prefix.
fn strip_trailing_await_keyword(prefix: &str) -> Option<&str> {
    let stripped = prefix.trim_end().strip_suffix("await")?;
    if stripped
        .chars()
        .next_back()
        .is_some_and(is_javascript_identifier_char)
    {
        return None; // part of a longer identifier, not the keyword
    }
    Some(stripped.trim_end())
}

/// Whether a fabrication shape is invoked on `variable` with identifier
/// boundaries (`spy.mockReturnValue(...)`, not `myspy.mockReturnValue(...)`).
fn spy_variable_fabricates(body: &str, variable: &str) -> bool {
    SPY_FABRICATION_SHAPES.iter().any(|shape| {
        let needle = format!("{variable}{shape}");
        body.match_indices(&needle)
            .any(|(idx, _)| has_member_call_boundary(body, idx))
    })
}

/// Whether the argument list after `spyOn(` names `owner_name` as the spied
/// method. Only the spyOn call's own argument list is scanned (up to its
/// matching close paren), so a `.mockReturnValue("...")` chained after the
/// call can never be mistaken for the spied name. The method name is the
/// second argument when that is a string literal, whatever strings a third
/// argument holds; otherwise the last string literal of the list. Bounded so an
/// unterminated call cannot run away.
fn spy_call_targets_name(after_open: &str, owner_name: &str) -> bool {
    if let Some(name) = spied_name_argument(after_open) {
        return name == owner_name;
    }
    let bounded: String = after_open.chars().take(500).collect();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut body = String::new();
    let mut strings: Vec<String> = Vec::new();
    let mut closed = false;
    for ch in bounded.chars() {
        if closed {
            break;
        }
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
                strings.push(std::mem::take(&mut body));
            } else {
                body.push(ch);
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' => {
                if depth == 0 {
                    closed = true;
                } else {
                    depth = depth.saturating_sub(1);
                }
            }
            ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    strings
        .iter()
        .rev()
        .find(|literal| !literal.is_empty())
        .is_some_and(|name| name == owner_name)
}

/// The second argument of a `spyOn(` call when it is a plain string literal.
/// A third argument may hold string literals of its own. A list that may hold
/// a comment is not split: a comma inside the comment would shift the count.
fn spied_name_argument(after_open: &str) -> Option<&str> {
    let arguments = &after_open[..spy_call_close_offset(after_open)?];
    if arguments.contains("/*") || arguments.contains("//") {
        return None;
    }
    let name = super::function_replacement::top_level_arguments(arguments)
        .get(1)
        .copied()?
        .trim();
    let quote = name
        .chars()
        .next()
        .filter(|ch| matches!(ch, '\'' | '"' | '`'))?;
    name.strip_prefix(quote)?.strip_suffix(quote)
}

/// Initializer text of every body-local destructuring that binds the owner
/// name (`const { ownerName } = <init>`), one entry per matching declaration
/// line; comment lines are skipped.
fn owner_name_destructure_inits(test: &TypeScriptTest, owner_name: &str) -> Vec<String> {
    owner_name_destructure_bindings(test, owner_name)
        .into_iter()
        .map(|binding| binding.init)
        .collect()
}

/// One body-local destructure that names the owner as a key: its
/// initializer, and whether the key binds a local of the same name
/// (`{ owner }` or `{ owner: owner }`) rather than a rename
/// (`{ owner: local }`).
struct OwnerNameDestructure {
    init: String,
    binds_owner_name: bool,
    /// Declared with `const`, so no later write can rebind it.
    is_const: bool,
    /// Index of the line in the test body, to check it against the masked
    /// body (a line inside a comment or a string is not code).
    line: usize,
    /// Byte offsets of the pattern's `{` and `}` in that line, which must be
    /// code in the masked line too (not braces inside a string).
    braces: (usize, usize),
}

fn owner_name_destructure_bindings(
    test: &TypeScriptTest,
    owner_name: &str,
) -> Vec<OwnerNameDestructure> {
    let body = &test.body_text;
    if !body.contains('{') {
        return Vec::new();
    }
    body.lines()
        .enumerate()
        .filter_map(|(line_index, line)| {
            let trimmed = line.trim_start();
            if trimmed.starts_with("//") {
                return None;
            }
            let after_keyword = ["const ", "let ", "var "]
                .into_iter()
                .find_map(|keyword| trimmed.strip_prefix(keyword))?;
            let is_const = trimmed.starts_with("const ");
            let open = after_keyword.find('{')?;
            let close_rel = after_keyword[open..].find('}')? + open;
            let keyword_at = line.len() - after_keyword.len();
            let owner_parts: Vec<&str> = after_keyword[open + 1..close_rel]
                .split(',')
                .filter(|part| {
                    part.split(':')
                        .next()
                        .map(str::trim)
                        .is_some_and(|name| name == owner_name)
                })
                .collect();
            if owner_parts.is_empty() {
                return None;
            }
            let binds_owner_name = owner_parts
                .iter()
                .any(|part| part.split(':').all(|name| name.trim() == owner_name));
            Some(OwnerNameDestructure {
                init: after_keyword[close_rel + 1..]
                    .split_once('=')
                    .map(|(_, rhs)| rhs.trim().trim_end_matches(';').trim())
                    .unwrap_or("")
                    .to_string(),
                binds_owner_name,
                is_const,
                line: line_index,
                braces: (keyword_at + open, keyword_at + close_rel),
            })
        })
        .collect()
}

/// #6940: `const { owner } = require("<barrel>")` in the test body, where
/// `<barrel>` is another module that re-exports the owner under its own name
/// (an ES `export ... from` chain or a CommonJS barrel, bounded like a named
/// import of the barrel). The destructure must bind the owner's own name,
/// and the initializer must be exactly one literal `require(...)`: a rename,
/// a member pick or any wrapper leaves the binding unread. Mocks on the chain
/// break it, as they do for a named import.
fn destructure_requires_owner_through_reexport(
    test: &TypeScriptTest,
    binding: &OwnerNameDestructure,
    owner: &TypeScriptOwner,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    binding.binds_owner_name
        && owner.class_name.is_none()
        && !test.require_rebound_in_file
        && !owner_member_replaced_on_any_object(test, owner)
        && exact_require_source(&binding.init).is_some_and(|source| {
            reexport_index.resolve_to_owner(
                test,
                &source,
                &owner.name,
                owner,
                alias_map,
                workspace_root,
            )
        })
}

/// Whether the test file replaces a member named like the owner on any
/// object, or every member of some object (#6940 review). A barrel `require`
/// returns the same CommonJS module object a file-level `const lib =
/// require("<barrel>")` holds, so `lib.owner = fake` reaches the body-local
/// destructure even though `lib` is not an import. Unlike
/// `owner_function_replaced_in_file`, the replaced object's root is not
/// matched against the file's imports; a wrong tie only withholds.
fn owner_member_replaced_on_any_object(test: &TypeScriptTest, owner: &TypeScriptOwner) -> bool {
    let names_owner = |member: &str| {
        member == "*" || member == owner.name || (owner.exported_as_default && member == "default")
    };
    test.function_replacements_in_file.iter().any(|entry| {
        super::function_replacement::table_write_may_replace(entry, owner)
            || match entry.rsplit_once('.') {
                None => names_owner(entry),
                Some((_, member)) => names_owner(member),
            }
    })
}

/// The specifier of an initializer that is exactly `require("<path>")` (or
/// single quotes), with nothing before or after the call.
fn exact_require_source(init: &str) -> Option<String> {
    let rest = init.strip_prefix("require(")?.trim_start();
    let quote = rest.chars().next()?;
    if !matches!(quote, '"' | '\'') {
        return None;
    }
    let body = rest.strip_prefix(quote)?;
    let end = body.find(quote)?;
    (body[end + quote.len_utf8()..].trim() == ")").then(|| body[..end].to_string())
}

/// #6940: the owner-call relation of a test whose only binding of the owner
/// name is a body-local `const { owner } = require("<barrel>")` that reaches
/// the owner through the re-export index. Every destructure of the owner name
/// in the body must reach it (one from the owner's own module included), and
/// the call must survive the same shadow guards a direct call does.
fn owner_name_required_through_reexport(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    if !contains_test_call_name(test, &owner.name)
        || local_identifier_declared_in_test_body(&test.body_text, &owner.name)
        || enclosing_scope_shadows(test, &owner.name)
        || owner_name_shadowed_by_unrelated_import(test, owner, alias_map, workspace_root)
    {
        return false;
    }
    let bindings = owner_name_destructure_bindings(test, &owner.name);
    // Only `const` bindings: a `let`/`var` destructure can be reassigned
    // or read before its hoisted declaration runs. And every destructuring
    // pattern of the masked body that names the owner must be one of these
    // lines: a renamed rebind elsewhere (`const { other: owner } = ...`) or
    // an accepted line that sits inside a comment or string leaves the
    // call's binding in doubt.
    if !owner_name_destructures_are_settled(test, &owner.name, &bindings) {
        return false;
    }
    let mut through_reexport = false;
    for binding in &bindings {
        if destructure_requires_owner_through_reexport(
            test,
            binding,
            owner,
            reexport_index,
            alias_map,
            workspace_root,
        ) {
            through_reexport = true;
            continue;
        }
        let from_owner_module = binding.binds_owner_name
            && exact_require_source(&binding.init).is_some_and(|source| {
                import_source_resolution(&test.file, &source, owner, alias_map, workspace_root)
                    == ImportSourceResolution::OwnerModule
            });
        if !from_owner_module {
            return false;
        }
    }
    through_reexport
}

/// #4103 shape 1: whether a body-local destructuring
/// (`const { applyDiscount } = <init>`) binds the owner name to a source
/// other than the owner's own module. The bare `applyDiscount(...)` call then
/// reaches the destructured value — a helper or factory, not the owner — so
/// it must not credit `DirectOwnerCall`.
///
/// A destructuring FROM the owner's module (`require("../src/owner")`, or a
/// namespace import of it) is not a shadow: it anchors the call through
/// `owner_name_destructured_from_owner_source` instead.
fn owner_name_destructured_from_unrelated_source(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    owner_name_destructure_binding_mismatch(test, owner, None, alias_map, workspace_root).is_some()
}

/// The strongest mismatch among the body-local destructures that bind the
/// owner name. A `require("<path>")` source mismatches unless it resolves to
/// the owner's module; any other initializer mismatches unless it names a
/// namespace import of the owner's module. A specifier the resolver cannot
/// place, or a namespace import whose source it cannot place, is
/// `Unresolved` (#5523); every other mismatch is `Unrelated`. With a
/// re-export index, a `require` of another module that re-exports the owner
/// under its own name is not a mismatch (#6940); the relation guards pass
/// `None` and leave that shape to its own `ReExportChainFollowed` arm.
fn owner_name_destructure_binding_mismatch(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    reexport_index: Option<&ReExportIndex>,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<OwnerBindingMismatch> {
    let from_resolution = |resolution: ImportSourceResolution| match resolution {
        ImportSourceResolution::OwnerModule => None,
        ImportSourceResolution::OtherModule => Some(OwnerBindingMismatch::Unrelated),
        ImportSourceResolution::Unresolved => Some(OwnerBindingMismatch::Unresolved),
    };
    let bindings = owner_name_destructure_bindings(test, &owner.name);
    // The barrel exemption needs the same settled bindings the relation arm
    // does, or a rebind the line scanner missed reads as the owner.
    let reexport_index = reexport_index.filter(|_| {
        !bindings.is_empty() && owner_name_destructures_are_settled(test, &owner.name, &bindings)
    });
    bindings
        .iter()
        .map(|binding| {
            let init = &binding.init;
            if reexport_index.is_some_and(|index| {
                destructure_requires_owner_through_reexport(
                    test,
                    binding,
                    owner,
                    index,
                    alias_map,
                    workspace_root,
                )
            }) {
                return None;
            }
            // `require("<path>")`: a shadow only when the path is NOT the
            // owner's own module.
            if let Some(source) = require_source_from_text(init) {
                return from_resolution(import_source_resolution(
                    &test.file,
                    &source,
                    owner,
                    alias_map,
                    workspace_root,
                ));
            }
            // `await import("<path>")` (#6940): resolved like `require`.
            // Destructuring the module namespace binds the owner only when
            // the owner is a plain named export, so an owner-module source
            // for any other owner shape stays unknown.
            if let Some(source) = awaited_dynamic_import_source(init) {
                return match import_source_resolution(
                    &test.file,
                    &source,
                    owner,
                    alias_map,
                    workspace_root,
                ) {
                    ImportSourceResolution::OwnerModule
                        if !dynamic_import_destructure_binds_owner(owner) =>
                    {
                        Some(OwnerBindingMismatch::Unresolved)
                    }
                    resolution => from_resolution(resolution),
                };
            }
            // Any other dynamic `import(...)` shape (not awaited, a computed
            // or template specifier, a trailing `.then`/member/cast) stays
            // unknown: a shadow for the legacy answer (the assertion stays
            // unread), but not an affirmative mismatch. The extractor is
            // line-based, so an initializer that continues on the next line
            // (`= await` / `=` then `import(...)`) leaves an empty remainder
            // here: its source is unseen, hence unknown too.
            let after_await = init.trim_start_matches("await").trim_start();
            let dynamic_import_keyword = after_await
                .strip_prefix("import")
                .is_some_and(|rest| !rest.starts_with(is_javascript_identifier_char));
            if after_await.is_empty() || dynamic_import_keyword {
                return Some(OwnerBindingMismatch::Unresolved);
            }
            // `<namespace>` where the namespace import binds the owner's
            // module: not a shadow. Anything else (factory call, an
            // unrelated binding) is.
            let init_ident: String = init
                .chars()
                .take_while(|ch| crate::analysis::is_name_letter(ch) || *ch == '_' || *ch == '$')
                .collect();
            let resolutions: Vec<ImportSourceResolution> = test
                .imports_in_file
                .iter()
                .filter(|import| import.namespace && import.local == init_ident)
                .map(|import| {
                    import_source_resolution(
                        &test.file,
                        &import.source,
                        owner,
                        alias_map,
                        workspace_root,
                    )
                })
                .collect();
            if resolutions.contains(&ImportSourceResolution::OwnerModule) {
                None
            } else if resolutions.contains(&ImportSourceResolution::Unresolved) {
                Some(OwnerBindingMismatch::Unresolved)
            } else {
                Some(OwnerBindingMismatch::Unrelated)
            }
        })
        .fold(None, OwnerBindingMismatch::strongest)
}

/// #4103 shape 1 (anchor complement): a body-local destructuring that binds
/// the owner name from the owner's own module — CommonJS
/// `const { owner } = require("../src/owner")`, or a destructure of a
/// recorded namespace import of the owner module — anchors the bare
/// `owner(...)` call to the owner exactly like a recorded import would. The
/// import layer extracts only top-level statements, so this body-local shape
/// must anchor itself or a real CommonJS test falls back to the heuristic
/// relation.
fn owner_name_destructured_from_owner_source(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    owner_name_destructure_inits(test, &owner.name)
        .iter()
        .any(|init| {
            if let Some(source) = require_source_from_text(init) {
                return import_source_resolution(
                    &test.file,
                    &source,
                    owner,
                    alias_map,
                    workspace_root,
                ) == ImportSourceResolution::OwnerModule;
            }
            // `await import("<path>")` of the owner's module (#6940).
            if let Some(source) = awaited_dynamic_import_source(init) {
                return dynamic_import_destructure_binds_owner(owner)
                    && normalized_relative_import_module(
                        &test.file,
                        &source,
                        alias_map,
                        workspace_root,
                    )
                    .is_some_and(|module| module == normalized_module_path(&owner.file));
            }
            let init_ident: String = init
                .chars()
                .take_while(|ch| crate::analysis::is_name_letter(ch) || *ch == '_' || *ch == '$')
                .collect();
            test.imports_in_file.iter().any(|import| {
                import.namespace
                    && import.local == init_ident
                    && import_source_matches_owner(
                        import,
                        &test.file,
                        owner,
                        alias_map,
                        workspace_root,
                    )
            })
        })
}

/// The specifier of an initializer that is exactly
/// `await import("<path>")` (single or double quotes, or a backtick literal
/// with no substitution). Anything else returns `None`: an unawaited import
/// binds a promise, and a trailing `.then(...)`, member access or cast means
/// the destructure no longer reads the module namespace (#6940).
pub(crate) fn awaited_dynamic_import_source(init: &str) -> Option<String> {
    let after_await = init.strip_prefix("await")?;
    if !after_await.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = after_await
        .trim_start()
        .strip_prefix("import(")?
        .trim_start();
    let quote = rest.chars().next()?;
    if !matches!(quote, '"' | '\'' | '`') {
        return None;
    }
    let body = rest.strip_prefix(quote)?;
    let end = body.find(quote)?;
    let specifier = &body[..end];
    if quote == '`' && specifier.contains("${") {
        return None;
    }
    let tail = body[end + quote.len_utf8()..]
        .trim_start()
        .strip_prefix(')')?;
    // `init` arrives with one trailing `;` trimmed; a trailing line comment
    // (`await import('x'); // note`) still leaves the namespace read whole.
    let tail = tail.trim_start();
    let tail = tail.strip_prefix(';').unwrap_or(tail).trim_start();
    (tail.is_empty() || tail.starts_with("//")).then(|| specifier.to_string())
}

/// Whether `const { <owner> } = await import(<owner module>)` binds the
/// owner: only a plain named export of a top-level function does. A default
/// export, a CommonJS whole-function or default export, or a class member is
/// not a property of the module namespace under the owner's name. A whole
/// export that is also its own property (#23409) is.
pub(crate) fn dynamic_import_destructure_binds_owner(owner: &TypeScriptOwner) -> bool {
    let is_own_property = owner.commonjs_default_export && !owner.commonjs_whole_function;
    (is_own_property || !owner.exported_as_default && !owner.commonjs_default_export)
        && import_of_owner_name_reaches_declaration(&owner.name, owner)
        && owner.class_name.is_none()
}

/// Extract the string-literal path from a `require("...")` call in `init`
/// text, when it is the simple literal form.
fn require_source_from_text(init: &str) -> Option<String> {
    let start = init.find("require(")? + "require(".len();
    let rest = init[start..].trim_start();
    let quote = rest.chars().next()?;
    if !matches!(quote, '"' | '\'') {
        return None;
    }
    let body = rest.strip_prefix(quote)?;
    let end = body.find(quote)?;
    Some(body[..end].to_string())
}

/// The locals of every `import { owner as local }` from the owner's module
/// that gives `test` its `ImportAliasOwnerCall` relation: a non-namespace
/// rename of the owner, called as `local(` in the body and not shadowed by a
/// body-local or enclosing-scope declaration. The relation arm and the
/// RIPR-SPEC-0243 rule 7 observation credit share this one predicate.
pub(crate) fn import_alias_owner_locals<'t>(
    test: &'t TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<&'t str> {
    named_import_owner_locals(test, owner, alias_map, workspace_root)
        .into_iter()
        .filter(|local| *local != owner.name)
        .collect()
}

/// The locals that `test` imports the owner as and calls: a rename
/// (`import { owner as local }`) or the default export under any name
/// (`import local from "./owner"`, `const local = require("./owner")`, #23640).
pub(crate) fn imported_owner_locals<'t>(
    test: &'t TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<&'t str> {
    let mut locals = import_alias_owner_locals(test, owner, alias_map, workspace_root);
    locals.extend(default_import_locals(
        test,
        owner,
        alias_map,
        workspace_root,
        true,
    ));
    locals
}

/// Shadow-checked named imports of the owner in this one test.
pub(crate) fn named_import_owner_locals<'t>(
    test: &'t TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<&'t str> {
    named_import_owner_locals_from(
        test.imports_in_file.iter(),
        test,
        owner,
        alias_map,
        workspace_root,
    )
}

fn named_import_owner_locals_from<'t>(
    imports: impl Iterator<Item = &'t TypeScriptImport>,
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<&'t str> {
    imports
        .filter(|import| {
            !import.namespace
                && import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
                && import.imported.as_deref() == Some(owner.name.as_str())
                && import_of_owner_name_reaches_declaration(owner.name.as_str(), owner)
                && (contains_bare_call_in(test, test.execution_body(), &import.local)
                    || super::jsx_render::contains_jsx_element_name(
                        &test.file,
                        test.execution_body(),
                        &import.local,
                    ))
                && !local_identifier_declared_in_test_body(&test.body_text, &import.local)
                && !local_destructured_in_test_body(&test.body_text, &import.local)
                && !enclosing_scope_shadows(test, &import.local)
        })
        .map(|import| import.local.as_str())
        .collect()
}

/// Whether the destructures that name the owner in the test body are
/// settled enough to trust the line scanner (#6940): each scanned line is a
/// `const` declaration that is code (not inside a comment or a string), the
/// masked body has no other destructuring pattern naming the owner (a
/// renamed, array or multi-line rebind the scanner cannot read), the body
/// makes no `require` call besides those lines (a second load of the barrel
/// can rewrite it first), the file never writes the owner name, and no
/// file-level or enclosing binding of the name exists that a call outside a
/// nested block's destructure would reach. Each scanned pattern's braces
/// must be code in the masked line, not braces inside a string.
fn owner_name_destructures_are_settled(
    test: &TypeScriptTest,
    owner_name: &str,
    bindings: &[OwnerNameDestructure],
) -> bool {
    if test
        .written_locals_in_file
        .iter()
        .any(|name| name == owner_name)
    {
        return false;
    }
    let body = &test.body_text;
    let masked = ts_mask_literals_and_comments(body);
    let masked_lines: Vec<&str> = masked.lines().collect();
    if masked_lines.len() != body.lines().count() {
        return false;
    }
    // A file-level or enclosing binding of the owner name could still be
    // what the call reaches, when the destructure sits in a nested block.
    if test
        .scope_bindings
        .iter()
        .any(|scope| scope.name == owner_name)
    {
        return false;
    }
    bindings.iter().all(|binding| {
        let (open, close) = binding.braces;
        binding.is_const
            && masked_lines.get(binding.line).is_some_and(|line| {
                line.trim_start().starts_with("const ")
                    && line.get(open..=open) == Some("{")
                    && line.get(close..=close) == Some("}")
            })
    }) && destructure_patterns_naming(&masked, owner_name) == bindings.len()
        && identifier_offsets(&masked, "require").len() == bindings.len()
}

/// How many `const`/`let`/`var` destructuring patterns in `masked` (a body
/// with literals and comments masked) reference `name` (#6940).
fn destructure_patterns_naming(masked: &str, name: &str) -> usize {
    ["const", "let", "var"]
        .into_iter()
        .map(|keyword| {
            identifier_offsets(masked, keyword)
                .into_iter()
                .map(|at| {
                    declarator_patterns(&masked[at + keyword.len()..])
                        .filter(|pattern| ts_references_identifier(pattern, name))
                        .count()
                })
                .sum::<usize>()
        })
        .sum()
}

/// Whether a body-local destructuring declaration (`const { cost } = h`,
/// `const { a: cost } = h`, `let [cost] = fns`) binds `local` anywhere in
/// its pattern, read from the opening bracket to its match so a pattern
/// spread over several lines or holding a default initializer
/// (`const { cost = fallback } = h`) is read whole, in every declarator of
/// the statement. Where the value comes from is not read: a renamed import
/// local (`import { owner as local }`, `import local from`) has no
/// destructuring that could re-anchor it to the owner, so this fails closed.
fn local_destructured_in_test_body(body: &str, local: &str) -> bool {
    let masked = ts_mask_literals_and_comments(body);
    ["const", "let", "var"].into_iter().any(|keyword| {
        identifier_offsets(&masked, keyword).into_iter().any(|at| {
            declarator_patterns(&masked[at + keyword.len()..])
                .any(|pattern| pattern_binds_name(pattern, local))
        })
    })
}

/// Whether a destructuring pattern, with literals and comments masked, binds
/// `name`. A property key (`{ name: copy }`) and a default value
/// (`{ other = name }`) only mention it. A computed key counts as a binding.
fn pattern_binds_name(pattern: &str, name: &str) -> bool {
    // A rest element (`...name`) binds the name; it is not a member access.
    let pattern = pattern.replace("...", "   ");
    let mentions = super::mock_payload_guard::identifier_offsets(&pattern, name);
    let mut depth = 0usize;
    // The bracket depth of the element whose default value is being read.
    let mut default_at: Option<usize> = None;
    for (offset, c) in pattern.char_indices() {
        match c {
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' => {
                if default_at == Some(depth) {
                    default_at = None;
                }
                depth = depth.saturating_sub(1);
            }
            ',' if default_at == Some(depth) => default_at = None,
            '=' if default_at.is_none() => default_at = Some(depth),
            _ if default_at.is_none() && mentions.contains(&offset) => {
                let after = pattern[offset + name.len()..].trim_start();
                if !after.starts_with(':') {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Whether a body-local destructuring declaration binds `local` to a value
/// that is not a load of a module `from_module` accepts (#20127).
///
/// `const { Cart } = helpers` shadows the import of the same name. `const {
/// Cart } = await import('../src/cart')` does not: it binds the export again,
/// as every load `literal_module_load_source` reads does. Only the first declarator of a statement, written
/// as an object pattern that picks one of the `exported` names at its top
/// level and is initialized by nothing but the literal load, is read as such
/// a load. Every other pattern that binds `local` counts as a shadow. A mere
/// key (`const { Cart: other } = helpers`) binds another name.
fn local_destructured_from_elsewhere(
    test: &TypeScriptTest,
    local: &str,
    exported: &[&str],
    from_module: impl Fn(&str) -> bool,
) -> bool {
    let body = &test.body_text;
    let masked = ts_mask_literals_and_comments(body);
    let mut binding_patterns = 0usize;
    let mut module_loads = 0usize;
    for keyword in ["const", "let", "var"] {
        for at in identifier_offsets(&masked, keyword) {
            let after_keyword = at + keyword.len();
            binding_patterns += declarator_patterns(&masked[after_keyword..])
                .filter(|pattern| pattern_binds_name(pattern, local))
                .count();
            let declaration = masked[after_keyword..].trim_start();
            if !declaration.starts_with('{') {
                continue;
            }
            let pattern = balanced_pattern(declaration);
            if !pattern_picks_export(pattern, local, exported) {
                continue;
            }
            let end = masked.len() - declaration.len() + pattern.len();
            // Masking keeps one character per character, not per byte.
            let initializer = body
                .char_indices()
                .nth(masked[..end].chars().count())
                .map_or("", |(offset, _)| &body[offset..]);
            module_loads +=
                usize::from(literal_module_load_source(initializer).is_some_and(&from_module));
        }
    }
    binding_patterns > 0
        && (module_loads != binding_patterns
            || test.written_locals_in_file.iter().any(|name| name == local))
}

/// Whether an object pattern binds `local` once, at its top level, straight
/// from a property named in `exported`: `{ Cart }` or `{ default: Cart }`.
fn pattern_picks_export(pattern: &str, local: &str, exported: &[&str]) -> bool {
    let Some(inner) = pattern
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
    else {
        return false;
    };
    let mut parts = inner
        .split(',')
        .filter(|part| pattern_binds_name(part, local));
    let Some(part) = parts.next() else {
        return false;
    };
    let (key, value) = part.split_once(':').unwrap_or((part, part));
    parts.next().is_none() && value.trim() == local && exported.contains(&key.trim())
}

/// The specifier of a literal module load that is the whole initializer,
/// read from the text after a destructuring pattern. The load is awaited
/// `import`, `vi.importActual` or `vitest.importActual`, or `require` or
/// `jest.requireActual`. A type annotation on the pattern, comments,
/// parentheses and `as` casts around the load do not change its value.
fn literal_module_load_source(after_pattern: &str) -> Option<&str> {
    let annotated = skip_trivia(after_pattern);
    let mut text = skip_trivia(skip_type_annotation(annotated)?.strip_prefix('=')?);
    let mut open = 0usize;
    while let Some(inner) = text.strip_prefix('(') {
        open += 1;
        text = skip_trivia(inner);
    }
    let (source, mut tail) = match text.strip_prefix("await") {
        Some(rest) if rest.starts_with(|c: char| c.is_whitespace() || c == '/') => literal_load(
            skip_trivia(rest),
            &["import", "vi.importActual", "vitest.importActual"],
        ),
        _ => literal_load(text, &["require", "jest.requireActual"]),
    }?;
    tail = skip_as_casts(tail)?;
    for _ in 0..open {
        tail = skip_as_casts(skip_trivia(tail).strip_prefix(')')?)?;
    }
    let next = skip_trivia(tail);
    let ends_statement = next.is_empty()
        || next.starts_with([';', '}'])
        || (tail[..tail.len() - next.len()].contains('\n')
            && !next.starts_with(['.', '[', '(', '?', '|', '&', ',']));
    ends_statement.then_some(source)
}

/// The quoted argument of a call to one of `loaders`, and the text after the
/// call. A type argument list and a trailing comma are skipped.
fn literal_load<'a>(text: &'a str, loaders: &[&str]) -> Option<(&'a str, &'a str)> {
    let mut rest = loaders.iter().find_map(|loader| {
        text.strip_prefix(loader)
            .map(skip_trivia)
            .filter(|rest| rest.starts_with(['(', '<']))
    })?;
    if rest.starts_with('<') {
        rest = skip_trivia(&rest[type_argument_list_end(rest)?..]);
    }
    let arguments = skip_trivia(rest.strip_prefix('(')?);
    let quote = arguments
        .chars()
        .next()
        .filter(|c| matches!(c, '"' | '\'' | '`'))?;
    let (source, rest) = arguments[1..].split_once(quote)?;
    if quote == '`' && source.contains("${") {
        return None;
    }
    let rest = skip_trivia(rest);
    let rest = rest.strip_prefix(',').map_or(rest, skip_trivia);
    Some((source, rest.strip_prefix(')')?))
}

/// The text after any `as any`, `as shop.Shape<T>` or `as typeof
/// import("...")` casts. `None` when a cast's type is not read.
fn skip_as_casts(mut text: &str) -> Option<&str> {
    loop {
        let Some(cast) = skip_trivia(text)
            .strip_prefix("as")
            .filter(|rest| rest.starts_with(char::is_whitespace))
            .map(skip_trivia)
        else {
            return Some(text);
        };
        text = if let Some(module) = cast.strip_prefix("typeof ") {
            literal_load(skip_trivia(module), &["import"])?.1
        } else {
            let name = |c: char| c == '.' || is_javascript_identifier_char(c);
            let rest = cast.trim_start_matches(name);
            if rest.len() == cast.len() {
                return None;
            }
            if rest.starts_with('<') {
                &rest[type_argument_list_end(rest)?..]
            } else {
                rest
            }
        };
    }
}

/// Whether `source`, loaded from the test's file, is the owner's own module.
fn source_is_owner_module(
    test: &TypeScriptTest,
    source: &str,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    import_source_resolution(&test.file, source, owner, alias_map, workspace_root)
        == ImportSourceResolution::OwnerModule
}

/// The destructuring patterns of one declaration statement, read from the
/// text after its `const`/`let`/`var` keyword: every declarator that opens
/// with `{` or `[`, not only the first, so `const h = make(), { d } = h`
/// yields `{ d }` (#16470). Each pattern runs from its opening bracket to the
/// matching close, across lines, so a default initializer (`{ cost =
/// fallback }`) and a multi-line pattern stay inside it. A comma inside a
/// type annotation's `<...>` does not start a declarator. The statement ends
/// at a top-level `;`, at a closing bracket of the enclosing block, or at a
/// top-level line break that follows none of `,`, `=` or `:`.
fn declarator_patterns(declaration: &str) -> impl Iterator<Item = &str> {
    let mut patterns = Vec::new();
    let mut depth = 0usize;
    // A type annotation (`: Map<string, { d: number }>`) runs from a
    // top-level `:` to the declarator's `=`; its `<...>` commas never start
    // a declarator.
    let mut in_type = false;
    let mut angle_depth = 0usize;
    let mut declarator_start = true;
    let mut last_significant = ' ';
    for (offset, c) in declaration.char_indices() {
        if depth == 0 && declarator_start && !c.is_whitespace() {
            declarator_start = false;
            if matches!(c, '{' | '[') {
                patterns.push(balanced_pattern(&declaration[offset..]));
            }
        }
        match c {
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            ':' if depth == 0 && !in_type => in_type = true,
            '<' if depth == 0 && in_type => angle_depth += 1,
            '>' if depth == 0 && in_type => angle_depth = angle_depth.saturating_sub(1),
            '=' if depth == 0 && angle_depth == 0 => in_type = false,
            ',' if depth == 0 && angle_depth == 0 => {
                declarator_start = true;
                in_type = false;
            }
            ';' if depth == 0 => break,
            '\n' if depth == 0
                && !declarator_start
                && angle_depth == 0
                && !matches!(last_significant, ',' | '=' | ':') =>
            {
                break;
            }
            _ => {}
        }
        if !c.is_whitespace() {
            last_significant = c;
        }
    }
    patterns.into_iter()
}

/// `text` from its opening `{` or `[` to the matching close (the whole rest
/// when unbalanced).
fn balanced_pattern(text: &str) -> &str {
    let mut depth = 0usize;
    for (offset, c) in text.char_indices() {
        match c {
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return &text[..offset + 1];
                }
            }
            _ => {}
        }
    }
    text
}

/// The locals of every default import (`import local from "./owner"`) of
/// the owner's module that calls the owner under another name: the owner
/// IS that module's default export, the local differs from the owner's
/// name, it is called as `local(` in the body, and no body-local or
/// enclosing-scope declaration shadows it (RIPR-SPEC-0251). These calls
/// give the test its `ImportedOwnerCall` relation; the observation guard
/// reads them as owner names, as it reads `import { owner as local }`.
pub(crate) fn default_import_owner_locals<'t>(
    test: &'t TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<&'t str> {
    default_import_locals(test, owner, alias_map, workspace_root, false)
}

/// Shadow-checked direct default imports. A proof that starts from an
/// import binding also needs the same-name local (#21930).
pub(super) fn default_import_locals<'t>(
    test: &'t TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    include_owner_name: bool,
) -> Vec<&'t str> {
    if !owner.exported_as_default {
        return Vec::new();
    }
    test.imports_in_file
        .iter()
        .filter(|import| {
            (!import.namespace || commonjs_default_binding(import, owner))
                && import.imported.as_deref() == Some("default")
                && (include_owner_name || import.local != owner.name)
                && import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
                && (contains_bare_call_in(test, test.execution_body(), &import.local)
                    // #20704: rendering `<Local />` runs the default export.
                    || super::jsx_render::contains_jsx_element_name(
                        &test.file,
                        test.execution_body(),
                        &import.local,
                    ))
                && !local_identifier_declared_in_test_body(&test.body_text, &import.local)
                && !local_destructured_in_test_body(&test.body_text, &import.local)
                && !enclosing_scope_shadows(test, &import.local)
        })
        .map(|import| import.local.as_str())
        .collect()
}

/// #4103 shape 1: `true` when a declaration anchors a bare `ownerName(...)`
/// call to the owner under analysis — the test lives in the owner's own
/// file, it imports the owner (named import, or a default/require binding
/// under the owner's name) from the owner's module, or a body-local
/// destructuring binds the owner name from the owner's module (a CommonJS
/// test keeps its `require` destructure inside the test body, which the
/// import layer does not record). A bare unimported call has no such anchor:
/// the same-named function may be defined anywhere, so the relation must not
/// credit it (fail-closed to the heuristic fallback).
fn direct_owner_call_has_declaration_anchor(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    if normalized_module_path(&test.file) == normalized_module_path(&owner.file) {
        return true;
    }
    test.imports_in_file.iter().any(|import| {
        import.local == owner.name
            && import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
            && match import.imported.as_deref() {
                // RIPR-SPEC-0243 rule 5: a default binding anchors the bare
                // call only when the owner IS the module's default export.
                Some("default") => owner.exported_as_default,
                Some(name) => {
                    name == owner.name && import_of_owner_name_reaches_declaration(name, owner)
                }
                // A bare namespace binding without a default/name record is
                // not an anchor for a bare call.
                None => false,
            }
    }) || owner_name_destructured_from_owner_source(test, owner, alias_map, workspace_root)
}

/// `const m = await import("../src/pricing");` followed by an
/// `m.loyaltyPrice(...)` member call, both inside the test body (#4103
/// under-credit).
///
/// The dynamic import expression produces no static import record, so this
/// scans the test body directly: every `import("...")` specifier is resolved
/// like a static import, and when it resolves to the owner's own module the
/// test must also declare the awaited binding with the simple
/// `const/let/var X = await import("...")` declarator form and call the owner
/// through that local. Anything else — `(await import(...)).default`,
/// `.then(m => ...)` callbacks, destructured dynamic bindings — stays
/// fail-closed (the binding cannot be attributed this narrowly).
fn dynamic_import_member_call(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let body = &test.body_text;
    let mut from = 0usize;
    while let Some(rel) = body[from..].find("import(") {
        let at = from + rel;
        from = at + "import(".len();
        // Not a dynamic import: `myimport(` or a member `x.import(`.
        if body[..at]
            .chars()
            .next_back()
            .is_some_and(is_javascript_identifier_char)
        {
            continue;
        }
        if line_prefix_looks_like_comment_or_string(body, at) || inside_block_comment(body, at) {
            continue;
        }
        let Some(specifier) = quoted_literal_after(body, from) else {
            continue;
        };
        if import_source_resolution(&test.file, &specifier, owner, alias_map, workspace_root)
            != ImportSourceResolution::OwnerModule
        {
            continue;
        }
        let Some(binding) = awaited_import_binding_before(body, at) else {
            continue;
        };
        if import_of_owner_name_reaches_declaration(&owner.name, owner)
            && contains_member_call_name(body, &binding, &owner.name)
        {
            return true;
        }
    }
    false
}

/// The quoted literal (single, double, or backtick) starting at `from`,
/// allowing whitespace between the paren and the quote (`import( "./x" )`).
pub(crate) fn quoted_literal_after(body: &str, from: usize) -> Option<String> {
    let rest = body.get(from..)?.trim_start();
    let quote = rest.chars().next()?;
    if !matches!(quote, '"' | '\'' | '`') {
        return None;
    }
    let payload = rest.get(quote.len_utf8()..)?;
    let end = payload.find(quote)?;
    Some(payload[..end].to_string())
}

/// Recover the local binding of `const X = await import(...)` from the text
/// before the import call. Requires the import call to be the declarator's
/// whole initializer on its line (optionally wrapped in `await`); a trailing
/// member access like `.default` fails the scan (fail-closed).
pub(crate) fn awaited_import_binding_before(body: &str, at: usize) -> Option<String> {
    let line_start = body[..at].rfind('\n').map_or(0, |offset| offset + 1);
    let trimmed = body[line_start..at].trim();
    // The import must actually be awaited: `const m = import(...)` binds a
    // promise, so a member call through `m` cannot reach the owner.
    let after_await = trimmed.strip_suffix("await")?.trim_end();
    let (head, tail) = after_await.rsplit_once('=')?;
    if !tail.is_empty() {
        return None;
    }
    let head = head.trim_end();
    let binding = ["const ", "let ", "var "]
        .into_iter()
        .find_map(|keyword| head.strip_prefix(keyword))?
        .trim();
    // Strip a type annotation: `const m: Pricing = await import(...)`.
    let name = binding.split(':').next()?.trim();
    is_safe_javascript_identifier(name).then(|| name.to_string())
}

fn heuristic_relation(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<TypeScriptRelationKind> {
    if let Some(view) = test.reach_view() {
        return heuristic_relation(&view, owner, reexport_index, alias_map, workspace_root);
    }
    if owner.owner_kind == OwnerKind::ModuleFunction {
        return module_value_use_relation(test, owner, reexport_index, alias_map, workspace_root)
            .then_some(TypeScriptRelationKind::ModuleValueUse);
    }
    if !heuristic_owner_supported(owner) {
        return None;
    }
    if !heuristic_relation_allowed(test, owner, alias_map, workspace_root) {
        return None;
    }
    // A called key still names a possible path when the whole-file rule
    // cannot authenticate every use of the object (for example, a second
    // named import, passing the default object to a helper, or a call of a
    // sibling that could replace the member). The key may be the owner's own
    // name (`utils.toJSONObject(` beside `utils.isFormData(` in axios,
    // #21212): the test calls it, so the reach is unresolved, never absent.
    if owner.default_keys().next().is_some()
        && test.imports_in_file.iter().any(|import| {
            !import.namespace
                && import.imported.as_deref() == Some("default")
                && !local_identifier_declared_in_test_body(&test.body_text, &import.local)
                && !enclosing_scope_shadows(test, &import.local)
                && import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
                && owner.default_keys().any(|key| {
                    contains_member_call_name(&test.body_text, &import.local, key)
                        && !test
                            .function_replacements_in_file
                            .iter()
                            .any(|replacement| {
                                replacement == "*"
                                    || super::function_replacement::table_write_may_replace(
                                        replacement,
                                        owner,
                                    )
                                    || replacement == key
                                    || replacement.split_once('.').is_some_and(|(local, member)| {
                                        local == import.local && (member == "*" || member == key)
                                    })
                            })
                })
        })
        && !test_mocks_owner_module(test, owner, alias_map, workspace_root)
    {
        return Some(TypeScriptRelationKind::UnresolvedDefaultObjectCall);
    }
    // A test is related to an owner only when it references the owner
    // (RIPR-SPEC-0027). File-stem proximity and describe/test names are ranking
    // labels for a test that already references the owner without a recognized
    // call shape; they never relate a test that only exercises a sibling owner
    // in the same module (F5-9: `loyaltyPrice` was linked to tests that only
    // call `discountedTotal`).
    if !test_references_owner(test, owner, alias_map, workspace_root) {
        // #23750: a test that calls a one-expression helper of its own file
        // (`const setUp = (n) => renderHook(() => useCounter(n))`) runs the
        // owner. The link names the test and lends no oracle credit.
        return test_helper_references_owner(test, owner, alias_map, workspace_root)
            .then_some(TypeScriptRelationKind::TestHelperCall);
    }
    if same_file_proximity_related(test, owner) {
        return Some(TypeScriptRelationKind::SameFileProximity);
    }
    if describe_name_similar_to_owner(test, owner) {
        return Some(TypeScriptRelationKind::DescribeName);
    }
    if test_name_similar_to_owner(test, owner) {
        return Some(TypeScriptRelationKind::TestName);
    }
    None
}

/// Whether the test body calls a one-expression helper of its own file
/// (`expression_helpers_in_file`) whose expression calls the owner by the
/// local name of an import of the owner's module. A namespace import, a file
/// that mocks the owner's module and a file that may replace a member
/// (`file_may_replace_member`) link nothing.
fn test_helper_references_owner(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    // Cheapest first: this runs for every test and owner that share no
    // direct reference.
    let spelled: Vec<&(String, Vec<String>)> = test
        .expression_helpers_in_file
        .iter()
        .filter(|(name, _)| test.body_text.contains(name.as_str()))
        .collect();
    if spelled.is_empty() {
        return false;
    }
    let mut from_owner = same_source_once(|import| {
        import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
    });
    let helpers: Vec<&str> = spelled
        .iter()
        .filter(|(_, called)| {
            test.imports_in_file.iter().any(|import| {
                !import.namespace
                    && called.contains(&import.local)
                    && import.imported.as_deref().is_some_and(|imported| {
                        (imported == owner.name
                            && import_of_owner_name_reaches_declaration(imported, owner))
                            || (imported == "default"
                                && owner.exported_as_default
                                && !owner.commonjs_whole_function)
                    })
                    && from_owner(import)
            })
        })
        .map(|(name, _)| name.as_str())
        .collect();
    if helpers.is_empty() {
        return false;
    }
    // A name in a string or a comment is no call.
    let body = super::classifier::ts_mask_literals_and_comments(&test.body_text);
    helpers.iter().any(|name| {
        body.match_indices(name).any(|(at, _)| {
            !body[..at]
                .chars()
                .next_back()
                .is_some_and(is_javascript_identifier_char)
                && super::tests_extract::is_helper_call(&body, at, name)
        })
    }) && !test_mocks_owner_module(test, owner, alias_map, workspace_root)
        && !file_may_replace_member(test, &owner.name)
}

/// Whether the test's file may put something else in the place of a member
/// named `name`: a `spyOn(` or `replaceProperty(` whose first argument is not
/// a plain runtime global (`console`, `window`, ..), or an assignment to a
/// member `.name`. Which object a spy takes is not resolved (a namespace, a
/// `require`, an alias, a re-export), so any other spy refuses.
fn file_may_replace_member(test: &TypeScriptTest, name: &str) -> bool {
    const GLOBALS: &[&str] = &[
        "console",
        "window",
        "document",
        "global",
        "globalThis",
        "process",
        "navigator",
        "Date",
        "Math",
        "localStorage",
        "sessionStorage",
    ];
    let code = test.masked_file_text.first().map_or("", String::as_str);
    let replaces = |word: &str| {
        code.match_indices(word).any(|(at, _)| {
            let rest = &code[at + word.len()..];
            let rest = super::tests_extract::after_type_arguments(rest).unwrap_or(rest);
            let Some(argument) = rest.trim_start().strip_prefix('(') else {
                // `jest.spyOn` held as a value, or a longer name.
                return !rest.starts_with(is_javascript_identifier_char);
            };
            let argument = argument.trim_start();
            !GLOBALS.iter().any(|global| {
                argument
                    .strip_prefix(global)
                    .is_some_and(|rest| !rest.starts_with(is_javascript_identifier_char))
            })
        })
    };
    let assigned = || {
        code.match_indices(name).any(|(at, _)| {
            let after = code[at + name.len()..].trim_start();
            code[..at].trim_end().ends_with('.')
                && !code[at + name.len()..].starts_with(is_javascript_identifier_char)
                && after.starts_with('=')
                && !after.starts_with("==")
                && !after.starts_with("=>")
        })
    };
    replaces("spyOn") || replaces("replaceProperty") || assigned()
}

/// Whether the test body references the changed owner by name, even when the
/// reference is not a recognized direct call.
///
/// Counted references, each outside comments and string literals:
///
/// - the bare owner identifier (`expect(loyaltyPrice).toBeDefined()`,
///   `const fn = loyaltyPrice`, `<Badge />`), unless the test body declares a
///   local of the same name or the identifier is an object-literal key;
/// - an import-renamed local (`import { loyaltyPrice as lp }`) or a namespace
///   member (`pricing.loyaltyPrice`) whose import resolves to the owner module.
///
/// A test that names the owner only in its title, its `describe(...)` title, or
/// its file stem does not reference the owner, and neither does an arbitrary
/// object-member use such as `order.loyaltyPrice(...)`, which the direct-call
/// rule already refuses to relate.
fn test_references_owner(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let body = &test.body_text;
    if !local_identifier_declared_in_test_body(body, &owner.name)
        && contains_identifier_reference(body, &owner.name)
    {
        return true;
    }
    let mut from_owner = same_source_once(|import| {
        import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
    });
    test.imports_in_file.iter().any(|import| {
        if !from_owner(import) {
            return false;
        }
        if import.namespace {
            // `k.triple` is a property of a CommonJS function export, not it.
            return import_of_owner_name_reaches_declaration(&owner.name, owner)
                && contains_member_reference(body, &import.local, &owner.name);
        }
        // Same default-export rule as `import_references_owner_call` (#4103):
        // a default import binds the owner only when the owner is the
        // module's default export.
        import.imported.as_deref().is_some_and(|imported| {
            (imported == owner.name && import_of_owner_name_reaches_declaration(imported, owner))
                || (imported == "default"
                    && owner.exported_as_default
                    && !owner.commonjs_whole_function)
        }) && !local_identifier_declared_in_test_body(body, &import.local)
            && contains_identifier_reference(body, &import.local)
    })
}

/// Bare identifier reference: identifier boundaries on both sides, not a
/// member property (`x.name`), not an object-literal key (`{ name: 1 }`), and
/// not inside a comment or string literal. Boundaries use the Unicode
/// alphanumeric identifier set of `is_javascript_identifier_char`, so a
/// non-ASCII letter next to the name extends it instead of ending it.
fn contains_identifier_reference(body_text: &str, identifier: &str) -> bool {
    if !is_safe_javascript_identifier(identifier) {
        return false;
    }
    body_text.match_indices(identifier).any(|(idx, _)| {
        let end = idx + identifier.len();
        has_member_call_boundary(body_text, idx)
            && body_text[end..]
                .chars()
                .next()
                .is_none_or(|ch| !is_javascript_identifier_char(ch))
            && !is_object_literal_key(body_text, idx, end)
            && !line_prefix_looks_like_comment_or_string(body_text, idx)
            && !inside_block_comment(body_text, idx)
    })
}

/// `object.property` with identifier boundaries, outside comments and strings.
/// Plain, optional-chain (`obj?.p`) and non-null (`obj!.p`) accesses all reach
/// the same member of the same object binding (#4103 under-credit).
fn contains_member_reference(body_text: &str, object_name: &str, property_name: &str) -> bool {
    if !is_safe_javascript_identifier(object_name) || !is_safe_javascript_identifier(property_name)
    {
        return false;
    }
    [
        format!("{object_name}.{property_name}"),
        format!("{object_name}?.{property_name}"),
        format!("{object_name}!.{property_name}"),
    ]
    .iter()
    .any(|needle| {
        body_text.match_indices(needle.as_str()).any(|(idx, _)| {
            has_member_call_boundary(body_text, idx)
                && body_text[idx + needle.len()..]
                    .chars()
                    .next()
                    .is_none_or(|ch| !is_javascript_identifier_char(ch))
                && !line_prefix_looks_like_comment_or_string(body_text, idx)
                && !inside_block_comment(body_text, idx)
        })
    })
}

pub(super) fn is_object_literal_key(body_text: &str, start: usize, end: usize) -> bool {
    let next_is_colon = body_text[end..]
        .trim_start()
        .strip_prefix(':')
        .is_some_and(|rest| !rest.starts_with(':'));
    let previous_opens_entry = body_text[..start]
        .trim_end()
        .chars()
        .next_back()
        .is_some_and(|ch| ch == '{' || ch == ',');
    next_is_colon && previous_opens_entry
}

fn heuristic_owner_supported(owner: &TypeScriptOwner) -> bool {
    matches!(
        owner.owner_kind,
        OwnerKind::Function | OwnerKind::ArrowFunction | OwnerKind::Component
    )
}

/// Find related tests for `owner` in `all_tests`, projecting each row from
/// its strongest assertion overall.
///
/// This entry point has no changed line, so no probe family: it is the
/// test-only owner-level relation check. The classifier projects rows through
/// [`project_row`] with the changed line's family instead.
///
/// `workspace_root` enables package-local ownership filtering when `Some`:
/// tests in different packages are excluded from the candidate set.
/// Pass `None` to preserve the previous behaviour (used in unit tests).
///
/// `reexport_index` enables bounded re-export tracing.
/// Pass `&ReExportIndex::empty()` to disable (backward-compatible default).
///
/// `alias_map` enables tsconfig.json path alias resolution for non-relative
/// specifiers.  Pass `None` when `resolve_tsconfig_paths` is `false` (explicit opt-out).
#[cfg(test)]
pub(crate) fn find_related_tests(
    owner: &TypeScriptOwner,
    all_tests: &[TypeScriptTest],
    workspace_root: Option<&Path>,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
) -> Vec<RelatedTest> {
    let candidates = related_test_candidates(
        owner,
        all_tests,
        workspace_root,
        reexport_index,
        alias_map,
        &RelationIndex::empty(),
    );
    related_tests_for_candidates(&candidates, None)
}

/// Project the public `RelatedTest` rows for already-discovered candidates.
///
/// Each row's `oracle_kind`, `oracle_strength` and `oracle` text come from
/// one assertion: the one [`select_family_relevant_assertion`] picks for
/// `probe_family` (#5525, RIPR-SPEC-0224), filtered through the same
/// `ts_oracle_kind_matches_seam` authority the classifier uses. A test whose
/// assertions all observe another behavior family shows no oracle rather than
/// the strongest wrong-family assertion. `probe_family` is `None` only where
/// no changed line exists; every assertion then applies.
///
/// A candidate that does not observe an owner-name call keeps an unknown
/// oracle, exactly as before: its assertions observe something else.
#[cfg(test)]
pub(crate) fn related_tests_for_candidates(
    candidates: &[TypeScriptRelatedCandidate<'_>],
    probe_family: Option<&ProbeFamily>,
) -> Vec<RelatedTest> {
    candidates
        .iter()
        .map(|&candidate| {
            let evidence = row_evidence::RowEvidence::new(candidate, probe_family);
            project_row(&evidence)
        })
        .collect()
}

/// Use the same family selection for the public oracle and its explanation.
pub(super) fn project_row(evidence: &row_evidence::RowEvidence<'_>) -> RelatedTest {
    let candidate = &evidence.candidate;
    let selected = evidence
        .selection
        .assertion()
        .filter(|_| candidate_observes_owner_call(candidate));
    let (oracle_kind, oracle_strength, oracle_text) = match selected {
        Some(assertion) => (
            assertion.oracle_kind.clone(),
            assertion.oracle_strength.clone(),
            Some(assertion_oracle_text(assertion)),
        ),
        None => (OracleKind::Unknown, OracleStrength::Unknown, None),
    };
    // Map TypeScriptRelationKind to domain RelationReason for disclosure.
    let (relation_reason, relation_confidence) = ts_relation_to_domain(candidate.relation);
    RelatedTest {
        name: candidate.test.name.clone(),
        file: candidate.test.file.clone(),
        line: candidate.test.line,
        oracle: oracle_text,
        oracle_kind,
        oracle_strength,
        relation_reason,
        relation_confidence,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    }
}

/// Whether this candidate's test observes an owner-name call whose assertion
/// classification may be read independently of relation credit.
///
/// Oracle facts and relation credit are orthogonal (RIPR-SPEC-0027):
/// the #4102/#4103 relation gates decide whether a test's call may CREDIT
/// exposure, not whether the test's assertion shape may be CLASSIFIED. A
/// broad `toThrow` is broad-error/weak evidence and a smoke call is smoke
/// evidence regardless of whether the relation to the owner is anchored.
///
/// The answer is a projection of the candidate's typed owner-path
/// disposition (#5523, [`owner_path_disposition`]), never a second gate run.
pub(crate) fn candidate_observes_owner_call(candidate: &TypeScriptRelatedCandidate<'_>) -> bool {
    candidate.owner_path().observes_owner_call()
}

/// The pre-#5523 `candidate_observes_owner_call` formula, frozen verbatim as
/// a test-only parity oracle: the owner-path controls assert the typed
/// disposition projects to exactly this answer. Production never calls it.
#[cfg(test)]
pub(crate) fn legacy_candidate_observes_owner_call(
    candidate: &TypeScriptRelatedCandidate<'_>,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    if candidate.relation.uses_oracle() {
        return true;
    }
    let test = candidate.test;
    contains_call_name(&test.body_text, &owner.name)
        && !local_identifier_declared_in_test_body(&test.body_text, &owner.name)
        && !owner_name_shadowed_by_unrelated_import(test, owner, alias_map, workspace_root)
        && !owner_name_destructured_from_unrelated_source(test, owner, alias_map, workspace_root)
        && !test_mocks_owner_module(test, owner, alias_map, workspace_root)
        && !test_spies_owner_with_fabrication_for_owner(
            test,
            &owner.name,
            owner.exported_as_default,
        )
}

/// Whether a bare `owner(...)` in `candidate`'s test is the owner: the test
/// has a relation that calls it, and no import, destructuring, body local or
/// enclosing declaration binds the name to anything else. A name imported
/// through a barrel counts when its re-export chain ends at the owner.
pub(super) fn bare_owner_name_is_owner(
    candidate: &TypeScriptRelatedCandidate<'_>,
    owner: &TypeScriptOwner,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let test = candidate.test;
    if !candidate.relation.uses_oracle()
        || matches!(
            candidate.relation,
            TypeScriptRelationKind::ModuleEntryCall | TypeScriptRelationKind::DecoratedMethodCall
        )
        || local_identifier_declared_in_test_body(&test.body_text, &owner.name)
        || enclosing_scope_shadows(test, &owner.name)
        || owner_name_destructured_from_unrelated_source(test, owner, alias_map, workspace_root)
    {
        return false;
    }
    if !owner_name_shadowed_by_unrelated_import(test, owner, alias_map, workspace_root) {
        return true;
    }
    let mut bindings = test
        .imports_in_file
        .iter()
        .filter(|import| import.local == owner.name);
    bindings.next().is_some_and(|import| {
        !import.namespace
            && import.imported.as_deref().is_some_and(|imported| {
                reexport_index.resolve_to_owner(
                    test,
                    &import.source,
                    imported,
                    owner,
                    alias_map,
                    workspace_root,
                )
            })
    }) && bindings.next().is_none()
}

/// Build a candidate whose owner-path disposition comes from the same gates
/// that assigned `relation` (#5523). Every candidate is built here.
fn related_candidate<'a>(
    test: &'a TypeScriptTest,
    relation: TypeScriptRelationKind,
    owner: &TypeScriptOwner,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> TypeScriptRelatedCandidate<'a> {
    let owner_path = owner_path_disposition(
        test,
        relation,
        owner,
        reexport_index,
        alias_map,
        workspace_root,
    );
    let candidate = TypeScriptRelatedCandidate::with_owner_path(test, relation, owner_path);
    if !relation.uses_oracle() {
        return candidate;
    }
    let locals = reexport_owner_call_locals(test, owner, reexport_index, alias_map, workspace_root);
    candidate.with_second_names(locals.into_iter().filter(|local| *local != owner.name))
}

/// What a candidate with `relation` establishes about the changed owner
/// (#5523).
///
/// Trusted relations observe the owner by construction, and a module-entry
/// relation has a present but per-test unresolved path. A heuristic relation
/// with no owner-name call is proximity or name evidence only. A heuristic
/// relation whose test does call the owner name is unanchored unless a gate
/// found POSITIVE evidence that the name does not reach the owner: a
/// body-local or enclosing-`describe` declaration (#6940), an unrelated
/// import/destructure shadow, an owner-module mock, or a spy fabrication all
/// make the assertion observe a different function or a fabricated value.
/// Affirmative rejections win over an unresolved binding, which stays unknown:
/// the resolver could not place the import or `require` specifier at all. A missing declaration anchor
/// alone is unproven rather than disproven — the test really calls a
/// function of the owner's name — so its assertion shape stays readable
/// while the finding discloses the uncertain relation and withholds exposure
/// credit.
pub(crate) fn owner_path_disposition(
    test: &TypeScriptTest,
    relation: TypeScriptRelationKind,
    owner: &TypeScriptOwner,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> TypeScriptOwnerPathDisposition {
    if let Some(view) = test.reach_view() {
        return owner_path_disposition(
            &view,
            relation,
            owner,
            reexport_index,
            alias_map,
            workspace_root,
        );
    }
    if matches!(
        relation,
        TypeScriptRelationKind::PackageBuildSource
            | TypeScriptRelationKind::UnresolvedDefaultObjectCall
    ) {
        return TypeScriptOwnerPathDisposition::UnresolvedAliasOrReexport;
    }
    if relation == TypeScriptRelationKind::ModuleEntryCall {
        return TypeScriptOwnerPathDisposition::ModuleEntryPath;
    }
    if relation.uses_oracle() {
        return TypeScriptOwnerPathDisposition::TrustedOwnerPath;
    }
    if !contains_bare_test_call(test, &owner.name) {
        return TypeScriptOwnerPathDisposition::HeuristicOnly;
    }
    // A declaration of the owner name in the test body or in an enclosing
    // `describe` scope (#6940) binds the call to that local, not the owner.
    if local_identifier_declared_in_test_body(&test.body_text, &owner.name)
        || enclosing_scope_shadows(test, &owner.name)
    {
        return TypeScriptOwnerPathDisposition::RejectedLocalShadow;
    }
    let import_binding = owner_name_import_binding_mismatch(test, owner, alias_map, workspace_root);
    let destructure_binding = owner_name_destructure_binding_mismatch(
        test,
        owner,
        Some(reexport_index),
        alias_map,
        workspace_root,
    );
    if import_binding == Some(OwnerBindingMismatch::Unrelated)
        || destructure_binding == Some(OwnerBindingMismatch::Unrelated)
    {
        return TypeScriptOwnerPathDisposition::RejectedUnrelatedImportOrDestructure;
    }
    if test_mocks_owner_module(test, owner, alias_map, workspace_root) {
        return TypeScriptOwnerPathDisposition::RejectedOwnerModuleMock;
    }
    if test_fabricates_owner_spy(test, owner, reexport_index) {
        return TypeScriptOwnerPathDisposition::RejectedSpyFabrication;
    }
    if import_binding.is_some() || destructure_binding.is_some() {
        return TypeScriptOwnerPathDisposition::UnresolvedAliasOrReexport;
    }
    TypeScriptOwnerPathDisposition::OwnerNameCallUnanchored
}

/// Map a `TypeScriptRelationKind` to the domain `(RelationReason, RelationConfidence)`.
///
/// Populates the `relation_reason` and `relation_confidence` fields of
/// `RelatedTest` for disclosure in the JSON output.  Returns `(None, None)`
/// for heuristic relations that don't have a clear domain mapping (those stay
/// legacy-style with `relation_reason: null`).
fn ts_relation_to_domain(
    kind: TypeScriptRelationKind,
) -> (
    Option<crate::domain::RelationReason>,
    Option<crate::domain::RelationConfidence>,
) {
    use crate::domain::{RelationConfidence, RelationReason};
    let reason = match kind {
        TypeScriptRelationKind::DirectOwnerCall => RelationReason::DirectOwnerCall,
        // Alias-rename import (`{ X as local }`) + verified body call: the
        // rename is syntactically explicit and the call is to the local alias —
        // same certainty as DirectOwnerCall.
        TypeScriptRelationKind::ImportAliasOwnerCall => RelationReason::DirectOwnerCall,
        TypeScriptRelationKind::ImportedOwnerCall
        | TypeScriptRelationKind::PackageBuildSource
        | TypeScriptRelationKind::UnresolvedDefaultObjectCall => RelationReason::ImportPathAffinity,
        TypeScriptRelationKind::ModuleValueReference => RelationReason::DirectOwnerCall,
        TypeScriptRelationKind::ReceiverOwnerCall => RelationReason::DirectOwnerCall,
        TypeScriptRelationKind::ClassMethodCall => RelationReason::DirectOwnerCall,
        TypeScriptRelationKind::ReExportChainFollowed => RelationReason::ReExportChainFollowed,
        // The test calls a same-module export that calls the owner: the
        // TypeScript form of a production helper that delegates to the owner.
        TypeScriptRelationKind::ModuleEntryCall => RelationReason::HelperOwnerCall,
        TypeScriptRelationKind::DecoratedMethodCall => RelationReason::HelperOwnerCall,
        // Heuristic relations: no strong domain mapping — emit None to preserve
        // the existing behaviour for these lower-confidence relation kinds.
        TypeScriptRelationKind::ModuleValueUse
        | TypeScriptRelationKind::TestHelperCall
        | TypeScriptRelationKind::SameFileProximity
        | TypeScriptRelationKind::DescribeName
        | TypeScriptRelationKind::TestName => return (None, None),
    };
    let confidence = match kind {
        TypeScriptRelationKind::DirectOwnerCall
        | TypeScriptRelationKind::ImportAliasOwnerCall
        | TypeScriptRelationKind::ModuleValueReference
        | TypeScriptRelationKind::ReceiverOwnerCall
        | TypeScriptRelationKind::ClassMethodCall => RelationConfidence::High,
        TypeScriptRelationKind::ImportedOwnerCall
        | TypeScriptRelationKind::ReExportChainFollowed
        | TypeScriptRelationKind::ModuleEntryCall
        | TypeScriptRelationKind::DecoratedMethodCall => RelationConfidence::Medium,
        TypeScriptRelationKind::ModuleValueUse
        | TypeScriptRelationKind::TestHelperCall
        | TypeScriptRelationKind::SameFileProximity
        | TypeScriptRelationKind::DescribeName
        | TypeScriptRelationKind::TestName
        | TypeScriptRelationKind::PackageBuildSource
        | TypeScriptRelationKind::UnresolvedDefaultObjectCall => RelationConfidence::Low,
    };
    (Some(reason), Some(confidence))
}

fn heuristic_relation_allowed(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    !owner_name_shadowed_by_unrelated_import(test, owner, alias_map, workspace_root)
        && !owner_export_imported_from_unrelated_source(test, owner, alias_map, workspace_root)
}

pub(crate) fn contains_call_name(body_text: &str, call_name: &str) -> bool {
    // `name(` and the TypeScript optional-call form `name?.(...)` are the same
    // call of the same binding (#4103 under-credit: the `?.` form was
    // invisible to every call arm). One scan over `call_name` occurrences —
    // the old two-needle form formatted two Strings per call, which dominates
    // helper-owner callee resolution on large modules (#10087). Occurrences
    // the non-overlapping scan skips are always preceded by an identifier
    // char (a border of `call_name` itself), and `has_call_boundary` rejects
    // exactly those.
    body_text.match_indices(call_name).any(|(idx, _)| {
        let rest = &body_text[idx + call_name.len()..];
        (rest.starts_with('(') || rest.starts_with("?.("))
            && has_call_boundary(body_text, idx)
            && !line_prefix_looks_like_comment_or_string(body_text, idx)
            && !inside_block_comment(body_text, idx)
    })
}

/// Call or JSX render of a bare identifier from the test's own file.
fn contains_call_or_jsx_name(test: &TypeScriptTest, name: &str) -> bool {
    contains_test_call_name(test, name)
        || super::jsx_render::contains_jsx_element_name(&test.file, &test.body_text, name)
}

/// A bare call of `name` in the test body, including a call with explicit
/// type arguments (`create<State>()(...)`, #6655) in a TypeScript test file.
pub(crate) fn contains_test_call_name(test: &TypeScriptTest, name: &str) -> bool {
    contains_bare_test_call(test, name)
        || (is_typescript_syntax_file(&test.file)
            && contains_generic_call_name(&test.body_text, name))
}

fn contains_bare_test_call(test: &TypeScriptTest, name: &str) -> bool {
    contains_bare_call_in(test, test.body_text.as_str(), name)
}

/// [`contains_bare_test_call`] over a chosen spelling of the test body, so
/// the import-binding checks read the execution surface (#19168) and still
/// recover a JSX child call (#7365).
fn contains_bare_call_in(test: &TypeScriptTest, body: &str, name: &str) -> bool {
    let source_type = source_type_for(&test.file);
    if !source_type.is_jsx() || (!body.contains("</") && !body.contains("/>")) {
        return contains_call_name(body, name);
    }
    if !body.contains(name) {
        return false;
    }
    // A quote in JSX text can hide a later call from the line scan. Only
    // recover a direct child passed through an identity helper. The name
    // `render` alone does not mean the helper returns its input (#7365).
    let candidate = contains_call_name(body, name)
        || test.assertions.iter().any(|assertion| {
            assertion
                .observed_expression
                .as_deref()
                .is_some_and(|text| {
                    super::literal_mask::has_rendered_child_call(
                        text,
                        source_type,
                        name,
                        &test.identity_helpers_in_file,
                    )
                })
        });
    // Conversely, JSX text itself may spell a call. Require executable
    // code in the test's reach view just as in the observation reader.
    candidate
        && contains_call_name(
            &super::classifier::ts_mask_literals_and_comments_for_source_type(body, source_type),
            name,
        )
}

/// `.ts` / `.tsx` / `.mts` / `.cts`: files TypeScript parses, where
/// `name<T>(x)` is a generic call. In a JavaScript file the same text is two
/// comparisons, so it never counts as a call there.
fn is_typescript_syntax_file(file: &Path) -> bool {
    matches!(
        file.extension().and_then(|ext| ext.to_str()),
        Some("ts" | "tsx" | "mts" | "cts")
    )
}

/// The general call scan skips grouped callees and wrapped generics (#18650).
/// One observed local can establish a narrower relation now that its
/// entire initializer is available (#19354). Require the first input to
/// be an integer the boundary reader can actually use.
fn observes_wrapped_local_call(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let typescript = is_typescript_syntax_file(&test.file);
    if !test
        .body_text
        .match_indices(owner.name.as_str())
        .any(|(i, _)| {
            let tail = test.body_text[i + owner.name.len()..].trim_start();
            (typescript && tail.starts_with('<')) || tail.starts_with(')') || tail.starts_with('/')
        })
    {
        return false;
    }
    test.assertions.iter().any(|assertion| {
        let Some(local) = super::classifier::observed_local_initializer(test, assertion) else {
            return false;
        };
        let first = if local.normalized_call {
            let text = super::whole_owner_value::observed_without_comments(&local.text);
            text.strip_prefix(&owner.name)
                .and_then(|suffix| suffix.trim_start().strip_prefix('('))
                .and_then(super::classifier::balanced_call_arguments)
                .and_then(|args| args.into_iter().next())
        } else if typescript {
            wrapped_generic_input(local.text.trim(), &owner.name)
        } else {
            None
        };
        let Some(first) = first else {
            return false;
        };
        super::classifier::substitute_constant_arguments(
            vec![first],
            test,
            owner,
            alias_map,
            workspace_root,
        )
        .first()
        .and_then(|input| super::boundary_input::integer_literal(input))
        .is_some()
    })
}

/// Only a parsed call spanning the entire observed initializer can use
/// this exception to #18650. Allow only whitespace around `<number>` and
/// its keyword. The parser supplies the value argument boundary.
pub(super) fn split_number_prefix(call: &str, name: &str, arguments: &str) -> bool {
    let Some(prefix) = call
        .strip_prefix(name)
        .and_then(|tail| tail.strip_suffix(arguments))
    else {
        return false;
    };
    if prefix.len() > MAX_GENERIC_TYPE_ARGUMENTS_LEN
        || !prefix.contains('\n')
        || !arguments.starts_with('(')
    {
        return false;
    }
    let whitespace = [' ', '\t', '\r', '\n'];
    prefix
        .trim_matches(whitespace)
        .strip_prefix('<')
        .and_then(|types| types.strip_suffix('>'))
        .is_some_and(|name| name.trim_matches(whitespace) == "number")
}

/// A bounded scan of the generic call prefix. The caller must also confirm
/// the argument list against the parsed call, as a type can contain a '>'.
pub(super) fn same_line_generic_arguments<'a>(value: &'a str, name: &str) -> Option<&'a str> {
    let types = value.strip_prefix(name)?.trim_start();
    if !types.starts_with('<') {
        return None;
    }
    let end = type_argument_list_end(types)?;
    let list = types.get(end..)?.trim_start_matches([' ', '\t']);
    let prefix = &value[..value.len() - list.len()];
    (list.starts_with('(') && !prefix.contains(['\r', '\n', '\u{2028}', '\u{2029}']))
        .then_some(list)
}

fn wrapped_generic_input(value: &str, name: &str) -> Option<String> {
    let list = same_line_generic_arguments(value, name)?;
    if !list.contains('\n') {
        return None;
    }
    let call = super::whole_owner_value::observed_without_comments(value);
    let args = super::classifier::generic_owner_argument_list(&call, name)?;
    // A '>' inside a type literal must not end the type scan early.
    if args.len() != list.len() {
        return None;
    }
    super::classifier::balanced_call_arguments(args.strip_prefix('(')?)?
        .into_iter()
        .next()
}

/// Longest type-argument list followed for a generic call (bytes).
const MAX_GENERIC_TYPE_ARGUMENTS_LEN: usize = 512;

/// `name<...>(` with the same call boundary, comment and string guards as
/// [`contains_call_name`]. The type-argument list is located by bracket
/// balance and then confirmed by the TypeScript parser as the type arguments
/// of a call whose callee is the bare identifier `name`, the same standard
/// `generic_owner_argument_list` applies to an observed expression. A list
/// the scan cannot balance within the bound is no call (fail-closed), and
/// neither is one with a line break before its `(`. The argument list may
/// wrap (#23023): every reader of a call takes its arguments whole.
pub(crate) fn contains_generic_call_name(body_text: &str, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    body_text.match_indices(name).any(|(idx, _)| {
        let after = &body_text[idx + name.len()..];
        let Some(open) = after.find(|ch: char| !ch.is_whitespace()) else {
            return false;
        };
        if !after[open..].starts_with('<')
            || !has_call_boundary(body_text, idx)
            || line_prefix_looks_like_comment_or_string(body_text, idx)
            || inside_block_comment(body_text, idx)
        {
            return false;
        }
        let Some(close) = type_argument_list_end(&after[open..]) else {
            return false;
        };
        let end = idx + name.len() + open + close;
        // The callee and its type arguments must sit on one line; the
        // argument list may wrap (see the doc comment above).
        let rest = &body_text[end..];
        let gap = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        if body_text[idx..end].contains(['\r', '\n', '\u{2028}', '\u{2029}'])
            || !rest[gap..].starts_with('(')
        {
            return false;
        }
        let candidate = format!("{}()", &body_text[idx..end]);
        let allocator = oxc_allocator::Allocator::default();
        let Ok(Expression::CallExpression(call)) =
            oxc_parser::Parser::new(&allocator, &candidate, oxc_span::SourceType::ts())
                .parse_expression()
        else {
            return false;
        };
        call.type_arguments.is_some()
            && matches!(&call.callee, Expression::Identifier(id) if id.name == name)
    })
}

/// Byte length of the leading `<...>` list in `text` (through its closing
/// `>`), by bracket balance. `=>` inside a function type does not close it.
fn type_argument_list_end(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut previous = '\0';
    for (offset, ch) in text.char_indices() {
        if offset > MAX_GENERIC_TYPE_ARGUMENTS_LEN {
            return None;
        }
        match ch {
            '<' | '(' | '[' | '{' => depth += 1,
            '>' if previous == '=' => {}
            '>' | ')' | ']' | '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (ch == '>').then_some(offset + 1);
                }
            }
            _ => {}
        }
        previous = ch;
    }
    None
}

pub(super) fn has_call_boundary(body_text: &str, idx: usize) -> bool {
    let prefix = &body_text[..idx];
    let Some(ch) = prefix.chars().next_back() else {
        return true;
    };
    if is_javascript_identifier_char(ch) {
        return false;
    }
    if ch != '.' {
        return true;
    }
    // `...name(` is a spread call. `obj.name(` and `obj?.name(` stay member access.
    prefix.ends_with("...")
}

/// How a binding of the owner name fails to anchor it to the owner (#5523).
///
/// `Unrelated` is affirmative: the binding resolves to another module, or
/// binds a namespace or a different export. `Unresolved` is unknown: the
/// specifier could not be resolved at all (a non-relative specifier with no
/// alias map, or one the alias map cannot place). Both fail closed for
/// relation credit; only the owner-path disposition tells them apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OwnerBindingMismatch {
    Unrelated,
    Unresolved,
}

impl OwnerBindingMismatch {
    /// Fold one more binding into the strongest mismatch seen so far: an
    /// affirmative `Unrelated` wins over `Unresolved`.
    fn strongest(left: Option<Self>, right: Option<Self>) -> Option<Self> {
        match (left, right) {
            (Some(Self::Unrelated), _) | (_, Some(Self::Unrelated)) => Some(Self::Unrelated),
            (Some(Self::Unresolved), _) | (_, Some(Self::Unresolved)) => Some(Self::Unresolved),
            (None, None) => None,
        }
    }
}

/// Where an import specifier resolves relative to the owner's module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImportSourceResolution {
    OwnerModule,
    OtherModule,
    Unresolved,
}

pub(crate) fn import_source_resolution(
    test_file: &Path,
    source: &str,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> ImportSourceResolution {
    #[cfg(test)]
    IMPORT_SOURCE_CHECKS.set(IMPORT_SOURCE_CHECKS.get() + 1);
    match normalized_relative_import_module(test_file, source, alias_map, workspace_root) {
        Some(module) if module == normalized_module_path(&owner.file) => {
            if let Some(root) = workspace_root
                && is_relative_specifier(source)
                && test_file.is_relative()
                && owner.file.is_relative()
            {
                return relative_owner_file(root, test_file, source, &module, &owner.file);
            }
            ImportSourceResolution::OwnerModule
        }
        Some(_) => ImportSourceResolution::OtherModule,
        None => ImportSourceResolution::Unresolved,
    }
}

/// Equal module stems alone cannot identify one of two real files.
/// Keep the emitted .js spelling for a TypeScript source when the named
/// file is absent. An ambiguous lookup cannot prove which file ran.
fn relative_owner_file(
    root: &Path,
    test_file: &Path,
    source: &str,
    module: &str,
    owner: &Path,
) -> ImportSourceResolution {
    use ImportSourceResolution::{OtherModule, OwnerModule, Unresolved};
    let Some(base) = relative_import_base(test_file, &source.replace('\\', "/")) else {
        // Normalizing the stem can drop a parent above the workspace.
        return Unresolved;
    };
    if base == owner {
        return OwnerModule;
    }
    let joined = normalized_path(&base);
    let candidates = if joined == module {
        // Node takes a file of exactly this name before it tries an
        // extension (#22594). One that names `./cart.js` may hand on what
        // that exports.
        if import_file_present(root, &base) == Some(true) {
            let stem = module.rsplit('/').next().unwrap_or(module);
            match super::bounded_read::read_small_source(root, &base) {
                Some(text) if text.contains(&format!("/{stem}")) => {}
                Some(_) => return OtherModule,
                None => return Unresolved,
            }
        }
        &DIRECTORY_MODULE_EXTENSIONS[..]
    } else if strip_typescript_module_extension(&joined) == module {
        match import_file_present(root, &base) {
            Some(true) => return OtherModule,
            None => return Unresolved,
            Some(false) => {}
        }
        let extension = base
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default();
        // Vitest also tries .ts for an absent .jsx. Do not choose between
        // .ts and .tsx when the runner and the compiler can disagree.
        if extension == "jsx"
            && import_file_present(root, &base.with_extension("ts")) != Some(false)
        {
            return Unresolved;
        }
        typescript_rewrite_targets(extension)
    } else {
        // A directory entry or build output was resolved separately.
        return OwnerModule;
    };
    let Some(owner_ext) = owner.extension().and_then(|ext| ext.to_str()) else {
        return Unresolved;
    };
    if !candidates.contains(&owner_ext) {
        return Unresolved;
    }
    for extension in candidates {
        if *extension != owner_ext
            && import_file_present(root, &owner.with_extension(extension)) != Some(false)
        {
            return Unresolved;
        }
    }
    OwnerModule
}

/// Probe the same committed view that supplied the owner. Cache a lookup
/// only across the current analysis and never treat an I/O error as absence.
pub(super) fn import_file_present(root: &Path, path: &Path) -> Option<bool> {
    use crate::analysis::committed_source::{CommittedSourceRead, lookup};
    run_memoized(
        &(root.to_path_buf(), path.to_path_buf()),
        |cache| &mut cache.import_files,
        || match lookup(root, path) {
            CommittedSourceRead::AbsentAtHead => {
                (!crate::analysis::committed_source::unsupported_head_object(root, path))
                    .then_some(false)
            }
            CommittedSourceRead::Committed(_) => Some(true),
            CommittedSourceRead::Worktree => {
                let absolute = root.join(path);
                crate::analysis::input_boundary::observe_module_read(root, &absolute, false);
                match std::fs::symlink_metadata(absolute) {
                    Ok(meta) if meta.is_file() => Some(true),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(false),
                    _ => None,
                }
            }
        },
    )
}

/// Whether `import` names a workspace module other than the owner's: it
/// resolves to another module, or it is a relative specifier that does not
/// resolve. A package import (`vitest`) is neither.
pub(crate) fn import_names_other_workspace_module(
    import: &TypeScriptImport,
    test_file: &Path,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    match import_source_resolution(test_file, &import.source, owner, alias_map, workspace_root) {
        ImportSourceResolution::OwnerModule => false,
        ImportSourceResolution::OtherModule => true,
        ImportSourceResolution::Unresolved => import.source.starts_with('.'),
    }
}

pub(crate) fn owner_name_shadowed_by_unrelated_import(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    owner_name_import_binding_mismatch(test, owner, alias_map, workspace_root).is_some()
}

/// The strongest mismatch among the file's imports that bind the owner name
/// as their local: a namespace binding, a source that is not the owner's
/// module, or a different export name.
fn owner_name_import_binding_mismatch(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<OwnerBindingMismatch> {
    test.imports_in_file
        .iter()
        .filter(|import| import.local == owner.name)
        .map(|import| {
            if import.namespace && !commonjs_default_binding(import, owner) {
                return Some(OwnerBindingMismatch::Unrelated);
            }
            match import_source_resolution(
                &test.file,
                &import.source,
                owner,
                alias_map,
                workspace_root,
            ) {
                ImportSourceResolution::Unresolved => Some(OwnerBindingMismatch::Unresolved),
                ImportSourceResolution::OtherModule => Some(OwnerBindingMismatch::Unrelated),
                ImportSourceResolution::OwnerModule => import
                    .imported
                    .as_deref()
                    // RIPR-SPEC-0243 rule 5: a default binding under the
                    // owner's name binds the module's default export; when
                    // the owner is not that default export it is an
                    // unrelated binding that shadows the owner name.
                    .is_some_and(|imported| {
                        if imported == "default" {
                            !owner.exported_as_default
                        } else {
                            // A named binding of a CommonJS function export is
                            // a property of the function, not the owner.
                            imported != owner.name.as_str()
                                || !import_of_owner_name_reaches_declaration(imported, owner)
                        }
                    })
                    .then_some(OwnerBindingMismatch::Unrelated),
            }
        })
        .fold(None, OwnerBindingMismatch::strongest)
}

fn owner_export_imported_from_unrelated_source(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    test.imports_in_file.iter().any(|import| {
        import.imported.as_deref() == Some(owner.name.as_str())
            && !import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
    })
}

/// RIPR-SPEC-0243 rule 5 (#13694 review, #13750): when the owner's default
/// object has a sibling that could replace it, any second binding of the
/// owner's module in the test file (another import local, a named or
/// namespace import, a `require()`) could reach that sibling outside the
/// `local.member(` calls rule 5 checks, so the rule-5 relation is withheld.
pub(crate) fn default_object_second_binding(
    import: &TypeScriptImport,
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    if named_object_second_binding(import, test, owner, alias_map, workspace_root) {
        return true;
    }
    // A module the test loads may have replaced the member.
    if !import.namespace
        && import.imported.as_deref().is_some_and(|object| {
            super::loaded_module_prototype_writes::object_member_replaced(test, owner, object)
        })
    {
        return true;
    }
    owner.default_keys().next().is_some()
        && owner
            .unsafe_siblings()
            .any(|(object, _)| object == DEFAULT_OBJECT)
        && import.imported.as_deref() == Some("default")
        && !import.namespace
        && (test.imports_in_file.iter().any(|other| {
            !std::ptr::eq(other, import)
                // A possibly matching second binding can replace the member
                // even when its source is too ambiguous to prove a call.
                && normalized_relative_import_module(&test.file, &other.source, alias_map, workspace_root)
                    .is_some_and(|module| module == normalized_module_path(&owner.file))
        }) || file_loads_owner_module(test, owner, alias_map, workspace_root)
            || barrel_reaches_owner_module(import, test, owner)
            || unplaced_second_binding(import, test, owner, alias_map, workspace_root))
}

/// The same for `import { api }` of an object that holds the owner (#22827).
/// Any binding of the whole module reaches `api` too, so the file may use it to
/// replace the member whatever the siblings do.
fn named_object_second_binding(
    import: &TypeScriptImport,
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let Some(object) = import
        .imported
        .as_deref()
        .filter(|object| !import.namespace && *object != DEFAULT_OBJECT)
    else {
        return false;
    };
    if !owner.object_keys().any(|(holder, _)| holder == object) {
        return false;
    }
    let is_open = owner.unsafe_siblings().any(|(holder, _)| holder == object);
    let owner_module = normalized_module_path(&owner.file);
    test.imports_in_file.iter().any(|other| {
        !std::ptr::eq(other, import)
            && (is_open || other.namespace)
            && normalized_relative_import_module(
                &test.file,
                &other.source,
                alias_map,
                workspace_root,
            )
            .is_some_and(|module| module == owner_module)
    }) || file_loads_owner_module(test, owner, alias_map, workspace_root)
        || (is_open
            && (barrel_reaches_owner_module(import, test, owner)
                || unplaced_second_binding(import, test, owner, alias_map, workspace_root)))
}

/// Another binding in the test file whose source the resolver cannot place
/// but that may be the owner's module (#13750): rule 5 withholds for it as it
/// does for a binding that names the module.
fn unplaced_second_binding(
    import: &TypeScriptImport,
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    test.imports_in_file.iter().any(|other| {
        !std::ptr::eq(other, import)
            && unresolved_binding_may_be_owner_module(
                other,
                &test.file,
                owner,
                alias_map,
                workspace_root,
            )
    })
}

/// A second binding whose specifier the resolver cannot place may still be
/// the owner's module (#13750), so rule 5 withholds for it when the
/// specifier is path-shaped (relative, absolute, or an alias prefix such as
/// `@/`, `~` or `#` that no tsconfig `paths` entry resolved), when its last
/// segment names the owner's module file (`@app/utils` for `src/utils.ts`,
/// `@app/lib` for `src/lib/index.ts`), or when it imports one of the owner's
/// unsafe siblings by name. A package import that matches none of these
/// (`vitest`, `lodash/merge` for an owner in `utils.ts`) is still read as
/// another module.
fn unresolved_binding_may_be_owner_module(
    other: &TypeScriptImport,
    test_file: &Path,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    if import_source_resolution(test_file, &other.source, owner, alias_map, workspace_root)
        != ImportSourceResolution::Unresolved
    {
        return false;
    }
    let source = other.source.as_str();
    let path_shaped =
        source.starts_with(['.', '/', '~', '#']) || source == "@" || source.starts_with("@/");
    let names_sibling = other.imported.as_deref().is_some_and(|imported| {
        owner
            .unsafe_siblings()
            .any(|(_, sibling)| sibling == imported)
    });
    path_shaped || names_sibling || specifier_names_owner_module_file(source, owner)
}

/// `true` when the last segment of `source` (extension dropped) is the
/// owner's file stem, or its directory name when the file is an `index`.
fn specifier_names_owner_module_file(source: &str, owner: &TypeScriptOwner) -> bool {
    let Some(last) = source.trim_end_matches('/').rsplit('/').next() else {
        return false;
    };
    let last = [
        ".d.ts", ".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs",
    ]
    .iter()
    .find_map(|extension| last.strip_suffix(extension))
    .unwrap_or(last);
    let stem = owner.file.file_stem().and_then(|stem| stem.to_str());
    let name = if stem == Some("index") {
        owner
            .file
            .parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
    } else {
        stem
    };
    !last.is_empty() && name == Some(last)
}

/// Another binding in the test file (or a dynamic load) that names a barrel
/// whose re-exports reach the owner's module (#14083 A4): `import { extend }
/// from '../src'` where `src/index` has `export * from './utils'`. Rule 5
/// withholds for it as it does for a binding that names the module.
fn barrel_reaches_owner_module(
    import: &TypeScriptImport,
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
) -> bool {
    let owner_module = normalized_module_path(&owner.file);
    test.barrel_reached_modules_in_file.iter().any(|reach| {
        reach.local.as_deref() != Some(import.local.as_str()) && reach.module == owner_module
    })
}

/// A dynamic `import("...")`, `require("...")`, `requireActual("...")` or
/// `importActual("...")` anywhere in the test file (body, hooks, describe
/// bodies, top level, sibling tests) whose literal specifier resolves to the
/// owner's module is a second binding that produces no static import record
/// (#13750). Detection is textual and whole-file, so it can only
/// over-withhold; a non-literal or `${}` template argument may name any
/// module, so it counts as a load of the owner's module.
fn file_loads_owner_module(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let owner_module = normalized_module_path(&owner.file);
    test.dynamic_load_specifiers_in_file
        .iter()
        .any(|specifier| {
            specifier == super::tests_extract::NON_LITERAL_LOAD
                || normalized_relative_import_module(
                    &test.file,
                    specifier,
                    alias_map,
                    workspace_root,
                )
                .is_some_and(|module| module == owner_module)
        })
}

/// A literal `require()` binding (recorded as a default-named namespace
/// binding) of a module whose whole export is the owner function
/// (`module.exports = <function>`, RIPR-SPEC-0243 rule 19).
pub(crate) fn commonjs_default_binding(import: &TypeScriptImport, owner: &TypeScriptOwner) -> bool {
    import.namespace
        && import.imported.as_deref() == Some("default")
        && owner.commonjs_default_export
        && owner.class_name.is_none()
}

/// The test's loop header bound `digest` to the same-named
/// member of each namespace import in a file-level table that lists `import`
/// (#13592, unjs/ohash): one iteration runs `import.local.digest(...)`, so the
/// call is the namespace member call written once for every implementation.
/// A direct namespace pick or a literal tag selecting both implementations
/// supplies the same fact (#18985). A shadow in the callback invalidates it.
fn destructured_namespace_binding(
    import: &TypeScriptImport,
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
) -> bool {
    !owner.exported_as_default
        && test.conditional_registration.is_none()
        && test.scope_bindings.iter().any(|binding| {
            binding.name == owner.name && binding.namespace_member_of.contains(&import.local)
        })
        && !local_identifier_declared_in_test_body(&test.body_text, &owner.name)
        && !local_destructured_in_test_body(&test.body_text, &owner.name)
}

fn import_references_owner_call(
    import: &TypeScriptImport,
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let body_text = test.body_text.as_str();
    // RIPR-SPEC-0243 rule 19: `require()` of a CommonJS `module.exports =
    // <function>` module returns the function itself, so the bare local call
    // reaches the owner. The shadow guard matches the default-import arm.
    if commonjs_default_binding(import, owner)
        && (owner.commonjs_whole_function || contains_call_name(body_text, &import.local))
    {
        return contains_call_name(body_text, &import.local)
            && !local_identifier_declared_in_test_body(body_text, &import.local)
            && !test.written_locals_in_file.contains(&import.local);
    }
    if import.namespace {
        return import_of_owner_name_reaches_declaration(&owner.name, owner)
            && (contains_member_call_name(body_text, &import.local, &owner.name)
                || (destructured_namespace_binding(import, test, owner)
                    && contains_call_name(body_text, &owner.name)
                    // A private digest can share its name with the public
                    // `export { replacement as digest }` picked by the test.
                    && reexport_index.direct_named_callable_export(
                        owner, test, alias_map, workspace_root,
                    )));
    }
    // RIPR-SPEC-0243 rule 5: a default import of a module whose `export
    // default { name }` object holds the owner reaches it as
    // `local.name(...)`. The whole test file (comments and titles blanked,
    // setup hooks included) must use the local for nothing else, so the
    // member cannot be reassigned, aliased, shadowed or passed elsewhere
    // first (a body-local `const local = ...` is itself such a use).
    // `import { api }` of `export const api = { name }` is the same (#22827).
    if owner
        .object_keys()
        .any(|(object, _)| import.imported.as_deref() == Some(object))
    {
        return default_object_call_keys(import, test, owner)
            .any(|key| contains_member_call_name(body_text, &import.local, key));
    }
    // A default import (`import local from './owner'`) binds the owner
    // module's default export (#4103 under-credit): credit a call through the
    // local when the owner IS that default export. An anonymous default
    // already matches via `owner.name == "default"`.
    import.imported.as_deref().is_some_and(|imported| {
        (imported == owner.name && import_of_owner_name_reaches_declaration(imported, owner))
            || (imported == "default"
                && owner.exported_as_default
                && !owner.commonjs_whole_function)
    }) && contains_call_or_jsx_name(test, &import.local)
        // Shadow guard (#4102): the same test-body declaration guard the
        // alias arm applies — a locally re-declared `local` reaches the
        // shadow, not the owner.
        && !local_identifier_declared_in_test_body(body_text, &import.local)
}

/// Keys this whole test file only calls through the default import, or the
/// import of a named object (#22827), with no other use of the object or call of a sibling that could replace the key.
pub(crate) fn default_object_call_keys<'a>(
    import: &'a TypeScriptImport,
    test: &'a TypeScriptTest,
    owner: &'a TypeScriptOwner,
) -> impl Iterator<Item = &'a str> {
    let calls = &test.default_member_only_locals_in_file;
    let object = import.imported.as_deref().filter(|_| !import.namespace);
    let object = object.filter(|object| {
        !calls.iter().any(|(local, member)| {
            *local == import.local
                && owner
                    .unsafe_siblings()
                    .any(|sibling| sibling == (*object, member.as_str()))
        })
    });
    calls.iter().filter_map(move |(local, member)| {
        let is_key = |(holder, key): (&str, &str)| Some(holder) == object && key == member.as_str();
        (*local == import.local && owner.object_keys().any(is_key)).then_some(member.as_str())
    })
}

/// An exported key is an alias for the owner only on the same default binding.
/// Keep the receiver with the key so another object's member cannot witness it.
pub(crate) fn renamed_default_member_calls(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<String> {
    let mut default_member_calls = Vec::new();
    if owner.object_keys().any(|(_, key)| key != owner.name) {
        for import in &test.imports_in_file {
            if enclosing_scope_shadows(test, &import.local)
                || !import_source_matches_owner(
                    import,
                    &test.file,
                    owner,
                    alias_map,
                    workspace_root,
                )
                || default_object_second_binding(import, test, owner, alias_map, workspace_root)
            {
                continue;
            }
            for key in default_object_call_keys(import, test, owner) {
                if key != owner.name {
                    default_member_calls.push(format!("{}.{key}", import.local));
                }
            }
        }
    }
    default_member_calls
}

/// `answer`, asked once for the names imported from one source in a row. It
/// must depend on nothing of the import but its source. A change of 800
/// functions with 80 tests asked five million times (#11738).
fn same_source_once<'a>(
    answer: impl Fn(&TypeScriptImport) -> bool,
) -> impl FnMut(&'a TypeScriptImport) -> bool {
    let mut last: Option<(&'a str, bool)> = None;
    move |import| match last {
        Some((source, kept)) if source == import.source => kept,
        _ => {
            let found = answer(import);
            last = Some((import.source.as_str(), found));
            found
        }
    }
}

pub(crate) fn import_source_matches_owner(
    import: &TypeScriptImport,
    test_file: &Path,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    import_source_resolution(test_file, &import.source, owner, alias_map, workspace_root)
        == ImportSourceResolution::OwnerModule
}

/// The directory of the nearer `tsconfig.json` / `jsconfig.json` that declares
/// its own `compilerOptions.paths` and owns `importer`, when that directory is
/// NOT the workspace root; `None` when the root config (or no config) owns it.
///
/// The walk starts at the importer's directory and climbs toward `root`
/// (bounded, `MAX_NEARER_CONFIG_HOPS`); the nearest directory holding a
/// declaring conventional config wins. A declaring root config — or no
/// declaring config at all — keeps today's root fallback exactly. The owning
/// directory is not a full compilation-unit identity (no `include`/`files`/
/// `references` modelling); callers resolve through that directory's own
/// config and fail closed when it cannot be compiled exactly (#12754).
///
/// Memoized for one analysis run beside the other resolver answers; outside
/// a [`DirectoryModuleCacheScope`] every call probes afresh so no answer
/// outlives the run that computed it.
fn nearer_paths_config_dir(root: &Path, importer: &Path) -> Option<PathBuf> {
    // The verdict depends only on the importer's directory, so the run memo
    // is keyed by it: every file in one directory shares one walk instead of
    // re-reading the same configs per file.
    let absolute = if importer.is_absolute() {
        importer.to_path_buf()
    } else {
        root.join(importer)
    };
    let dir = absolute
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| root.to_path_buf());
    run_memoized(
        &(root.to_path_buf(), dir.clone()),
        |cache| &mut cache.nearer_paths_config,
        || nearer_paths_config_dir_uncached(root, &dir),
    )
}

/// Maximum directories climbed from the importer toward the workspace root
/// looking for the nearest `paths`-declaring config.
const MAX_NEARER_CONFIG_HOPS: usize = 32;

fn nearer_paths_config_dir_uncached(root: &Path, dir: &Path) -> Option<PathBuf> {
    // The importer is not under `root`: no nearer in-root config can own it,
    // so the root map still applies. Check this before probing any config so
    // an out-of-root (or differently spelled) directory is never treated as
    // a nested config owner.
    if dir.strip_prefix(root).is_err() {
        return None;
    }
    use crate::analysis::committed_source::is_file_at;
    let mut dir = dir.to_path_buf();
    for _ in 0..MAX_NEARER_CONFIG_HOPS {
        let ts_config = dir.join("tsconfig.json");
        let js_config = dir.join("jsconfig.json");
        let declares = (is_file_at(&ts_config) && config_file_owns_paths(root, &ts_config))
            || (is_file_at(&js_config) && config_file_owns_paths(root, &js_config));
        if declares {
            return (dir != root).then_some(dir);
        }
        if dir == root {
            return None;
        }
        dir = dir.parent().map(Path::to_path_buf)?;
    }
    None
}

/// The compiled alias map for `config_dir`'s own config, memoized per run
/// beside the root map it derives from. `None` is the fail-closed verdict.
fn nested_alias_map(root_map: &TsAliasMap, config_dir: &Path) -> Option<std::rc::Rc<TsAliasMap>> {
    run_memoized(
        &(root_map.cache_digest(), config_dir.to_path_buf()),
        |cache| &mut cache.nested_alias_maps,
        || root_map.nested_for(config_dir).ok().map(std::rc::Rc::new),
    )
}

/// Which alias map governs non-relative specifiers for one importer (#12754).
pub(crate) enum ImporterAliasMap {
    /// No nearer config owns `paths`: the workspace-root map applies.
    Root,
    /// The importer's nearest package config, compiled exactly.
    Nested(std::rc::Rc<TsAliasMap>),
    /// A nearer package config (in this directory) owns `paths` but cannot
    /// be compiled exactly.
    NestedUnavailable(PathBuf),
}

/// Whether `specifier` may be claimed by an importer's uncompilable package
/// config in `config_dir`, or by the root map: either one means the
/// specifier must stay unresolved rather than fall through to a package name.
pub(crate) fn unavailable_config_claims(
    root_map: &TsAliasMap,
    config_dir: &Path,
    specifier: &str,
) -> bool {
    (root_map.has_tsconfig() && root_map.paths_key_matches(specifier))
        || super::tsconfig::package_config_claims(root_map.root(), config_dir, specifier)
}

/// The alias map that governs `importer`'s non-relative specifiers.
pub(crate) fn importer_alias_map(
    root_map: &TsAliasMap,
    root: &Path,
    importer: &Path,
) -> ImporterAliasMap {
    match nearer_paths_config_dir(root, importer) {
        None => ImporterAliasMap::Root,
        Some(config_dir) => match nested_alias_map(root_map, &config_dir) {
            Some(nested) => ImporterAliasMap::Nested(nested),
            None => ImporterAliasMap::NestedUnavailable(config_dir),
        },
    }
}

/// Resolve an import specifier relative to `test_file` to a normalized module
/// path string (no extension, forward-slash separated).
///
/// For relative specifiers (`./`, `../`, or exactly `.` / `..`), performs the
/// usual path-join. When `workspace_root` is known and the joined path names
/// an in-root directory with no sibling file module, the directory resolves
/// through [`resolve_directory_module`] (package.json `main`, else `index`),
/// mirroring the Node/TypeScript lookup order (#4546).
///
/// For non-relative specifiers, consults `alias_map` when provided:
/// - If the alias map successfully resolves the specifier to a unique workspace
///   file, returns that file's normalized module path.
/// - Otherwise returns `None` (fail-closed).
pub(crate) fn normalized_relative_import_module(
    test_file: &Path,
    source: &str,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<String> {
    // The answer depends on the importer and specifier, never on the owner
    // being matched, but the owners x tests x imports walk asks it once per
    // owner. Memoized per run (#14364): a hit borrows the importer path and
    // specifier as the key and clones only the cached answer.
    let alias_digest = alias_map.map(TsAliasMap::cache_digest);
    let cached = RUN_RESOLVER_CACHE.with(|cache| {
        let cache = cache.try_borrow().ok()?;
        cache
            .as_ref()?
            .import_modules
            .iter()
            .find(|table| {
                table.alias_digest == alias_digest
                    && table.root.as_deref().map(Path::as_os_str)
                        == workspace_root.map(Path::as_os_str)
            })?
            .by_importer
            .get(test_file.as_os_str())?
            .get(source)
            .cloned()
    });
    if let Some(resolved) = cached {
        return resolved;
    }
    let resolved = normalized_relative_import_module_uncached(
        test_file,
        source,
        alias_map,
        workspace_root,
        true,
    );
    RUN_RESOLVER_CACHE.with(|cache| {
        if let Ok(mut cache) = cache.try_borrow_mut()
            && let Some(cache) = cache.as_mut()
        {
            let position = cache.import_modules.iter().position(|table| {
                table.alias_digest == alias_digest
                    && table.root.as_deref().map(Path::as_os_str)
                        == workspace_root.map(Path::as_os_str)
            });
            let table = match position {
                Some(position) => &mut cache.import_modules[position],
                None => {
                    cache.import_modules.push(ImportModuleTable {
                        alias_digest,
                        root: workspace_root.map(Path::to_path_buf),
                        by_importer: HashMap::new(),
                    });
                    let last = cache.import_modules.len() - 1;
                    &mut cache.import_modules[last]
                }
            };
            table
                .by_importer
                .entry(test_file.as_os_str().to_os_string())
                .or_default()
                .insert(source.to_string(), resolved.clone());
        }
    });
    resolved
}

/// Where a module's `export ... from` points inside the workspace, as cached
/// facts keep it for [`settled_export_target`]: the module, a NUL and extension.
pub(super) fn export_target_module(
    importer: &Path,
    source: &str,
    alias_map: Option<&TsAliasMap>,
    root: &Path,
) -> Option<String> {
    let resolved =
        normalized_relative_import_module_uncached(importer, source, alias_map, Some(root), false)?;
    let extension = &source[strip_typescript_module_extension(source).len()..];
    let target = format!("{resolved}\0{extension}");
    Some(target.trim_end_matches('\0').to_string())
}

/// The module `target` names now, build output tied to its source.
fn settled_export_target(root: &Path, target: &str) -> String {
    let (module, extension) = target.split_once('\0').unwrap_or((target, ""));
    match build_output_at(root, &format!("{module}{extension}"), module).1 {
        BuildOutput::Source(source) if !module.starts_with('/') => source,
        _ => module.to_string(),
    }
}

fn normalized_relative_import_module_uncached(
    test_file: &Path,
    source: &str,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    ties_build_output: bool,
) -> Option<String> {
    #[cfg(test)]
    IMPORT_MODULES_COMPUTED.with(|count| count.set(count.get() + 1));
    // `.` and `..` name the current / parent directory module
    // (`require('..')`, #4546) exactly like `./` and `../` prefixes do.
    if is_relative_specifier(source) {
        // Standard relative resolution.
        // An absolute test file keeps its leading `/` (#4207), matching the
        // alias branch and `normalized_module_path`, so both sides of a
        // module comparison spell the same file identically.
        let parent_path = normalized_path(test_file.parent().unwrap_or_else(|| Path::new("")));
        let absolute = parent_path.starts_with('/');
        let mut parts = parent_path
            .split('/')
            .filter(|part| !part.is_empty() && *part != ".")
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        let normalized_source = source.replace('\\', "/");
        let mut escaped_root = false;
        for part in normalized_source.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    escaped_root |= parts.pop().is_none();
                }
                _ => parts.push(part.to_string()),
            }
        }
        let joined = parts.join("/");
        let module = strip_typescript_module_extension(&joined);
        if escaped_root && !ties_build_output {
            return None;
        }
        // Build output maps back to its source where the project establishes
        // it (#4551, #21707). An entry the repository keeps wins (#4800); an
        // ignored, untracked one reads as absent (#17559). This comes before
        // the directory module: `dist/types/index.js` is build output too.
        if ties_build_output
            && let Some(root) = workspace_root
            && !escaped_root
            && !absolute
            && let (_, BuildOutput::Source(source_module)) = build_output_at(root, &joined, &module)
        {
            return Some(source_module);
        }
        // Directory resolution only for an extensionless specifier whose
        // join stayed inside the workspace root; otherwise the historical
        // lexical module is kept.
        // An absolute join is not workspace-relative, so root probes are skipped.
        if let Some(root) = workspace_root
            && !escaped_root
            && !absolute
            && module == joined
        {
            if alias_map
                .and_then(|map| map.own_build_entry(test_file, &module))
                .is_some()
                && !file_module_exists(root, &module)
            {
                // A declared source is not the loaded build artifact.
                return None;
            }
            // `./parse/`, `.` and `..` name the directory also beside a file
            // `parse.js` (#22594).
            let directory_only =
                matches!(normalized_source.rsplit('/').next(), Some("" | "." | ".."))
                    && !module.is_empty();
            let looked_up = if directory_only {
                format!("{module}/")
            } else {
                module.clone()
            };
            if let Some(resolved) = resolve_directory_module(root, &looked_up) {
                return Some(resolved);
            }
            if directory_only {
                // Not the file module of the same name.
                return Some(looked_up);
            }
        }
        return Some(if absolute {
            format!("/{module}")
        } else {
            module
        });
    }

    // Non-relative specifier — consult alias map if available.
    let alias_map = alias_map?;
    let root = workspace_root?;
    // Per-package resolution (#12754): when the importer lives under a nearer
    // config that declares its own `compilerOptions.paths`, that config — not
    // the root map — is the importer's owner. Resolve through the nested
    // config's own map, and stay unresolved (the existing
    // `typescript_path_alias_unresolved` gap discloses the miss) when it
    // cannot be compiled exactly. Root fallback is unchanged when no nearer
    // config declares `paths`.
    let importer_map = importer_alias_map(alias_map, root, test_file);
    // A `#` subpath import resolves through the importer's nearest
    // `package.json` `imports` field unless a `paths` key of the governing
    // config claims it (`tsc` applies `paths` first).
    if source.starts_with('#') {
        let claimed = match &importer_map {
            ImporterAliasMap::Nested(nested) => {
                nested.has_tsconfig() && nested.paths_key_matches(source)
            }
            ImporterAliasMap::NestedUnavailable(config_dir) => {
                unavailable_config_claims(alias_map, config_dir, source)
            }
            ImporterAliasMap::Root => {
                alias_map.has_tsconfig() && alias_map.paths_key_matches(source)
            }
        };
        if !claimed {
            let resolved_path = alias_map.resolve_subpath_import(test_file, source)?;
            let normalized = normalized_path(&resolved_path);
            return Some(strip_typescript_module_extension(&normalized));
        }
    }
    match importer_map {
        ImporterAliasMap::Nested(nested) => {
            let resolved_path = run_cached_alias_resolution(&nested, source)?;
            let normalized = normalized_path(&resolved_path);
            return Some(strip_typescript_module_extension(&normalized));
        }
        // The owning package config cannot be compiled exactly: withhold a
        // specifier that it or the root map would claim (a `paths` key can
        // shadow a package name), but let an unclaimed workspace package
        // name fall through as before.
        ImporterAliasMap::NestedUnavailable(config_dir) => {
            if unavailable_config_claims(alias_map, &config_dir, source) {
                return None;
            }
        }
        ImporterAliasMap::Root => {}
    }
    let resolved_path = run_cached_alias_resolution(alias_map, source)?;
    // Normalize the resolved workspace-relative path to a module string.
    let normalized = normalized_path(&resolved_path);
    Some(strip_typescript_module_extension(&normalized))
}

/// Extensions probed for a file module, in the TypeScript/Node lookup order.
pub(super) const DIRECTORY_MODULE_EXTENSIONS: [&str; 8] =
    ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];

/// Resolve a workspace-relative module path that names a DIRECTORY to the
/// module the directory loads (#4546): the directory's `package.json` `main`
/// when present, else its `index` file.
///
/// Returns `None` (the caller keeps the lexical module) when the path is not
/// a real in-root directory (symlinks are not followed), when a sibling file
/// module (`<module>.<ext>`) exists and wins the lookup, or when nothing in
/// the directory resolves. A `package.json` that is unreadable (over the
/// config cap, not a regular file), is not valid JSON, or names a `main`
/// that is absolute, escapes the workspace root, or does not resolve to a
/// supported source file also yields `None`: the specifier stays unresolved
/// rather than being credited to a guessed module (fail-closed).
///
/// A trailing `/` on `module` asks for the directory alone, so a sibling file
/// module does not win (#22594).
///
/// Memoized per analysis run by [`DirectoryModuleCacheScope`] (#4638
/// review): the owners x tests x imports loop asks the same question for
/// the same `(root, module)` many times, and each uncached answer costs
/// several filesystem probes.
fn resolve_directory_module(root: &Path, module: &str) -> Option<String> {
    let key = (root.to_path_buf(), module.to_string());
    let cached = RUN_RESOLVER_CACHE.with(|cache| {
        cache.try_borrow().ok().and_then(|cache| {
            cache
                .as_ref()
                .and_then(|cache| cache.directory_modules.get(&key).cloned())
        })
    });
    if let Some(resolved) = cached {
        return resolved;
    }
    let resolved = resolve_directory_module_uncached(root, module);
    RUN_RESOLVER_CACHE.with(|cache| {
        if let Ok(mut cache) = cache.try_borrow_mut()
            && let Some(cache) = cache.as_mut()
        {
            cache.directory_modules.insert(key, resolved.clone());
        }
    });
    resolved
}

/// What the workspace-relative import target `joined` (`module` without its
/// extension) says about build output, with the project directory it belongs
/// to, when nothing the repository keeps exists there. Each project's layouts
/// are read once per analysis run while a [`DirectoryModuleCacheScope`] is
/// open and on every call outside one, so a config edit is seen by the next
/// run (#4800 review).
pub(super) fn build_output_at(root: &Path, joined: &str, module: &str) -> (String, BuildOutput) {
    let located = super::build_output::locate_in_workspace(root, joined, |project| {
        run_memoized(
            &root.join(project),
            |cache| &mut cache.build_output_layouts,
            || std::sync::Arc::new(BuildOutputLayouts::load(root, project)),
        )
    });
    if located.1 != BuildOutput::Elsewhere
        && !super::ignored_emit::join_is_free_or_ignored_emit(root, joined, module)
    {
        return (String::new(), BuildOutput::Elsewhere);
    }
    located
}

/// Per-run resolver answers, alive only while a [`DirectoryModuleCacheScope`]
/// is open on this thread: directory-module answers keyed by
/// `(workspace root, module)` and the build layouts keyed by project. Outside
/// a scope nothing is cached, so no answer outlives the run that computed it
/// (an LSP session sees filesystem changes on its next run).
#[derive(Default)]
struct RunResolverCache {
    import_files: HashMap<(PathBuf, PathBuf), Option<bool>>,
    /// What the `.then` handler rule (#21650) asks of a file, once per run.
    promise_is_global: HashMap<PathBuf, bool>,
    /// The callback-record rule's answer (#20895) for one changed statement.
    inert_changes: HashMap<super::callback_written_local::OwnerChange, bool>,
    module_loads:
        HashMap<PathBuf, Option<std::sync::Arc<super::then_handler_rejected::ModuleLoads>>>,
    package_manifests: HashMap<PathBuf, Option<std::sync::Arc<serde_json::Value>>>,
    sole_repair_bindings: HashMap<PathBuf, std::sync::Arc<HashSet<String>>>,
    stable_repair_callables: HashMap<PathBuf, std::sync::Arc<HashSet<String>>>,
    directory_modules: HashMap<(PathBuf, String), Option<String>>,
    build_output_layouts: HashMap<PathBuf, std::sync::Arc<BuildOutputLayouts>>,
    /// Alias-map answers keyed by `(alias-map digest, specifier)` (#10925).
    alias_resolutions: HashMap<((u64, u64), String), Option<PathBuf>>,
    /// The committed-snapshot reader's verdict per config directory
    /// (RIPR-SPEC-0258, #7708): `Some(mentions_vitest)` when the directory's
    /// configs are clean, `None` when one refuses. Keyed by the directory and
    /// whether it may be a symlink (the analysis root).
    config_directories: HashMap<(PathBuf, bool), Option<bool>>,
    snapshot_superprojects: HashMap<PathBuf, bool>,
    /// Directory listings the alias resolver read, by absolute path
    /// (`None`: unreadable). One read per directory per run.
    directory_listings:
        HashMap<PathBuf, Option<std::sync::Arc<crate::analysis::disk_spelling::DirNames>>>,
    /// Tracked `*.snap` files per analysis root (`None`: unknown).
    tracked_snapshots: HashMap<PathBuf, Option<std::sync::Arc<HashSet<String>>>>,
    /// Untracked gitignored paths per analysis root (#17559; `None`: unknown).
    ignored_untracked: HashMap<
        PathBuf,
        Option<std::sync::Arc<crate::analysis::committed_source::IgnoredUntrackedPaths>>,
    >,
    /// Owning nearer-config directory (#12754), keyed by
    /// `(workspace root, importer directory)`.
    nearer_paths_config: HashMap<(PathBuf, PathBuf), Option<PathBuf>>,
    /// Per-package alias maps (#12754), keyed by the root map digest and the
    /// owning config directory; `None` is the fail-closed verdict.
    nested_alias_maps: HashMap<((u64, u64), PathBuf), NestedAliasVerdict>,
    /// What each text says to `owner_mentions/callers.rs`.
    caller_texts: HashMap<CallerTextKey, std::rc::Rc<super::classifier::CallerText>>,
    /// Per-body shadow indexes (#10925), keyed by the body text itself so a
    /// hit can never answer for different source. Bounded by
    /// `MAX_RUN_SHADOW_INDEXES`; past it bodies fall back to the exact
    /// per-identifier path.
    shadow_indexes: HashMap<String, std::rc::Rc<super::shadow_index::BodyShadowIndex>>,
    /// Masked texts (#11613), keyed by the text itself so a hit can never
    /// answer for different source. Bounded by `MAX_RUN_MASK_BYTES`; past it
    /// a new text is masked on every call.
    masks: HashMap<String, std::rc::Rc<str>>,
    mask_bytes: usize,
    /// Resolved import modules (#14364), one table per (alias map, root)
    /// pair the run used, keyed inside by importer path then specifier.
    import_modules: Vec<ImportModuleTable>,
}

/// Import-module answers for one (alias-map digest, workspace root) pair.
struct ImportModuleTable {
    alias_digest: Option<(u64, u64)>,
    root: Option<PathBuf>,
    /// Keyed by the importer's raw spelling: hashing a `Path` walks its
    /// components, which costs more than the lookup saves. Two spellings of
    /// one path are two keys, each computed from its own input.
    by_importer: HashMap<std::ffi::OsString, HashMap<String, Option<String>>>,
}

type NestedAliasVerdict = Option<std::rc::Rc<TsAliasMap>>;

const MAX_RUN_SHADOW_INDEXES: usize = 4096;

/// Bytes of text and mask one run may keep.
const MAX_RUN_MASK_BYTES: usize = 32 * 1024 * 1024;

#[cfg(test)]
thread_local! {
    /// Alias-map resolutions actually computed (not served from the run memo).
    pub(crate) static ALIAS_RESOLUTIONS_COMPUTED: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
    /// Import modules actually resolved (not served from the run memo).
    pub(crate) static IMPORT_MODULES_COMPUTED: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
    /// Texts actually masked (not served from the run memo).
    pub(crate) static MASKS_COMPUTED: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// `alias_map.resolve(specifier)`, memoized for one analysis run (#10925).
///
/// A non-relative specifier is resolved against the same immutable alias map
/// and package table for every owner x test x import combination (about 65k
/// calls over ~200 distinct specifiers on zod), and each uncached answer
/// scans the package table and probes source paths. The key carries the
/// map's content digest, so two maps in one scope never answer for each
/// other. Outside a [`DirectoryModuleCacheScope`] nothing is stored and every
/// call resolves afresh, like the directory-module memo beside it.
fn run_cached_alias_resolution(alias_map: &TsAliasMap, specifier: &str) -> Option<PathBuf> {
    run_memoized(
        &(alias_map.cache_digest(), specifier.to_string()),
        |cache| &mut cache.alias_resolutions,
        || {
            #[cfg(test)]
            ALIAS_RESOLUTIONS_COMPUTED.with(|count| count.set(count.get() + 1));
            alias_map.resolve(specifier)
        },
    )
}

/// The per-body shadow index for `body_text`, built once per analysis run
/// (#10925). `None` outside a [`DirectoryModuleCacheScope`] or past the
/// bound: the caller then runs the exact per-identifier scan, so no index
/// outlives the run that built it.
fn run_cached_shadow_index(
    body_text: &str,
) -> Option<std::rc::Rc<super::shadow_index::BodyShadowIndex>> {
    RUN_RESOLVER_CACHE.with(|cache| {
        let mut cache = cache.try_borrow_mut().ok()?;
        let cache = cache.as_mut()?;
        if let Some(index) = cache.shadow_indexes.get(body_text) {
            return Some(std::rc::Rc::clone(index));
        }
        if cache.shadow_indexes.len() >= MAX_RUN_SHADOW_INDEXES {
            return None;
        }
        let index = std::rc::Rc::new(super::shadow_index::BodyShadowIndex::build(body_text));
        cache
            .shadow_indexes
            .insert(body_text.to_string(), std::rc::Rc::clone(&index));
        Some(index)
    })
}

/// `mask(text)`, computed once per text and analysis run (#11613). Outside a
/// [`DirectoryModuleCacheScope`] or past the byte bound nothing is stored.
pub(super) fn run_cached_mask(text: &str, mask: impl FnOnce(&str) -> String) -> String {
    let cached = RUN_RESOLVER_CACHE.with(|cache| {
        let cache = cache.try_borrow().ok()?;
        cache.as_ref()?.masks.get(text).cloned()
    });
    if let Some(masked) = cached {
        return masked.to_string();
    }
    #[cfg(test)]
    MASKS_COMPUTED.with(|count| count.set(count.get() + 1));
    let masked = mask(text);
    RUN_RESOLVER_CACHE.with(|cache| {
        if let Ok(mut cache) = cache.try_borrow_mut()
            && let Some(cache) = cache.as_mut()
        {
            let bytes = text.len() + masked.len();
            if cache.mask_bytes + bytes <= MAX_RUN_MASK_BYTES {
                cache.mask_bytes += bytes;
                cache
                    .masks
                    .insert(text.to_string(), std::rc::Rc::from(masked.as_str()));
            }
        }
    });
    masked
}

/// Memoize `compute` for one analysis run, keyed by `key`, in the field
/// `slot` picks. Outside a [`DirectoryModuleCacheScope`] nothing is stored,
/// so no answer outlives the run that computed it.
fn run_memoized<K: Clone + Eq + std::hash::Hash, V: Clone>(
    key: &K,
    slot: impl Fn(&mut RunResolverCache) -> &mut HashMap<K, V>,
    compute: impl FnOnce() -> V,
) -> V {
    let cached = RUN_RESOLVER_CACHE.with(|cache| {
        cache.try_borrow_mut().ok().and_then(|mut cache| {
            cache
                .as_mut()
                .and_then(|cache| slot(cache).get(key).cloned())
        })
    });
    if let Some(value) = cached {
        return value;
    }
    let value = compute();
    RUN_RESOLVER_CACHE.with(|cache| {
        if let Ok(mut cache) = cache.try_borrow_mut()
            && let Some(cache) = cache.as_mut()
        {
            slot(cache).insert(key.clone(), value.clone());
        }
    });
    value
}

/// Per-run memo of whether a changed statement decides nothing later (#20895).
pub(super) fn run_cached_inert_change(
    change: &super::callback_written_local::OwnerChange,
    compute: impl FnOnce() -> bool,
) -> bool {
    run_memoized(change, |cache| &mut cache.inert_changes, compute)
}

/// Per-run memo of whether a test file leaves `Promise` alone.
pub(super) fn run_cached_promise_is_global(file: &Path, compute: impl FnOnce() -> bool) -> bool {
    run_memoized(
        &file.to_path_buf(),
        |cache| &mut cache.promise_is_global,
        compute,
    )
}

/// Per-run memo of the specifiers one module loads by.
pub(super) fn run_cached_module_loads(
    file: &Path,
    compute: impl FnOnce() -> Option<std::sync::Arc<super::then_handler_rejected::ModuleLoads>>,
) -> Option<std::sync::Arc<super::then_handler_rejected::ModuleLoads>> {
    run_memoized(
        &file.to_path_buf(),
        |cache| &mut cache.module_loads,
        compute,
    )
}

/// Per-run memo of one parsed `package.json`.
pub(super) fn run_cached_package_manifest(
    path: &Path,
    compute: impl FnOnce() -> Option<std::sync::Arc<serde_json::Value>>,
) -> Option<std::sync::Arc<serde_json::Value>> {
    run_memoized(
        &path.to_path_buf(),
        |cache| &mut cache.package_manifests,
        compute,
    )
}

/// The alias map in force, the file, and a hash of its text.
type CallerTextKey = (Option<(u64, u64)>, PathBuf, u64);

pub(super) fn caller_text_memoized(
    key: &CallerTextKey,
    compute: impl FnOnce() -> std::rc::Rc<super::classifier::CallerText>,
) -> std::rc::Rc<super::classifier::CallerText> {
    run_memoized(key, |cache| &mut cache.caller_texts, compute)
}

/// Names with exactly one binding anywhere in a parsed test file. Counting
/// nested and type declarations can only send a call to the site-specific check.
pub(super) fn sole_repair_binding(file: &Path, source: &str, local: &str) -> bool {
    let names = run_memoized(
        &file.to_path_buf(),
        |cache| &mut cache.sole_repair_bindings,
        || {
            let names = parse_on_worker(file, source, |file, source, allocator| {
                use oxc_ast_visit::Visit;
                #[derive(Default)]
                struct Bindings<'a> {
                    seen: HashSet<&'a str>,
                    repeated: HashSet<&'a str>,
                }
                impl<'a> Visit<'a> for Bindings<'a> {
                    fn visit_binding_identifier(
                        &mut self,
                        id: &oxc_ast::ast::BindingIdentifier<'a>,
                    ) {
                        if !self.seen.insert(id.name.as_str()) {
                            self.repeated.insert(id.name.as_str());
                        }
                    }
                }
                let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
                if !parsed.errors.is_empty() || tests_extract::file_is_opaque(source) {
                    return HashSet::new();
                }
                let mut bindings = Bindings::default();
                bindings.visit_program(&parsed.program);
                bindings
                    .seen
                    .difference(&bindings.repeated)
                    .map(|name| (*name).to_owned())
                    .collect()
            });
            std::sync::Arc::new(names.unwrap_or_default())
        },
    );
    names.contains(local)
}

/// A live ES export still has to hold the changed callable. Scan writes in
/// nested functions too: one of them can run during module initialization.
pub(super) fn stable_repair_callable(owner: &TypeScriptOwner, source: &str) -> bool {
    let names = run_memoized(
        &owner.file,
        |cache| &mut cache.stable_repair_callables,
        || {
            std::sync::Arc::new(
                parse_on_worker(&owner.file, source, |file, source, allocator| {
                    let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
                    let mut names = HashSet::new();
                    if !parsed.errors.is_empty() || tests_extract::file_is_opaque(source) {
                        return names;
                    }
                    let body = &parsed.program.body;
                    let Some(reassigned) =
                        super::repair_export_writes::module_writes(&parsed.program)
                    else {
                        return names;
                    };
                    for statement in body {
                        let declaration = match statement {
                            Statement::ExportNamedDeclaration(export) => {
                                export.declaration.as_ref()
                            }
                            Statement::ExportDefaultDeclaration(export) => {
                                if let ExportDefaultDeclarationKind::FunctionDeclaration(function) =
                                    &export.declaration
                                    && let Some(id) = &function.id
                                    && function.body.is_some()
                                {
                                    names.insert(id.name.to_string());
                                }
                                continue;
                            }
                            other => other.as_declaration(),
                        };
                        match declaration {
                            Some(Declaration::FunctionDeclaration(function))
                                if function.body.is_some() =>
                            {
                                if let Some(id) = &function.id {
                                    names.insert(id.name.to_string());
                                }
                            }
                            Some(Declaration::VariableDeclaration(decl))
                                if decl.kind.is_const() =>
                            {
                                for item in &decl.declarations {
                                    if let BindingPattern::BindingIdentifier(id) = &item.id
                                        && matches!(
                                            item.init,
                                            Some(
                                                Expression::FunctionExpression(_)
                                                    | Expression::ArrowFunctionExpression(_)
                                            )
                                        )
                                    {
                                        names.insert(id.name.to_string());
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    names.retain(|name| !reassigned.contains(name.as_str()));
                    names
                })
                .unwrap_or_default(),
            )
        },
    );
    names.contains(&owner.name)
}

/// Per-run memo of one config directory's snapshot-config verdict.
pub(crate) fn run_cached_config_directory(
    directory: &Path,
    allow_symlink: bool,
    compute: impl FnOnce() -> Option<bool>,
) -> Option<bool> {
    run_memoized(
        &(directory.to_path_buf(), allow_symlink),
        |cache| &mut cache.config_directories,
        compute,
    )
}

/// A checkout's enclosing Git repository only needs one probe per run.
pub(crate) fn run_cached_snapshot_superproject(
    root: &Path,
    compute: impl FnOnce() -> bool,
) -> bool {
    run_memoized(
        &root.to_path_buf(),
        |cache| &mut cache.snapshot_superprojects,
        compute,
    )
}

/// Per-run memo of one directory's entry names for the alias resolver.
pub(crate) fn run_cached_directory_listing(
    directory: &Path,
    compute: impl FnOnce() -> Option<std::sync::Arc<crate::analysis::disk_spelling::DirNames>>,
) -> Option<std::sync::Arc<crate::analysis::disk_spelling::DirNames>> {
    run_memoized(
        &directory.to_path_buf(),
        |cache| &mut cache.directory_listings,
        compute,
    )
}

/// Per-run memo of the tracked `*.snap` files under `root`.
pub(crate) fn run_cached_tracked_snapshots(
    root: &Path,
    compute: impl FnOnce() -> Option<std::sync::Arc<HashSet<String>>>,
) -> Option<std::sync::Arc<HashSet<String>>> {
    run_memoized(
        &root.to_path_buf(),
        |cache| &mut cache.tracked_snapshots,
        compute,
    )
}

/// Per-run memo of the untracked gitignored paths under `root` (#17559).
pub(crate) fn run_cached_ignored_untracked(
    root: &Path,
    compute: impl FnOnce() -> Option<
        std::sync::Arc<crate::analysis::committed_source::IgnoredUntrackedPaths>,
    >,
) -> Option<std::sync::Arc<crate::analysis::committed_source::IgnoredUntrackedPaths>> {
    run_memoized(
        &root.to_path_buf(),
        |cache| &mut cache.ignored_untracked,
        compute,
    )
}

thread_local! {
    static RUN_RESOLVER_CACHE: std::cell::RefCell<Option<RunResolverCache>> =
        const { std::cell::RefCell::new(None) };
}

/// One analysis run's resolver memo: opening it installs a fresh, empty
/// cache on this thread; dropping it restores whatever was there before
/// (normally nothing). The cache is an explicit per-run scope rather than a
/// parameter because `workspace_root` reaches the resolver through ~30
/// signatures in the related-test and classifier walks.
pub(crate) struct DirectoryModuleCacheScope {
    previous: Option<RunResolverCache>,
}

impl DirectoryModuleCacheScope {
    pub(crate) fn open() -> Self {
        let previous = RUN_RESOLVER_CACHE.with(|cache| {
            cache
                .try_borrow_mut()
                .ok()
                .and_then(|mut cache| cache.replace(RunResolverCache::default()))
        });
        Self { previous }
    }
}

impl Drop for DirectoryModuleCacheScope {
    fn drop(&mut self) {
        let previous = self.previous.take();
        RUN_RESOLVER_CACHE.with(|cache| {
            if let Ok(mut cache) = cache.try_borrow_mut() {
                *cache = previous;
            }
        });
    }
}

fn resolve_directory_module_uncached(root: &Path, module: &str) -> Option<String> {
    let (module, directory_only) = match module.strip_suffix('/') {
        Some(module) => (module, true),
        None => (module, false),
    };
    let directory = if module.is_empty() {
        root.to_path_buf()
    } else {
        root.join(module)
    };
    // The project folder itself may be opened through a symlink (#23579).
    let is_directory = match module.is_empty() {
        true => directory.is_dir(),
        false => is_real_directory(&directory),
    };
    if !is_directory || (!directory_only && file_module_exists(root, module)) {
        return None;
    }
    let manifest = directory.join("package.json");
    if !super::bounded_read::config_regular_file_present(root, &manifest) {
        return index_module(root, module);
    }
    let text = read_config_capped(root, &manifest).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    match value.get("main") {
        Some(serde_json::Value::String(main)) => package_main_module(root, module, main),
        // No `main`: the directory falls back to its index file.
        None => index_module(root, module),
        // A non-string `main` is not a path Node would honour.
        Some(_) => None,
    }
}

/// The module a directory `package.json` `main` names, resolved inside the
/// workspace root: a file module (with or without a supported extension), or
/// the `index` of a directory it names.
fn package_main_module(root: &Path, module: &str, main: &str) -> Option<String> {
    let main = main.replace('\\', "/");
    if main.is_empty() || main.starts_with('/') || main.contains(':') {
        return None;
    }
    let mut parts = module
        .split('/')
        .filter(|part| !part.is_empty())
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    for part in main.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                // Escaping the workspace root fails closed.
                parts.pop()?;
            }
            _ => parts.push(part.to_string()),
        }
    }
    let target = parts.join("/");
    if target.is_empty() {
        return None;
    }
    let stripped = strip_typescript_module_extension(&target);
    if stripped != target {
        // `main` carries a supported extension: it must name that file.
        return is_real_file(&root.join(&target)).then_some(stripped);
    }
    if file_module_exists(root, &target) {
        return Some(target);
    }
    if is_real_directory(&root.join(&target)) {
        return index_module(root, &target);
    }
    None
}

/// `<module>/index` when the directory holds an index file module.
fn index_module(root: &Path, module: &str) -> Option<String> {
    let index = if module.is_empty() {
        "index".to_string()
    } else {
        format!("{module}/index")
    };
    file_module_exists(root, &index).then_some(index)
}

/// Whether `<module>.<ext>` exists as a regular file for a supported
/// extension.
pub(super) fn file_module_exists(root: &Path, module: &str) -> bool {
    !module.is_empty()
        && DIRECTORY_MODULE_EXTENSIONS
            .iter()
            .any(|extension| is_real_file(&root.join(format!("{module}.{extension}"))))
}

fn is_real_file(path: &Path) -> bool {
    use crate::analysis::committed_source::{EntryKind, entry_kind_at};
    matches!(entry_kind_at(path), Ok(EntryKind::File))
}

fn is_real_directory(path: &Path) -> bool {
    use crate::analysis::committed_source::{EntryKind, entry_kind_at};
    matches!(entry_kind_at(path), Ok(EntryKind::Directory))
}

pub(crate) fn normalized_module_path(path: &Path) -> String {
    strip_typescript_module_extension(&normalized_path(path))
}

pub(super) fn strip_typescript_module_extension(path: &str) -> String {
    for suffix in [".tsx", ".mts", ".cts", ".ts", ".jsx", ".mjs", ".cjs", ".js"] {
        if let Some(stripped) = path.strip_suffix(suffix) {
            return stripped.to_string();
        }
    }
    path.to_string()
}

pub(crate) fn contains_member_call_name(
    body_text: &str,
    object_name: &str,
    method_name: &str,
) -> bool {
    if !is_safe_javascript_identifier(object_name) || !is_safe_javascript_identifier(method_name) {
        return false;
    }
    // Plain, optional-chain (`obj?.m(`) and non-null (`obj!.m(`) member calls
    // all reach the same member of the same object binding (#4103
    // under-credit: the punctuated forms were invisible to every member arm).
    [
        format!("{object_name}.{method_name}("),
        format!("{object_name}?.{method_name}("),
        format!("{object_name}!.{method_name}("),
    ]
    .iter()
    .any(|needle| {
        body_text.match_indices(needle.as_str()).any(|(idx, _)| {
            let prefix = body_text[..idx].trim_end();
            let root = prefix.ends_with("...")
                || (has_member_call_boundary(body_text, idx) && !prefix.ends_with('.'));
            root && !line_prefix_looks_like_comment_or_string(body_text, idx)
                && !inside_block_comment(body_text, idx)
        })
    })
}

/// `true` when `body_text` contains an `object.property` MEMBER READ — the
/// property is not extended into a longer identifier and is not called.
/// Getter owners are invoked by such reads, so this is their call needle
/// (#4104-B). `cart.total(` (an actual call) is deliberately NOT a read
/// match; the call needle covers it. Neither is the target of a plain `=`,
/// which runs the setter; `+=` and `++` read the member first (#23432).
pub(crate) fn contains_member_read_name(
    body_text: &str,
    object_name: &str,
    property_name: &str,
) -> bool {
    if !is_safe_javascript_identifier(object_name) || !is_safe_javascript_identifier(property_name)
    {
        return false;
    }
    let needle = format!("{object_name}.{property_name}");
    body_text.match_indices(&needle).any(|(idx, _)| {
        has_member_call_boundary(body_text, idx)
            && !line_prefix_looks_like_comment_or_string(body_text, idx)
            && !inside_block_comment(body_text, idx)
            && body_text.get(idx + needle.len()..).is_none_or(|rest| {
                !rest.starts_with(|ch| is_javascript_identifier_char(ch) || ch == '(')
                    && !is_plain_assignment(rest)
            })
    })
}

/// Whether `rest`, the text after a member, assigns it with a plain `=`.
fn is_plain_assignment(rest: &str) -> bool {
    rest.trim_start()
        .strip_prefix('=')
        .is_some_and(|value| !value.starts_with(['=', '>']))
}

/// The text after a constructor name with one optional balanced type-argument
/// list (`<number>`, `<Map<string, T[]>>`) skipped, or `rest` unchanged when it
/// does not start with `<`. `None` (callers fail closed) when the list holds
/// anything but type tokens (identifier characters, whitespace, `,` `.` `[` `]`
/// `|` `&` and nested `<>`) or is unbalanced. Type arguments do not change which
/// class is constructed (#18093). A JS comparison `new Foo < a > (b)` would
/// read as a type list; it is a theoretical false relation, bounded by the
/// type-only content rule (`new C<a + b>(` stays closed).
pub(crate) fn skip_type_arguments(rest: &str) -> Option<&str> {
    let Some(inner) = rest.strip_prefix('<') else {
        return Some(rest);
    };
    let mut depth = 1usize;
    for (idx, ch) in inner.char_indices() {
        match ch {
            '<' => depth += 1,
            '>' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&inner[idx + 1..]);
                }
            }
            ',' | '.' | '[' | ']' | '|' | '&' => {}
            ch if ch.is_whitespace() || is_javascript_identifier_char(ch) => {}
            _ => return None,
        }
    }
    None
}

/// `true` when `body_text` constructs `class_name` with `new class_name(`.
/// Boundary-guarded on both sides: `newX(` and `renew Wallet(` do not match,
/// `new WalletFactory(` does not credit a `Wallet` constructor, and
/// `new Wallet.Provider(` is a different constructor. A balanced, type-only
/// argument list (`new Wallet<Foo>(`, see `skip_type_arguments`) is skipped;
/// anything else between the name and `(` fails closed — a missed relation is
/// honest, a wrong one is not.
pub(crate) fn contains_new_expression_call(body_text: &str, class_name: &str) -> bool {
    if !is_safe_javascript_identifier(class_name) {
        return false;
    }
    let needle = format!("new {class_name}");
    body_text.match_indices(&needle).any(|(idx, _)| {
        // The `new` keyword must not be the tail of a longer identifier.
        let new_starts_clean = idx == 0
            || body_text[..idx]
                .chars()
                .next_back()
                .is_none_or(|ch| !is_javascript_identifier_char(ch));
        // The next non-whitespace character must open the argument list.
        let tail_opens_call = body_text
            .get(idx + needle.len()..)
            .and_then(|rest| skip_type_arguments(rest.trim_start()))
            .and_then(|rest| rest.trim_start().chars().next())
            .is_some_and(|ch| ch == '(');
        new_starts_clean
            && tail_opens_call
            && !line_prefix_looks_like_comment_or_string(body_text, idx)
            && !inside_block_comment(body_text, idx)
    })
}

fn expect_actual_references_identifier(body_text: &str, identifier: &str) -> bool {
    is_safe_javascript_identifier(identifier)
        && expect_actual_slices(body_text).iter().any(|actual| {
            actual.trim_start().starts_with(identifier)
                && actual
                    .trim_start()
                    .get(identifier.len()..)
                    .and_then(|rest| rest.chars().next())
                    .is_none_or(|ch| !is_javascript_identifier_char(ch))
        })
}

fn expect_actual_references_member(
    body_text: &str,
    object_name: &str,
    property_name: &str,
) -> bool {
    if !is_safe_javascript_identifier(object_name) || !is_safe_javascript_identifier(property_name)
    {
        return false;
    }
    // Same punctuated-access family as `contains_member_reference` (#4103):
    // `ns.owner`, `ns?.owner`, `ns!.owner` are the same member read.
    [
        format!("{object_name}.{property_name}"),
        format!("{object_name}?.{property_name}"),
        format!("{object_name}!.{property_name}"),
    ]
    .iter()
    .any(|reference| {
        expect_actual_slices(body_text).iter().any(|actual| {
            actual.trim_start().starts_with(reference.as_str())
                && actual
                    .trim_start()
                    .get(reference.len()..)
                    .and_then(|rest| rest.chars().next())
                    .is_none_or(|ch| !is_javascript_identifier_char(ch))
        })
    })
}

fn expect_actual_slices(body_text: &str) -> Vec<&str> {
    body_text
        .match_indices("expect(")
        .filter_map(|(idx, _)| {
            if line_prefix_looks_like_comment_or_string(body_text, idx)
                || inside_block_comment(body_text, idx)
            {
                return None;
            }
            body_text.get(idx + "expect(".len()..)
        })
        .collect()
}

/// A local declaration of the shadow-checked identifier found by the lexical
/// scope walk in `scan_body_lexical_facts`.
pub(crate) struct BodyDeclaration {
    /// Byte offset of the declared name token, so the walk does not count the
    /// declaration's own binding as a use of the identifier.
    pub(crate) name_start: usize,
    /// Enclosing block scope (index into the walk's scope table); `None` is
    /// the test body's top level, which shadows every use in the body.
    pub(crate) scope: Option<usize>,
}

/// Scope intervals and identifier declarations/uses collected by one lexical
/// walk over a test body (`scan_body_lexical_facts`). Extracted from the
/// #4117 shadow walk so other resolvers reuse the SAME scope table instead
/// of re-deriving brace scoping.
pub(crate) struct BodyLexicalScan {
    /// `(open-brace offset, close-brace offset)` per `{`-scope; `usize::MAX`
    /// while a scope is still open. Entries are kept after closing.
    pub(crate) scopes: Vec<(usize, usize)>,
    pub(crate) declarations: Vec<BodyDeclaration>,
    pub(crate) uses: Vec<usize>,
}

#[cfg(test)]
thread_local! {
    /// Count of full lexical shadow scans (#10925): the absent-name early-out
    /// must leave it untouched.
    pub(crate) static SHADOW_SCAN_RUNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Lexical states for the shadow-check walk.
#[derive(Clone, Copy)]
enum BodyScanState {
    Code,
    LineComment,
    BlockComment,
    SingleQuoted,
    DoubleQuoted,
    Template,
}

/// Whether a local declaration of `identifier` shadows one of its uses in the
/// test body (#4102 shadow guard, scope-aware per the #4117 review): a
/// declaration at the body's top level shadows every use (call or bare
/// identifier reference), while a declaration inside a nested block shadows
/// only the uses inside that same block — a `const owner` buried in a helper
/// branch must not reject an imported-owner call made outside it. The scan
/// is a conservative lexer that skips comments and string/template contents
/// (template interpolations resume code tracking, and a multi-line comment
/// counts as a statement break for the line-start check); regex literals are
/// not modeled. Uses reuse the module's reference predicates: no member
/// access (`x.owner`), no object-literal key. Every declaration kind shadows
/// each use lexically inside its recorded scope regardless of textual order
/// (#4117 review TDZ fix): `function` declarations hoist within their block,
/// `var` hoists to the enclosing function, and `const`/`let` bind their whole
/// block — a same-block use before the declaration sits in the temporal dead
/// zone and can never reach an outer owner. Known conservatism: a nested-block
/// `var` is recorded at its own block rather than the enclosing function, so
/// a same-function use outside that block stays unshadowed (over-credit
/// direction, retained under the cross-block interval rules).
pub(crate) fn local_identifier_declared_in_test_body(body_text: &str, identifier: &str) -> bool {
    // #10925: every shadow shape below (line-start declarator, catch / arrow /
    // function parameter, loop header) needs `identifier`'s exact bytes in the
    // body: the lexer matches `starts_with(identifier)` or a declarator part
    // equal to it, and the masked scans (the mask only keeps original
    // characters or blanks them) search for the identifier text. A body that
    // never spells the name is therefore never shadowing it, so skip the
    // lexer walk and the OXC-backed literal mask. Candidate names that a body
    // never mentions are the bulk of the per-identifier calls.
    if !body_text.contains(identifier) {
        return false;
    }
    // #10925: inside an analysis run, answer from the body's once-built
    // shadow index; the index returns `None` for names outside its exact
    // domain, and those (and any out-of-run call) keep the per-identifier scan.
    if let Some(index) = run_cached_shadow_index(body_text)
        && let Some(shadowed) = index.shadows(body_text, identifier)
    {
        return shadowed;
    }
    local_identifier_declared_in_test_body_scanned(body_text, identifier)
}

/// The full lexical shadow decision, run only for bodies that spell the name.
pub(crate) fn local_identifier_declared_in_test_body_scanned(
    body_text: &str,
    identifier: &str,
) -> bool {
    #[cfg(test)]
    SHADOW_SCAN_RUNS.with(|runs| runs.set(runs.get() + 1));
    let scan = scan_body_lexical_facts(body_text, identifier);
    if scan.uses.iter().any(|use_offset| {
        scan.declarations.iter().any(|declaration| {
            declaration_scope_binds(
                declaration
                    .scope
                    .and_then(|frame| scan.scopes.get(frame).copied()),
                *use_offset,
            )
        })
    }) {
        return true;
    }
    // #7507: the line-start lexical walk above sees only a leading
    // `const|let|var|function <name>` declarator. Catch parameters, arrow /
    // function parameters, `for(-of|-in)` bindings and non-first declarators
    // (`const x = 1, cost = ...`) also rebind the name inside the body, so a
    // call through it reaches the shadow, not the owner. These shapes are
    // rare in real tests; a conservative whole-body binding check (any
    // binding of the name anywhere in the body counts as a shadow) errs
    // toward withholding credit, which is the honest direction.
    body_binds_shadow_identifier(body_text, identifier)
}

/// Conservative whole-body binding check behind
/// `local_identifier_declared_in_test_body` (#7507). Returns `true` when the
/// test body binds `identifier` through a shape the line-start lexical walk
/// does not model: a `catch` parameter, an arrow/function parameter feeding
/// an `=>` body, or a `for(-of|-in)` header binding. (Non-first
/// `const|let|var` declarators are covered by the extended
/// `declaration_line_declares_identifier` in the same walk.) Masked so string
/// literals and comments cannot fabricate a binding; regex literals are not
/// modeled (a miss there stays over-credit, disclosed as a residual).
fn body_binds_shadow_identifier(body_text: &str, identifier: &str) -> bool {
    if !is_safe_javascript_identifier(identifier) {
        return false;
    }
    let masked = ts_body_mask_for_shadow_scan(body_text);
    body_has_catch_binding(&masked, identifier)
        || body_has_arrow_or_function_param_binding(&masked, identifier)
        || body_has_loop_header_binding(&masked, identifier)
}

/// String/comment-masked body for the #7507 shadow scan. Reuses the shared
/// literal/comment masker so `catch (cost)` inside a string never counts.
fn ts_body_mask_for_shadow_scan(body_text: &str) -> String {
    super::classifier::ts_mask_literals_and_comments(body_text)
}

/// `catch (cost)`, `catch ((cost))`, `catch ({ cost })`, `catch ([cost])`:
/// any whole-identifier occurrence of the name between the `catch` parens.
fn body_has_catch_binding(masked: &str, identifier: &str) -> bool {
    let mut from = 0usize;
    while let Some(rel) = masked[from..].find("catch") {
        let at = from + rel;
        let before_ok = masked[..at]
            .chars()
            .next_back()
            .is_none_or(|ch| !is_javascript_identifier_char(ch));
        if !before_ok {
            from = at + "catch".len();
            continue;
        }
        let rest = masked[at + "catch".len()..].trim_start();
        let Some(paren) = rest.strip_prefix('(') else {
            from = at + "catch".len();
            continue;
        };
        let mut depth = 1usize;
        let mut end = None;
        for (offset, c) in paren.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(offset);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(end) = end else {
            from = at + "catch".len();
            continue;
        };
        if super::classifier::ts_references_identifier(&paren[..end], identifier) {
            return true;
        }
        from = at + "catch".len();
    }
    false
}

/// A bare arrow parameter shadows a namespace pick even when a formatter
/// omits the space before the arrow. Both shadow scans use the same token
/// boundaries and exclude type positions such as `(): typeof price => x`.
pub(super) fn bare_arrow_parameters(masked: &str) -> impl Iterator<Item = &str> {
    masked.match_indices("=>").filter_map(|(at, _)| {
        let head = masked[..at].trim_end();
        let before = head.trim_end_matches(is_javascript_identifier_char);
        let name = &head[before.len()..];
        if name.is_empty() || before.ends_with('.') {
            return None;
        }
        let prefix = before.trim_end();
        let word = &prefix[prefix.trim_end_matches(is_javascript_identifier_char).len()..];
        (!prefix.ends_with(':') && !matches!(word, "typeof" | "keyof")).then_some(name)
    })
}

/// Arrow or function parameters that bind the name: `(cost) =>`,
/// `(a, cost) =>`, `cost =>`, `function f(cost)`, `function (cost)`.
/// Only a parameter list directly feeding `=>` (or a `function` keyword
/// parameter list) counts, so a call argument `(cost)` never matches.
fn body_has_arrow_or_function_param_binding(masked: &str, identifier: &str) -> bool {
    if bare_arrow_parameters(masked).any(|name| name == identifier) {
        return true;
    }
    // Parenthesized parameter list directly feeding `=>`.
    {
        let mut from = 0usize;
        while let Some(rel) = masked[from..].find("=>") {
            let at = from + rel;
            let before = masked[..at].trim_end();
            if let Some(open) = before.rfind('(') {
                // The balanced list inside the parens; a return type
                // (`(x): typeof price =>`) may sit between `)` and `=>`.
                let mut depth = 1usize;
                let mut close = None;
                for (offset, c) in before[open + 1..].char_indices() {
                    match c {
                        '(' => depth += 1,
                        ')' => {
                            depth -= 1;
                            if depth == 0 {
                                close = Some(open + 1 + offset);
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(close) = close {
                    let params = &before[open + 1..close];
                    let between = before[close + 1..].trim_start();
                    // The `(` must open a parameter list, not a call: the
                    // token before it is not an identifier, `.`, `)`, or `]`.
                    let paren_before = before[..open].trim_end().chars().next_back();
                    if (between.is_empty() || between.starts_with(':'))
                        && !params.contains(';')
                        && params_bind_identifier(params, identifier)
                        && paren_before.is_none_or(|ch| {
                            !is_javascript_identifier_char(ch)
                                && ch != '.'
                                && ch != ')'
                                && ch != ']'
                        })
                    {
                        return true;
                    }
                }
            }
            from = at + "=>".len();
        }
    }
    // `function` keyword parameter lists: `function f(cost)`,
    // `function (cost)`, `async function (cost)`.
    {
        let mut from = 0usize;
        while let Some(rel) = masked[from..].find("function") {
            let at = from + rel;
            let before_ok = masked[..at]
                .chars()
                .next_back()
                .is_none_or(|ch| !is_javascript_identifier_char(ch));
            if !before_ok {
                from = at + "function".len();
                continue;
            }
            let mut rest = masked[at + "function".len()..].trim_start();
            if let Some(stripped) = rest.strip_prefix('*') {
                rest = stripped.trim_start();
            }
            // Optional function name.
            if let Some(first) = rest.chars().next()
                && (first.is_alphabetic() || first == '_' || first == '$')
            {
                let name_len: usize = rest
                    .char_indices()
                    .take_while(|(_, ch)| is_javascript_identifier_char(*ch))
                    .map(|(i, ch)| i + ch.len_utf8())
                    .last()
                    .unwrap_or(0);
                rest = rest[name_len..].trim_start();
            }
            let Some(paren) = rest.strip_prefix('(') else {
                from = at + "function".len();
                continue;
            };
            let mut depth = 1usize;
            let mut end = None;
            for (offset, c) in paren.char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            end = Some(offset);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if let Some(end) = end
                && params_bind_identifier(&paren[..end], identifier)
            {
                return true;
            }
            from = at + "function".len();
        }
    }
    false
}

/// Whether a masked parameter list BINDS `identifier`. A binding is a plain
/// identifier pattern (optionally optional `a?` or a rest `...name`), or any
/// whole-identifier occurrence inside a destructuring pattern. A mention
/// after a top-level `=` (default value) or `:` (type annotation) is a use,
/// not a binding: `((f = price) => ...)` reads `price` and
/// `((x): typeof price => ...)` names a type; neither rebinds it
/// (PR #7651 review).
pub(super) fn params_bind_identifier(masked_params: &str, identifier: &str) -> bool {
    // The pattern is everything before the element's first top-level `=`
    // (default) or `:` (type annotation); both are depth-aware so braces and
    // brackets inside destructuring patterns never cut the pattern.
    fn pattern_of(masked_element: &str) -> &str {
        let mut depth = 0usize;
        for (offset, c) in masked_element.char_indices() {
            match c {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth = depth.saturating_sub(1),
                '=' | ':' if depth == 0 => return masked_element[..offset].trim_end(),
                _ => {}
            }
        }
        masked_element.trim_end()
    }
    split_top_level_declarators(masked_params)
        .iter()
        .any(|element| {
            let element = element.trim();
            if element.is_empty() {
                return false;
            }
            // A rest parameter binds its pattern: `...cost`.
            let element = element
                .strip_prefix("...")
                .map(str::trim_start)
                .unwrap_or(element);
            let pattern = pattern_of(element).trim_start();
            if pattern.starts_with('{') || pattern.starts_with('[') {
                return super::classifier::ts_references_identifier(pattern, identifier);
            }
            let pattern = pattern.strip_suffix('?').unwrap_or(pattern).trim_end();
            !pattern.is_empty()
                && pattern.chars().all(is_javascript_identifier_char)
                && pattern == identifier
        })
}

/// `for (const cost of ...)`, `for (let cost = ...)`, `for (cost in ...)`,
/// `for await (const cost of ...)`: any whole-identifier occurrence between
/// the `for` parens counts as a binding (conservative: the initializer may
/// also mention the name, which only errs toward withholding credit).
fn body_has_loop_header_binding(masked: &str, identifier: &str) -> bool {
    let mut from = 0usize;
    while let Some(rel) = masked[from..].find("for") {
        let at = from + rel;
        let before_ok = masked[..at]
            .chars()
            .next_back()
            .is_none_or(|ch| !is_javascript_identifier_char(ch));
        let after_ok = masked[at + "for".len()..]
            .chars()
            .next()
            .is_none_or(|ch| !is_javascript_identifier_char(ch));
        if !before_ok || !after_ok {
            from = at + "for".len();
            continue;
        }
        let mut rest = masked[at + "for".len()..].trim_start();
        if rest.starts_with("await") {
            let after_await = &rest["await".len()..];
            if after_await
                .chars()
                .next()
                .is_none_or(|ch| !is_javascript_identifier_char(ch))
            {
                rest = after_await.trim_start();
            } else {
                from = at + "for".len();
                continue;
            }
        }
        let Some(paren) = rest.strip_prefix('(') else {
            from = at + "for".len();
            continue;
        };
        let mut depth = 1usize;
        let mut end = None;
        for (offset, c) in paren.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(offset);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(end) = end else {
            from = at + "for".len();
            continue;
        };
        // Only a declaration position binds: the C-style init clause before
        // the first top-level `;`, or the `for-of`/`for-in` left side. A mere
        // reference in the condition or update (`i < price(2)`) is a use, not
        // a binding, and must not shadow the owner's assertions.
        if header_declares_identifier(&paren[..end], identifier) {
            return true;
        }
        from = at + "for".len();
    }
    false
}

/// Whether a `for(...)` header binds `identifier` in a declaration position:
/// a `let|var|const` declarator in the C-style init clause, or the left side
/// of `for-of`/`for-in`/`for-await`. References in the condition or update
/// clause are uses, never bindings.
pub(super) fn header_declares_identifier(header: &str, identifier: &str) -> bool {
    // Top-level `;` separates the C-style init clause (depth-aware; the
    // header is already literal/comment-masked).
    let mut depth = 0usize;
    let mut init_end = None;
    for (offset, c) in header.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ';' if depth == 0 => {
                init_end = Some(offset);
                break;
            }
            _ => {}
        }
    }
    if let Some(end) = init_end {
        let init = header[..end].trim();
        return ["let ", "var ", "const "]
            .iter()
            .any(|keyword| init.starts_with(keyword))
            && declaration_line_declares_identifier(init, identifier);
    }
    // No `;`: `for-of`/`for-in` — only a declared left side binds.
    let left = split_for_of_left(header);
    let left = left.trim();
    ["let ", "var ", "const "]
        .iter()
        .any(|keyword| left.starts_with(keyword))
        && declaration_line_declares_identifier(left, identifier)
}

/// The `for-of`/`for-in` left side: header text before the top-level `of`
/// or `in` keyword. Whole-identifier matching so `info` does not split on
/// its inner `in`; slicing only at char boundaries.
fn split_for_of_left(header: &str) -> &str {
    fn is_ident_char(c: char) -> bool {
        crate::analysis::is_name_letter(c) || c == '_' || c == '$'
    }
    let mut depth = 0usize;
    for (offset, c) in header.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth != 0 {
            continue;
        }
        for keyword in ["of", "in"] {
            if header[offset..].starts_with(keyword) {
                let before_ok = offset == 0
                    || !is_ident_char(header[..offset].chars().next_back().unwrap_or(' '));
                let after_ok = header[offset + keyword.len()..]
                    .chars()
                    .next()
                    .is_none_or(|next| !is_ident_char(next));
                if before_ok && after_ok {
                    return header[..offset].trim_end();
                }
            }
        }
    }
    header
}

/// The visibility decision for one declaration's scope against one use
/// offset, per the #4117 walk semantics: a top-level declaration (`None`)
/// binds every use in the body; a declaration inside a nested block binds a
/// use exactly when the use is lexically inside the declaration's own scope
/// interval — same-block position is irrelevant (`function` hoists; `var`
/// hoists to the enclosing function; `const`/`let` bind block-wide, so a
/// pre-declaration same-block use sits in the temporal dead zone and can
/// never reach an outer binding), while a use outside the recorded block
/// still reaches the outer binding. Shared by the shadow walk and the
/// observed-local resolver so the scope rules cannot drift between them
/// (#4213 review thread PRRT_kwDOSiSx0c6mUkkO).
pub(crate) fn declaration_scope_binds(
    declaration_scope: Option<(usize, usize)>,
    use_offset: usize,
) -> bool {
    match declaration_scope {
        None => true,
        Some((start, end)) => start <= use_offset && use_offset < end,
    }
}

/// The innermost brace scope recorded by the lexical walk that contains
/// `offset`, if any. Scopes are properly nested or disjoint, so the
/// innermost enclosing scope is the one with the greatest start.
pub(crate) fn innermost_scope_containing(
    scopes: &[(usize, usize)],
    offset: usize,
) -> Option<(usize, usize)> {
    scopes
        .iter()
        .copied()
        .filter(|(start, end)| *start <= offset && offset < *end)
        .max_by_key(|(start, _)| *start)
}

/// One conservative-lexer walk over a test body collecting the scope table,
/// every local declaration of `identifier`, and every use of it. See
/// `local_identifier_declared_in_test_body` for the full lexical contract.
pub(crate) fn scan_body_lexical_facts(body_text: &str, identifier: &str) -> BodyLexicalScan {
    let mut uses: Vec<usize> = Vec::new();
    let mut declarations: Vec<BodyDeclaration> = Vec::new();
    let scopes = walk_body_lexical(body_text, |event| match event {
        BodyWalkEvent::DeclarationLine {
            line,
            line_start,
            scope,
        } => {
            for (name, offset) in declaration_line_declarators(line) {
                if name == identifier {
                    declarations.push(BodyDeclaration {
                        name_start: line_start + offset,
                        scope,
                    });
                }
            }
        }
        BodyWalkEvent::CodePosition { idx } => {
            // A use of the identifier: a call or bare reference with the
            // module's reference boundaries — never a member access
            // (`x.owner`), object-literal key, or the declared name token
            // itself. Comment/string occurrences cannot reach this event
            // (the state machine skips them). A spread operand (`...owner`)
            // is a reference, not a member access.
            if body_text[idx..].starts_with(identifier)
                && has_call_boundary(body_text, idx)
                && body_text[idx + identifier.len()..]
                    .chars()
                    .next()
                    .is_none_or(|ch| !is_javascript_identifier_char(ch))
                && !is_object_literal_key(body_text, idx, idx + identifier.len())
                && declarations
                    .last()
                    .is_none_or(|declaration| declaration.name_start != idx)
            {
                uses.push(idx);
            }
        }
    });
    BodyLexicalScan {
        scopes,
        declarations,
        uses,
    }
}

/// An identifier-independent event from [`walk_body_lexical`].
pub(super) enum BodyWalkEvent<'a> {
    /// A `const|let|var|function` declaration at a statement position: the
    /// start of the body or the first token after a `{`, `}` or `;` (or a
    /// line start, or a multi-line comment). `line` runs from the keyword to
    /// the end of its physical line, continued over following lines while the
    /// line ends in a top-level comma, so it may span several statements
    /// (`const a = 1; const f = 2;`); a consumer reads each declarator up to
    /// the first top-level `;`.
    DeclarationLine {
        line: &'a str,
        /// Byte offset of `line` within the walked body.
        line_start: usize,
        scope: Option<usize>,
    },
    /// A byte offset the walk visited in plain code (not a comment, string
    /// or template text, and not a brace).
    CodePosition { idx: usize },
}

/// The conservative lexer shared by the per-identifier scan and the
/// per-body shadow index (#10925): one definition of comments, strings,
/// templates, brace scopes and statement-position declarations (after `{`, `}`
/// or `;`, not only at a line start), with the identifier
/// left to the visitor. `DeclarationLine` fires before `CodePosition` for the
/// same offset. Returns the scope table (see [`BodyLexicalScan::scopes`]).
pub(super) fn walk_body_lexical<'a>(
    body_text: &'a str,
    mut visit: impl FnMut(BodyWalkEvent<'a>),
) -> Vec<(usize, usize)> {
    // Scope table: (open-brace offset, close-brace offset; `usize::MAX` while
    // the scope is still open). Entries are kept after closing so a nested
    // declaration can be tested for enclosing a specific use.
    let mut scopes: Vec<(usize, usize)> = Vec::new();
    let mut open_scopes: Vec<usize> = Vec::new();
    let mut state = BodyScanState::Code;
    // Depths whose closing `}` returns the walk from a template
    // interpolation (which opened a pseudo-scope) to its template literal.
    let mut interpolation_returns: Vec<usize> = Vec::new();
    let mut at_declaration_start = true;
    let mut escaped = false;
    let mut pending_dollar = false;
    let mut block_comment_has_newline = false;
    let mut comment_opened_at_statement_start = false;
    let mut skip_comment_close_slash = false;
    for (idx, ch) in body_text.char_indices() {
        if skip_comment_close_slash {
            // The `/` of a closing `*/` is part of the comment, not code.
            skip_comment_close_slash = false;
            continue;
        }
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '\n' {
            match state {
                BodyScanState::LineComment => {
                    // The newline ends the comment and starts a statement
                    // line (ASI), exactly as in plain code.
                    state = BodyScanState::Code;
                    at_declaration_start = true;
                }
                BodyScanState::SingleQuoted | BodyScanState::DoubleQuoted => {
                    // Unterminated string: recover instead of mis-scoping the
                    // remainder of the body.
                    state = BodyScanState::Code;
                    at_declaration_start = true;
                }
                BodyScanState::BlockComment => block_comment_has_newline = true,
                BodyScanState::Template => pending_dollar = false,
                BodyScanState::Code => at_declaration_start = true,
            }
            continue;
        }
        match state {
            BodyScanState::Code => match ch {
                c if c.is_whitespace() => {}
                '/' if body_text[idx + 1..].starts_with('/') => state = BodyScanState::LineComment,
                '/' if body_text[idx + 1..].starts_with('*') => {
                    state = BodyScanState::BlockComment;
                    comment_opened_at_statement_start = at_declaration_start;
                    block_comment_has_newline = false;
                }
                '\'' => state = BodyScanState::SingleQuoted,
                '"' => state = BodyScanState::DoubleQuoted,
                '`' => state = BodyScanState::Template,
                '{' => {
                    scopes.push((idx, usize::MAX));
                    open_scopes.push(scopes.len() - 1);
                    // A `{` opens a statement position: a declaration that
                    // follows on the SAME line (`test('x', () => { function f()
                    // {...} ...`) binds exactly like one on its own line.
                    at_declaration_start = true;
                }
                '}' => {
                    if interpolation_returns.last() == Some(&open_scopes.len()) {
                        // `}` closing a `${ ... }` interpolation.
                        open_scopes.pop();
                        interpolation_returns.pop();
                        state = BodyScanState::Template;
                    } else if let Some(frame) = open_scopes.pop() {
                        scopes[frame].1 = idx;
                    }
                    // A `}` ends a statement/block, so a same-line declaration
                    // after it is a statement start too.
                    at_declaration_start = true;
                }
                ';' => {
                    visit(BodyWalkEvent::CodePosition { idx });
                    at_declaration_start = true;
                }
                _ => {
                    if at_declaration_start
                        && ["const ", "let ", "var ", "function "]
                            .into_iter()
                            .any(|keyword| body_text[idx..].starts_with(keyword))
                    {
                        let line_end = declaration_extent_end(body_text, idx);
                        visit(BodyWalkEvent::DeclarationLine {
                            line: &body_text[idx..line_end],
                            line_start: idx,
                            scope: open_scopes.last().copied(),
                        });
                    }
                    visit(BodyWalkEvent::CodePosition { idx });
                    at_declaration_start = false;
                }
            },
            BodyScanState::LineComment => {}
            BodyScanState::BlockComment => {
                if ch == '*' && body_text[idx + 1..].starts_with('/') {
                    // Preserve a preceding statement boundary and recognize
                    // a declaration following a multiline comment (ASI).
                    state = BodyScanState::Code;
                    skip_comment_close_slash = true;
                    // A same-line comment is transparent: it keeps the
                    // statement position it opened at (`; /* n */ const f`).
                    at_declaration_start =
                        block_comment_has_newline || comment_opened_at_statement_start;
                }
            }
            BodyScanState::SingleQuoted => {
                if ch == '\'' {
                    state = BodyScanState::Code;
                    at_declaration_start = false;
                }
            }
            BodyScanState::DoubleQuoted => {
                if ch == '"' {
                    state = BodyScanState::Code;
                    at_declaration_start = false;
                }
            }
            BodyScanState::Template => {
                if ch == '`' {
                    state = BodyScanState::Code;
                    at_declaration_start = false;
                    pending_dollar = false;
                } else if ch == '$' {
                    pending_dollar = true;
                } else if ch == '{' && pending_dollar {
                    interpolation_returns.push(open_scopes.len() + 1);
                    scopes.push((idx, usize::MAX));
                    open_scopes.push(scopes.len() - 1);
                    state = BodyScanState::Code;
                    pending_dollar = false;
                } else {
                    pending_dollar = false;
                }
            }
        }
    }
    scopes
}

/// End of the declaration starting at `idx`: its line, continued over the
/// following lines while the (masked) line ends in a top-level comma, because
/// `const unused = 0,\n  total = () => 30;` declares `total` on a later line.
fn declaration_extent_end(body_text: &str, idx: usize) -> usize {
    let mut end = body_text[idx..]
        .find('\n')
        .map_or(body_text.len(), |relative| idx + relative);
    while end < body_text.len() {
        let masked = super::classifier::ts_mask_literals_and_comments(&body_text[idx..end]);
        if !masked.trim_end().ends_with(',') {
            break;
        }
        // The cut sits on the newline; the next line ends at its own newline.
        end = body_text[end + 1..]
            .find('\n')
            .map_or(body_text.len(), |relative| end + 1 + relative);
    }
    end
}

fn declaration_line_declares_identifier(line: &str, identifier: &str) -> bool {
    declaration_line_declarators(line)
        .iter()
        .any(|(name, _)| *name == identifier)
}

/// Initializer text for one plain `local` on a declaration line, bounded to
/// that declarator. For `function local`, the declaration itself through its
/// closing `}`, or the rest of the line when the body continues below.
pub(super) fn declaration_line_local_initializer<'a>(
    line: &'a str,
    local: &str,
) -> Option<&'a str> {
    if let Some(rest) = line.strip_prefix("function ") {
        let rest = rest.trim_start().strip_prefix(local)?.trim_start();
        if !rest.starts_with('(') {
            return None;
        }
        let end = line
            .find('{')
            .and_then(|open| matching_close_brace(line, open))
            .map_or(line.len(), |close| close + 1);
        return line.get(..end);
    }
    let after = ["const ", "let ", "var "]
        .into_iter()
        .find_map(|keyword| line.strip_prefix(keyword))?;
    let after = &after[..top_level_semicolon(after)];
    for declarator in split_top_level_declarators(after) {
        if declarator_plain_name(declarator)? != local {
            continue;
        }
        return initializer_from_plain_declarator(declarator);
    }
    None
}

fn declarator_plain_name(declarator: &str) -> Option<&str> {
    let masked = super::tests_extract::byte_preserving_code_mask(declarator)?;
    let is_separator = |ch: char| {
        ch == ':' || ch == '=' || ch == '(' || ch == '<' || ch == ';' || ch.is_whitespace()
    };
    let name_start = masked.find(|ch: char| !is_separator(ch))?;
    let name_len = masked[name_start..]
        .find(is_separator)
        .unwrap_or(masked.len() - name_start);
    declarator.get(name_start..name_start + name_len)
}

fn initializer_from_plain_declarator(declarator: &str) -> Option<&str> {
    let name = declarator_plain_name(declarator)?;
    let after_name = declarator[name.len()..].trim_start();
    if let Some(annotated) = after_name.strip_prefix(':') {
        return initializer_after_type_annotation(annotated);
    }
    let rest = after_name.strip_prefix('=')?.trim_start();
    (!rest.starts_with('=')).then_some(rest)
}

fn initializer_after_type_annotation(annotated: &str) -> Option<&str> {
    let bytes = annotated.as_bytes();
    bytes.iter().enumerate().find_map(|(index, byte)| {
        let previous = index.checked_sub(1).map(|at| bytes[at]);
        let next = bytes.get(index + 1).copied();
        (*byte == b'='
            && !matches!(next, Some(b'>' | b'='))
            && !matches!(previous, Some(b'=' | b'!' | b'<' | b'>')))
        .then(|| annotated[index + 1..].trim_start())
    })
}

fn matching_close_brace(text: &str, open: usize) -> Option<usize> {
    let masked = super::tests_extract::byte_preserving_code_mask(text)?;
    let mut depth = 0usize;
    for (offset, ch) in masked[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// Every name a declaration declares through a PLAIN declarator, with the byte
/// offset of the declarator's name within `line`.
/// `declaration_line_declares_identifier` is membership in this list, and the
/// per-body shadow index (#10925) reads it once per line instead of once per
/// candidate identifier. The offset keeps a declarator's own name from
/// counting as a use of itself, including a non-first declarator.
pub(super) fn declaration_line_declarators(line: &str) -> Vec<(&str, usize)> {
    // #7507: every PLAIN declarator of the list counts, not just the first:
    // `const x = 1, cost = (a) => 140` rebinds `cost` exactly like a
    // single-declarator `const cost = ...`. Destructuring patterns
    // (`const { cost } = ...`, `let [cost] = ...`) are deliberately NOT
    // plain declarations: their shadow depends on the source module, which
    // `owner_name_destructured_from_unrelated_source` /
    // `owner_name_destructured_from_owner_source` (and, for rename locals,
    // `local_destructured_in_test_body`) already decide. Treating them here
    // would collapse an owner-module-anchored destructure into a shadow.
    ["const ", "let ", "var ", "function "]
        .into_iter()
        .filter_map(|keyword| line.strip_prefix(keyword).map(|after| (keyword, after)))
        .flat_map(|(keyword, after)| {
            // A pattern-led declaration (`{ cost } = ...`, `[cost] = ...`)
            // belongs to the source-aware destructure checks, not here.
            if after.trim_start().starts_with(['{', '[']) {
                return Vec::new();
            }
            // A declaration ends at its first top-level semicolon: a comma in
            // the next statement on the same line declares nothing here.
            let after = &after[..top_level_semicolon(after)];
            // Comments are blanked so a `// note` between continued declarators
            // is never read as a name; the masking keeps byte offsets.
            let Some(masked) = super::tests_extract::byte_preserving_code_mask(after) else {
                return Vec::new();
            };
            split_top_level_declarators(after)
                .into_iter()
                .filter_map(|declarator| {
                    // `declarator` is a subslice of `after`.
                    let start = declarator.as_ptr() as usize - after.as_ptr() as usize;
                    let code = masked.get(start..start + declarator.len())?;
                    // A declarator whose own pattern opens a destructuring
                    // (`x = 1, { cost } = h`) is source-aware too; only a
                    // plain leading identifier counts here. Cut at `(` as
                    // well so a `function price(a) {` declarator is not
                    // mistaken for a destructuring because of its body brace.
                    let pattern = code.split(['=', ':', '(']).next().unwrap_or("").trim();
                    if pattern.starts_with(['{', '[']) {
                        return None;
                    }
                    // `<` ends the name too: a generic `function clamp<T>(..)`
                    // declares `clamp`, not `clamp<T` (#18870).
                    let is_separator = |ch: char| {
                        ch == ':'
                            || ch == '='
                            || ch == '('
                            || ch == '<'
                            || ch == ';'
                            || ch.is_whitespace()
                    };
                    let name_start = code.find(|ch: char| !is_separator(ch))?;
                    let name_len = code[name_start..]
                        .find(is_separator)
                        .unwrap_or(code.len() - name_start);
                    let name = declarator.get(name_start..name_start + name_len)?;
                    Some((name, keyword.len() + start + name_start))
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Byte offset of the first top-level `;` in `after`, or its length.
fn top_level_semicolon(after: &str) -> usize {
    // Byte-preserving, so a multibyte character in a string or comment keeps
    // the returned offset valid for `after`.
    let Some(masked) = super::tests_extract::byte_preserving_code_mask(after) else {
        return after.len();
    };
    let mut depth = 0usize;
    for (offset, ch) in masked.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ';' if depth == 0 => return offset,
            _ => {}
        }
    }
    after.len()
}

/// Split a `const|let|var` declaration remainder (`x = 1, cost = f, ...`)
/// on top-level commas, so commas inside `()`, `[]`, `{}`, strings,
/// templates and regexes never split a declarator.
fn split_top_level_declarators(after: &str) -> Vec<&str> {
    // Byte-preserving, so offsets taken from the mask are valid slice
    // boundaries of `after` even with multibyte characters in literals.
    let Some(masked) = super::tests_extract::byte_preserving_code_mask(after) else {
        return vec![after.trim()];
    };
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    let mut end = after.len();
    for (offset, c) in masked.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(after[start..offset].trim());
                start = offset + 1;
            }
            // The declaration statement ends at a top-level `;`; a later
            // comma expression (`; void 0, f(100)`) is not another declarator.
            ';' if depth == 0 => {
                end = offset;
                break;
            }
            _ => {}
        }
    }
    parts.push(after[start..end].trim());
    parts.into_iter().filter(|part| !part.is_empty()).collect()
}

pub(crate) fn has_member_call_boundary(body_text: &str, idx: usize) -> bool {
    body_text[..idx]
        .chars()
        .next_back()
        .is_none_or(|ch| !is_javascript_identifier_char(ch) && ch != '.')
}

pub(crate) fn line_prefix_looks_like_comment_or_string(body_text: &str, idx: usize) -> bool {
    let line_start = body_text[..idx].rfind('\n').map_or(0, |offset| offset + 1);
    let prefix = &body_text[line_start..idx];
    prefix.trim_start().starts_with("//") || has_unclosed_quote_or_template(prefix)
}

pub(crate) fn is_javascript_identifier_char(ch: char) -> bool {
    ch == '_' || ch == '$' || crate::analysis::is_name_letter(ch)
}

fn same_file_proximity_related(test: &TypeScriptTest, owner: &TypeScriptOwner) -> bool {
    let Some(owner_stem) = owner.file.file_stem().and_then(|stem| stem.to_str()) else {
        return false;
    };
    let Some(test_stem) = test.file.file_stem().and_then(|stem| stem.to_str()) else {
        return false;
    };
    let owner_key = normalize_typescript_test_stem(owner_stem);
    let test_key = normalize_typescript_test_stem(test_stem);
    !owner_key.is_empty() && owner_key == test_key
}

fn normalize_typescript_test_stem(stem: &str) -> String {
    let mut value = stem.to_string();
    for suffix in [".test", ".spec", "_test", "-test"] {
        if let Some(stripped) = value.strip_suffix(suffix) {
            value = stripped.to_string();
            break;
        }
    }
    for prefix in ["test.", "test_", "test-"] {
        if let Some(stripped) = value.strip_prefix(prefix) {
            value = stripped.to_string();
            break;
        }
    }
    normalize_similarity_key(&value)
}

fn describe_name_similar_to_owner(test: &TypeScriptTest, owner: &TypeScriptOwner) -> bool {
    test.describe_names.iter().any(|name| {
        let describe_key = normalize_similarity_key(name);
        owner_similarity_keys(owner)
            .into_iter()
            .any(|key| similarity_key_contains(&describe_key, &key))
    })
}

fn test_name_similar_to_owner(test: &TypeScriptTest, owner: &TypeScriptOwner) -> bool {
    let test_key = normalize_similarity_key(&test.local_name);
    owner_similarity_keys(owner)
        .into_iter()
        .any(|key| similarity_key_contains(&test_key, &key))
}

fn owner_similarity_keys(owner: &TypeScriptOwner) -> Vec<String> {
    let mut keys = Vec::new();
    push_unique_similarity_key(&mut keys, normalize_similarity_key(&owner.name));
    keys
}

fn push_unique_similarity_key(keys: &mut Vec<String>, key: String) {
    if !key.is_empty() && !keys.iter().any(|existing| existing == &key) {
        keys.push(key);
    }
}

fn normalize_similarity_key(input: &str) -> String {
    let mut out = String::new();
    let mut last_was_separator = true;
    let mut previous_was_lower_or_digit = false;
    for ch in input.chars() {
        if crate::analysis::is_name_letter(ch) {
            if ch.is_uppercase()
                && !out.is_empty()
                && !last_was_separator
                && previous_was_lower_or_digit
            {
                out.push('_');
            }
            out.extend(ch.to_lowercase());
            last_was_separator = false;
            previous_was_lower_or_digit = ch.is_lowercase() || ch.is_ascii_digit();
        } else if !out.is_empty() && !last_was_separator {
            out.push('_');
            last_was_separator = true;
            previous_was_lower_or_digit = false;
        } else {
            previous_was_lower_or_digit = false;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    out
}

fn similarity_key_contains(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    haystack == needle
        || haystack
            .strip_prefix(needle)
            .is_some_and(|suffix| suffix.starts_with('_'))
        || haystack
            .strip_suffix(needle)
            .is_some_and(|prefix| prefix.ends_with('_'))
        || haystack.contains(&format!("_{needle}_"))
}

#[cfg(test)]
mod spread_call_boundary_tests;

#[cfg(test)]
mod same_line_shadow_tests;

#[cfg(test)]
mod constructed_receiver_tests;

#[cfg(test)]
mod module_extension_tests;

#[cfg(test)]
mod nested_config_withhold_tests;

#[cfg(test)]
mod spy_binding_unicode_tests;

#[cfg(test)]
mod adjacency_view_tests;

#[cfg(test)]
mod tested_callers_tests;
