//! Manifest authority for importing a workspace member's own crate.
//!
//! The same-name import gate treats `use <crate>::owner;` as binding the
//! changed owner only when `<crate>` is one of the workspace's own crate
//! names. `RustIndex.package_names` holds the root manifest's names alone, so
//! in a virtual workspace a test in `orders` that writes `use pricing::score;`
//! read as a foreign import and its exact pin on `score` was refused.
//!
//! This authority answers, for one test file and one owner file, which crate
//! identifiers name the owner's library crate from the test's crate, read
//! from the manifests themselves (RIPR-SPEC-0197):
//!
//! - the owner must compose under its package's library root, the default
//!   `src/lib.rs` (an explicit `[lib] path` naming exactly that file is
//!   still the default root, #7097) with `autolib` on, because another
//!   crate can only import a library;
//! - a test in the same package names it by its library identifier (`[lib]
//!   name`, else the package name with hyphens as underscores);
//! - a test in another package names it by the key of a `[dependencies]` or
//!   `[dev-dependencies]` entry (including `[target.*]` tables) whose `path`
//!   resolves to the owner's package directory, directly or through
//!   `[workspace.dependencies]` for `workspace = true`. A `package =` rename
//!   must name the owner's package, and the import name is then the key;
//!   without it the key must be the package name and the import name is the
//!   library identifier.
//!
//! Anything unread, unparsable or unexpected answers nothing, so the gate
//! keeps treating the import as foreign: `package.workspace`, a manifest
//! between either file and the root with a `[patch]` for the name or any
//! `[replace]`, or a `.cargo/config` that mentions the name or sets `paths`,
//! `[patch]`, `[source]` or `include`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use super::drop_in::{config_mentions, normalized, patches};

/// Dependency tables whose crates a test target can import. Build
/// dependencies reach only the build script.
const TEST_DEPENDENCY_TABLES: &[&str] = &["dependencies", "dev-dependencies", "dev_dependencies"];
/// Dependency tables whose crates a library target can import. A
/// `[dev-dependencies]` entry is visible to tests, examples and benches only,
/// and `[build-dependencies]` to the build script only (#11401).
const LIBRARY_DEPENDENCY_TABLES: &[&str] = &["dependencies"];

/// What a package's manifests say about first path segments (#16078).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ForeignDependencies {
    /// Import names bound to a registry or git dependency a test target
    /// sees, with nothing that may redirect them to a workspace file.
    pub(crate) foreign: BTreeSet<String>,
    /// Every dependency key of any table, plus the package's own name and
    /// library name: a sysroot crate name among these is not the sysroot's.
    pub(crate) declared: BTreeSet<String>,
    /// The package's targets read a leading `::` as the extern prelude
    /// (edition 2018 or later, own or inherited from the workspace, with no
    /// target overriding it). Edition 2015 reads it from the crate root.
    pub(crate) extern_prelude_paths: bool,
}

/// Where a package's library root and its module files sit when that is not
/// the default `src/lib.rs` with modules under `src/`: a manifest `[lib] path`
/// (#14495), or a target path that resolves through a symlink (#15909). All
/// paths are relative to the analysis root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CustomLibRoot {
    /// The package directory, which other targets' paths are relative to.
    pub(crate) package: PathBuf,
    /// The library's crate root file, where it physically sits.
    pub(crate) crate_root: PathBuf,
    /// The directory the root's out-of-line `mod` declarations load from,
    /// where it physically sits. rustc reads modules beside the target path
    /// as Cargo names it, without resolving links, so this is the resolved
    /// directory of that path, not the directory of `crate_root`: with
    /// `src/lib.rs -> ../real/lib.rs` the root is `real/lib.rs` while its
    /// modules still load from `src/`.
    pub(crate) module_dir: PathBuf,
    /// The target path as Cargo names it, before any link is resolved: the
    /// path manifests and import names know the library by.
    pub(crate) declared_root: PathBuf,
}

/// Import names per (test file directory, owner crate root).
type ImportNames = BTreeMap<(PathBuf, PathBuf), Vec<String>>;
/// Foreign-export answers per (owner crate root, item name).
type ForeignExports = BTreeMap<(PathBuf, String), bool>;
/// Name-independent library-export summaries per owner crate root.
type LibraryExportSummaries = BTreeMap<PathBuf, Arc<LibraryExportSummary>>;
/// Selected library root and its witnessed literal macro-export lines.
type LibraryMacroExports = (PathBuf, BTreeMap<String, usize>);
/// Negative-only export witnesses per (consumer directory, imported crate).
type ImportedMacroExports = BTreeMap<(PathBuf, String), Option<Arc<LibraryMacroExports>>>;

/// Everything `library_may_export_other` reads from an owner's library that
/// does not depend on the item name asked about (#15329). Computed once per
/// owner crate root so each further name costs only a scan of the retained
/// text, not a re-mask and re-extraction of every library file.
#[derive(Debug, Default)]
pub(crate) struct LibraryExportSummary {
    /// A name-independent fail-closed condition fired (no source directory,
    /// unresolved `include!`, a file without a crate root, or a library file
    /// that uses `include!`). The remaining fields are then empty.
    pub(crate) always_exports: bool,
    /// Comment- and string-masked source of every library file.
    pub(crate) masked_files: Vec<String>,
    /// Module names the library declares and no import also binds.
    pub(crate) modules: BTreeSet<String>,
    /// The `use ..;` text of every plain `pub use` in the owner's files.
    pub(crate) public_uses: Vec<String>,
    /// The leading identifier run after every `const`/`static` (and `mut`)
    /// in `masked_files`, built on the first per-name check so later names
    /// read a set instead of rescanning every file (#11613).
    pub(crate) value_names: OnceLock<BTreeSet<String>>,
}

mod own_harness;
mod test_profile;
pub(crate) use test_profile::TestProfileOption;

/// Per-analysis cache of member-crate import names, keyed by the test file's
/// directory and the owner's crate root. Clones share the cache.
#[derive(Clone, Debug, Default)]
pub(crate) struct MemberCrates {
    root: Option<PathBuf>,
    names: Arc<Mutex<ImportNames>>,
    doctest_names: Arc<Mutex<ImportNames>>,
    /// Per (caller file directory, owner crate root): the name a library
    /// caller spells the owner's crate with (#11401).
    library_names: Arc<Mutex<ImportNames>>,
    /// Per (crate root, item name): whether the library may export a
    /// foreign item of that name, computed by the classifier.
    foreign_exports: Arc<Mutex<ForeignExports>>,
    /// Per crate root: the name-independent part of the same question, so the
    /// per-name memo above only ever scans retained text (#15329). A second
    /// map beside `foreign_exports` because the summary is keyed by owner
    /// alone and shared by every name.
    library_exports: Arc<Mutex<LibraryExportSummaries>>,
    /// All possible library target roots in the selected manifest epoch.
    /// Missing inventory authority never establishes binary-only ownership.
    library_roots: Arc<OnceLock<Option<BTreeSet<PathBuf>>>>,
    /// Kept for this analysis only. A missing entry or macro is not an
    /// absence certificate and must never clear a broader ambiguity.
    imported_macro_exports: Arc<Mutex<ImportedMacroExports>>,
    /// Per root-relative file: [`Self::is_declared_test_only_entry`], so the
    /// related tests of one declared file read its manifest once per analysis.
    declared_test_only_entries: Arc<Mutex<BTreeMap<PathBuf, bool>>>,
    /// Per root-relative file: [`Self::is_declared_target_entry`]. The
    /// library export summary asks it for every indexed file of every owner
    /// crate root, so without the memo each question re-reads a manifest.
    declared_target_entries: Arc<Mutex<BTreeMap<PathBuf, bool>>>,
    /// Per root-relative crate root: [`Self::brings_own_harness`] (#23344).
    own_harness_roots: Arc<Mutex<BTreeMap<PathBuf, bool>>>,
    /// Per root-relative crate root: [`Self::is_custom_lib_path_root`],
    /// asked once per indexed file like the entry above.
    custom_lib_path_roots: Arc<Mutex<BTreeMap<PathBuf, bool>>>,
    /// Per source directory: the custom `[lib] path` root of its nearest
    /// package, read once per analysis (#14495).
    custom_lib_roots: Arc<Mutex<BTreeMap<PathBuf, Option<CustomLibRoot>>>>,
    /// Per source directory: the crate names its nearest package binds to a
    /// registry or git dependency (#16078).
    foreign_dependencies: Arc<Mutex<BTreeMap<PathBuf, Arc<ForeignDependencies>>>>,
    /// Whether a plain `cargo test` at the root builds for the host, read
    /// once per analysis (#17399).
    native_host_test_build: Arc<OnceLock<bool>>,
    /// Per source directory: [`Self::features_possibly_enabled`] of its
    /// nearest package, read once per analysis (#17464).
    possible_features: Arc<Mutex<BTreeMap<PathBuf, Option<BTreeSet<String>>>>>,
    /// Per source directory: [`Self::test_profile_keeps`] (#21481).
    test_profiles: Arc<Mutex<BTreeMap<PathBuf, test_profile::TestProfile>>>,
    /// Every package or workspace manifest in the analyzed tree, by
    /// root-relative directory, read once per analysis (#17464).
    tree_manifests: Arc<OnceLock<Option<Arc<TreeManifests>>>>,
    /// Per source directory: the directory of its nearest package manifest,
    /// read once per analysis (#21601).
    package_directories: Arc<Mutex<BTreeMap<PathBuf, Option<PathBuf>>>>,
}

/// Parsed manifests by root-relative directory.
type TreeManifests = Vec<(PathBuf, toml::Table)>;

impl MemberCrates {
    pub(crate) fn new(root: &Path) -> Self {
        Self {
            root: Some(root.to_path_buf()),
            names: Arc::default(),
            doctest_names: Arc::default(),
            library_names: Arc::default(),
            foreign_exports: Arc::default(),
            library_exports: Arc::default(),
            library_roots: Arc::default(),
            imported_macro_exports: Arc::default(),
            declared_test_only_entries: Arc::default(),
            declared_target_entries: Arc::default(),
            own_harness_roots: Arc::default(),
            custom_lib_path_roots: Arc::default(),
            custom_lib_roots: Arc::default(),
            foreign_dependencies: Arc::default(),
            native_host_test_build: Arc::default(),
            possible_features: Arc::default(),
            test_profiles: Arc::default(),
            tree_manifests: Arc::default(),
            package_directories: Arc::default(),
        }
    }

    /// The crate names the package holding `file` binds to a dependency
    /// that is certainly not a workspace file: a registry or git entry in
    /// any dependency table, read through `workspace = true` (#16078). A
    /// path so named reaches no indexed function.
    ///
    /// Fail open: a name only `[build-dependencies]` declares, a name some
    /// entry also binds to a `path` dependency or that is the package's own
    /// library, a name (or its `package =` target) a `[patch]`, `[replace]`
    /// or Cargo configuration between the file and the root mentions, an
    /// entry that does not parse and a package without readable manifests
    /// all contribute nothing.
    pub(crate) fn foreign_dependency_names(&self, file: &Path) -> Arc<ForeignDependencies> {
        let Some(root) = &self.root else {
            return Arc::default();
        };
        let root = lexical(root);
        let file = lexical(&root.join(file));
        let Some(directory) = file.parent() else {
            return Arc::default();
        };
        let cached = self
            .foreign_dependencies
            .lock()
            .ok()
            .and_then(|names| names.get(directory).cloned());
        if let Some(names) = cached {
            return names;
        }
        let names = Arc::new(foreign_dependency_names_in(&root, directory).unwrap_or_default());
        if let Ok(mut cache) = self.foreign_dependencies.lock() {
            cache.insert(directory.to_path_buf(), names.clone());
        }
        names
    }

    /// Whether manifest authority is available: synthetic indexes built
    /// without a workspace root have none, so crate-identity checks that
    /// need it fall back to the index's package names (#7097).
    pub(crate) fn has_manifest_root(&self) -> bool {
        self.root.is_some()
    }

    /// `compute`'s answer for (`owner_root`, `name`), computed once per
    /// analysis.
    pub(crate) fn may_export_foreign(
        &self,
        owner_root: &Path,
        name: &str,
        compute: impl FnOnce() -> bool,
    ) -> bool {
        let key = (owner_root.to_path_buf(), name.to_string());
        if let Some(known) = self
            .foreign_exports
            .lock()
            .ok()
            .and_then(|known| known.get(&key).copied())
        {
            return known;
        }
        let answer = compute();
        if let Ok(mut known) = self.foreign_exports.lock() {
            known.insert(key, answer);
        }
        answer
    }

    /// `compute`'s summary for `owner_root`, computed once per analysis.
    pub(crate) fn library_export_summary(
        &self,
        owner_root: &Path,
        compute: impl FnOnce() -> LibraryExportSummary,
    ) -> Arc<LibraryExportSummary> {
        if let Some(known) = self
            .library_exports
            .lock()
            .ok()
            .and_then(|known| known.get(owner_root).cloned())
        {
            return known;
        }
        let summary = Arc::new(compute());
        if let Ok(mut known) = self.library_exports.lock() {
            known.insert(owner_root.to_path_buf(), Arc::clone(&summary));
        }
        summary
    }

    /// The crate identifiers through which `test_file`'s crate imports the
    /// library whose crate root is `owner_root`, the root module file the
    /// owner composes under. Both paths are root-relative, as index paths
    /// are; an absolute path is used as is.
    pub(crate) fn import_names(&self, test_file: &Path, owner_root: &Path) -> Vec<String> {
        self.test_import_names(test_file, owner_root, false)
    }

    /// Whether the crate identifiers `names` an import root may use name only
    /// the package that owns `owner_file` (#5334): its manifest is readable,
    /// sets no `[lib] name` apart from the normalised package name, and no
    /// dependency table (dependencies, dev-, build- and `[target.*]` ones)
    /// holds a key equal to one of `names`, which a `package =` rename could
    /// bind to another crate. Fail closed on anything unreadable.
    pub(crate) fn import_names_are_plain(
        &self,
        owner_file: &Path,
        names: &std::collections::BTreeSet<String>,
    ) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        let root = lexical(root);
        let owner_file = lexical(&root.join(owner_file));
        let Some(directory) = owner_file.parent() else {
            return false;
        };
        // Both the analysed snapshot and the working tree must leave the
        // root plain: a committed-source run reads the first, cargo the second.
        [true, false].into_iter().all(|snapshot| {
            let Some((package, _)) = nearest_package_snapshot(&root, directory, snapshot) else {
                return false;
            };
            let Some(package_name) = package.name() else {
                return false;
            };
            package.library_identifier().as_deref() == Some(normalized(package_name).as_str())
                && all_dependency_tables(&package.manifest)
                    .iter()
                    .all(|table| table.keys().all(|key| !names.contains(&normalized(key))))
        })
    }

    /// Rustdoc examples bind imports using the same manifest snapshot that
    /// admitted the example. Keep those answers apart from ordinary test imports.
    pub(crate) fn test_import_names(
        &self,
        test_file: &Path,
        owner_root: &Path,
        doctest: bool,
    ) -> Vec<String> {
        let Some(root) = &self.root else {
            return Vec::new();
        };
        // Fold `.` and `..` on every side alike: the analysis root is often
        // `.`, and a lexical file path no longer starts with it.
        let selected = doctest && crate::analysis::committed_source::current_overlay().is_some();
        let cache = if selected {
            &self.doctest_names
        } else {
            &self.names
        };
        let root = lexical(root);
        let test_file = lexical(&root.join(test_file));
        let owner_root = lexical(&root.join(owner_root));
        let (Some(test_dir), Some(owner_dir)) = (test_file.parent(), owner_root.parent()) else {
            return Vec::new();
        };
        let key = (test_dir.to_path_buf(), owner_root.clone());
        if let Some(names) = cache.lock().ok().and_then(|names| names.get(&key).cloned()) {
            return names;
        }
        let names =
            resolve(&root, test_dir, owner_dir, &owner_root, selected, false).unwrap_or_default();
        if let Ok(mut cache) = cache.lock() {
            cache.insert(key, names.clone());
        }
        names
    }

    /// The selected library roots, root-relative as index paths are. `None`
    /// when the library inventory is unknown; a root outside the analysis
    /// root is left out.
    pub(crate) fn library_root_files(&self) -> Option<Vec<PathBuf>> {
        let read_root = self.root.as_ref()?;
        let root = lexical(read_root);
        let roots = self
            .library_roots
            .get_or_init(|| selected_library_roots(read_root))
            .as_ref()?;
        Some(
            roots
                .iter()
                .filter_map(|file| below_root(file, &root).map(Path::to_path_buf))
                .collect(),
        )
    }

    /// The one crate identifier through which the library of the package
    /// holding `caller_file` imports the library whose crate root is
    /// `owner_root` (#11401), or `None` when that edge is not established.
    ///
    /// Stricter than [`Self::import_names`] on purpose: only a `[dependencies]`
    /// entry counts (a `[dev-dependencies]` or `[build-dependencies]` entry is
    /// not visible to library code), the caller and the owner must be
    /// different packages, and exactly one name must result. A `package = ".."`
    /// rename is followed: the name is then the entry's key. Everything
    /// `import_names` refuses is refused here too.
    pub(crate) fn library_dependency_name(
        &self,
        caller_file: &Path,
        owner_root: &Path,
    ) -> Option<String> {
        let root = lexical(self.root.as_ref()?);
        let caller_file = lexical(&root.join(caller_file));
        let owner_root = lexical(&root.join(owner_root));
        let (caller_dir, owner_dir) = (caller_file.parent()?, owner_root.parent()?);
        let key = (caller_dir.to_path_buf(), owner_root.clone());
        let cached = self
            .library_names
            .lock()
            .ok()
            .and_then(|names| names.get(&key).cloned());
        let names = match cached {
            Some(names) => names,
            None => {
                let names = resolve(&root, caller_dir, owner_dir, &owner_root, false, true)
                    .unwrap_or_default();
                if let Ok(mut cache) = self.library_names.lock() {
                    cache.insert(key, names.clone());
                }
                names
            }
        };
        match names.as_slice() {
            [only] => Some(only.clone()),
            _ => None,
        }
    }

    /// A selected local library that this consumer imports as `krate`, with
    /// a literal unconditional root export of `name` (#11810). This supplies
    /// only a refusal witness; `None` never certifies that an import is safe.
    /// Registry/git crates, unknown placement and incomplete inventories are
    /// outside this bounded query. Source-role/discovery selection is unchanged.
    pub(crate) fn imported_literal_macro_export(
        &self,
        consumer: &Path,
        krate: &str,
        name: &str,
    ) -> Option<(PathBuf, usize)> {
        let read_root = self.root.as_deref()?;
        let root = snapshot_root(read_root)?;
        let consumer = lexical(&root.join(consumer));
        let directory = consumer.parent()?;
        let key = (
            directory.to_path_buf(),
            krate.trim_start_matches("r#").to_string(),
        );
        let cached = self
            .imported_macro_exports
            .lock()
            .ok()
            .and_then(|cache| cache.get(&key).cloned());
        let exports = match cached {
            Some(exports) => exports,
            None => {
                let exports = self
                    .local_library_macro_exports(read_root, &root, directory, &key.1)
                    .map(Arc::new);
                if let Ok(mut cache) = self.imported_macro_exports.lock() {
                    cache.insert(key, exports.clone());
                }
                exports
            }
        }?;
        exports
            .1
            .get(name.trim_start_matches("r#"))
            .map(|line| (exports.0.clone(), *line))
    }

    /// The root file of the library this consumer imports as `krate`, absolute
    /// and below the workspace root, when it
    /// is a package of this repository (#23184).
    pub(crate) fn imported_library_root(
        &self,
        consumer: &Path,
        krate: &str,
    ) -> Option<(PathBuf, PathBuf)> {
        let read_root = self.root.as_deref()?;
        let root = snapshot_root(read_root)?;
        let consumer = lexical(&root.join(consumer));
        let library = self.selected_local_library(
            read_root,
            &root,
            consumer.parent()?,
            krate.trim_start_matches("r#"),
        )?;
        Some((root.join(&library), library))
    }

    /// The root-relative library root that a file in `consumer_directory`
    /// imports as `krate`, when exactly one package of this repository fits.
    fn selected_local_library(
        &self,
        read_root: &Path,
        root: &Path,
        consumer_directory: &Path,
        krate: &str,
    ) -> Option<PathBuf> {
        let listed_root = lexical(read_root);
        let libraries = self
            .library_roots
            .get_or_init(|| selected_library_roots(read_root))
            .as_ref()?;
        let mut selected = None;
        for library in libraries {
            crate::analysis::cancellation::checkpoint().ok()?;
            // The shared negative inventory includes possible library roots
            // outside this workspace. They cannot be a local export witness;
            // an unrelated external declaration must not hide a bound local one.
            let Some(relative) = below_root(library, &listed_root) else {
                continue;
            };
            let absolute = lexical(&root.join(relative));
            let owner_directory = absolute.parent()?;
            // Unlike import_names' worktree convenience query, this uses the
            // selected manifest epoch, including configuration substitutions.
            if resolve(
                root,
                consumer_directory,
                owner_directory,
                &absolute,
                true,
                false,
            )
            .is_some_and(|names| names.iter().any(|name| name == krate))
            {
                if selected.is_some() {
                    return None;
                }
                selected = Some(relative.to_path_buf());
            }
        }
        selected
    }

    fn local_library_macro_exports(
        &self,
        read_root: &Path,
        root: &Path,
        consumer_directory: &Path,
        krate: &str,
    ) -> Option<LibraryMacroExports> {
        let relative = self.selected_local_library(read_root, root, consumer_directory, krate)?;
        let bytes =
            crate::analysis::committed_source::read_source_bytes(root, &relative).ok()??;
        // Bound the auxiliary syntax query, not a dependency source index.
        // Large or unsupported libraries contribute no affirmative witness.
        if bytes.len() > 256 * 1024 {
            return None;
        }
        let source = std::str::from_utf8(&bytes).ok()?;
        let exports = crate::analysis::syntax::literal_root_macro_exports(source);
        Some((relative, exports))
    }

    /// Whether `crate_root`, a root-relative `src/lib.rs` or `src/main.rs`,
    /// is its package's only reading of that file as a crate root: the
    /// manifest leaves `autolib`/`autobins` on and moves no target with a
    /// `path` (a `[[bin]]` naming `src/main.rs` itself excepted). A moved
    /// `[lib] path` makes `src/lib.rs` a module of another root, whose
    /// `crate::` differs. Without manifest authority, or with an unreadable
    /// manifest, nothing is a default root.
    pub(crate) fn is_default_target_root(&self, crate_root: &Path) -> bool {
        self.default_target_root_with_flags(crate_root, &["autolib", "autobins"])
    }

    /// [`Self::is_default_target_root`] read from the selected source epoch:
    /// the committed-source overlay when one is active, so a dirty manifest
    /// cannot confirm a root that the analyzed revision moved (#16277).
    pub(crate) fn is_default_target_root_in_selected_epoch(&self, crate_root: &Path) -> bool {
        self.default_target_root_with_flags_snapshot(crate_root, &["autolib", "autobins"], true)
    }

    /// Whether Cargo's automatic target discovery alone makes `file`
    /// (root-relative, directly under `tests/`, `benches/` or `examples/`) a
    /// crate root, with no other root able to declare it as a module: the
    /// directory above holds the nearest package manifest, which leaves the
    /// matching `autotests`/`autobenches`/`autoexamples` on and places no
    /// target `path` directly in the package directory or in that target
    /// directory (a `[lib] path = "lib.rs"` could declare
    /// `mod tests { mod it; }`). The manifest is read from the selected
    /// source epoch, the committed-source overlay when one is active.
    /// Without manifest authority, or with an unreadable or virtual
    /// manifest, the answer is no.
    pub(crate) fn auto_discovers_target_root(&self, file: &Path) -> bool {
        file.parent()
            .is_some_and(|directory| self.auto_discovers_targets_in(directory, None))
    }

    /// [`Self::auto_discovers_target_root`] for Cargo's directory form,
    /// `tests/<name>/main.rs` and the same under `benches/` and `examples/`
    /// (#22636). A target placed in `<name>/` could declare `mod main;`, so
    /// that directory may hold none either.
    fn auto_discovers_main_rs_target_root(&self, file: &Path) -> bool {
        file.file_name().is_some_and(|name| name == "main.rs")
            && file.parent().is_some_and(|named| {
                named
                    .parent()
                    .is_some_and(|directory| self.auto_discovers_targets_in(directory, Some(named)))
            })
    }

    /// Whether automatic discovery makes the target files of `directory`
    /// (a package's `tests/`, `benches/` or `examples/`) crate roots, with no
    /// target `path` in the package directory, in `directory` or in `named`.
    fn auto_discovers_targets_in(&self, directory: &Path, named: Option<&Path>) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        let flag = match directory.file_name().and_then(|name| name.to_str()) {
            Some("tests") => "autotests",
            Some("benches") => "autobenches",
            Some("examples") => "autoexamples",
            _ => return false,
        };
        let Some(package_directory) = directory.parent() else {
            return false;
        };
        let Some(root) = snapshot_root(root) else {
            return false;
        };
        let package_directory = lexical(&root.join(package_directory));
        let Some((package, _)) = nearest_package_snapshot(&root, &package_directory, true) else {
            return false;
        };
        if package.directory != package_directory {
            return false;
        }
        let manifest = &package.manifest;
        let discovers = manifest
            .get("package")
            .and_then(|package| package.get(flag))
            .is_none_or(|value| value.as_bool() == Some(true));
        // A root's inline `mod tests { mod it; }` resolves next to the root
        // file, so a target placed directly in the package directory or in
        // this target directory may declare `file` as a module. A path that
        // is not plain text is not trusted either.
        let target_directory = directory.file_name().and_then(|name| name.to_str());
        let named = named
            .and_then(Path::file_name)
            .zip(target_directory)
            .map(|(name, target_directory)| Path::new(target_directory).join(name));
        let shadows = |target: &toml::Value| {
            target.get("path").is_some_and(|path| {
                path.as_str().is_none_or(|text| {
                    let parent = Path::new(text.trim_start_matches("./")).parent();
                    parent.is_none_or(|parent| {
                        parent.as_os_str().is_empty()
                            || parent.to_str() == target_directory
                            || named.as_deref() == Some(parent)
                    })
                })
            })
        };
        let moves_a_target = manifest.get("lib").is_some_and(shadows)
            || ["bin", "test", "bench", "example"].iter().any(|kind| {
                manifest
                    .get(*kind)
                    .and_then(toml::Value::as_array)
                    .is_some_and(|targets| targets.iter().any(shadows))
            });
        discovers && !moves_a_target
    }

    /// Whether manifest authority is present and the nearest package
    /// manifest of `file`, a root-relative file, reads and parses, so the
    /// target-root answers for it ([`Self::is_custom_lib_path_root`],
    /// [`Self::is_declared_target_entry`]) are real rather than the
    /// no-authority "no" (#18314 review).
    pub(crate) fn has_readable_package_manifest(&self, file: &Path) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        let root = lexical(root);
        let file = lexical(&root.join(file));
        file.parent()
            .is_some_and(|directory| nearest_package(&root, directory).is_some())
    }

    /// Whether a bare `use` path in `file` (root-relative) starts at the crate
    /// root, as in edition 2015 (#20447). An edition that cannot be read,
    /// or that a target sets for itself, answers yes; an index without a manifest root answers no.
    pub(crate) fn use_paths_start_at_the_root(&self, file: &Path) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        let root = lexical(root);
        let file = lexical(&root.join(file));
        let Some((package, _)) = file
            .parent()
            .and_then(|directory| nearest_package(&root, directory))
        else {
            return true;
        };
        let sets_edition = |target: &toml::Value| target.get("edition").is_some();
        let by_target = ["lib", "bin", "test", "example", "bench"]
            .iter()
            .any(|key| {
                package.manifest.get(*key).is_some_and(|target| {
                    sets_edition(target)
                        || target
                            .as_array()
                            .is_some_and(|targets| targets.iter().any(sets_edition))
                })
            });
        by_target
            || package
                .manifest
                .get("package")
                .and_then(toml::Value::as_table)
                .and_then(|table| {
                    let manifest = package.directory.join("Cargo.toml");
                    crate::analysis::test_stub::package_edition(&root, &manifest, table)
                })
                .is_none_or(|edition| edition < 2018)
    }

    /// Whether the nearest package manifests of `left` and `right`,
    /// root-relative files, are read and are two different ones (#21601).
    pub(crate) fn of_two_packages(&self, left: &Path, right: &Path) -> bool {
        self.package_directory(left)
            .zip(self.package_directory(right))
            .is_some_and(|(left, right)| left != right)
    }

    fn package_directory(&self, file: &Path) -> Option<PathBuf> {
        let root = lexical(self.root.as_ref()?);
        let file = lexical(&root.join(file));
        let directory = file.parent()?;
        if let Some(known) = self
            .package_directories
            .lock()
            .ok()
            .and_then(|known| known.get(directory).cloned())
        {
            return known;
        }
        let package = nearest_package(&root, directory).map(|(package, _)| package.directory);
        if let Ok(mut known) = self.package_directories.lock() {
            known.insert(directory.to_path_buf(), package.clone());
        }
        package
    }

    /// Whether `file` (root-relative, `tests/<name>.rs`) is an integration
    /// test target Cargo builds and runs through libtest in every
    /// configuration, by discovery alone (#19210): the manifest leaves
    /// `autotests` on ([`Self::auto_discovers_target_root`]) and declares no
    /// `[[test]]` table named `<name>` or placing a `path` on the file. In
    /// edition 2015 (or an edition not read here) any `[[test]]` table stops
    /// discovery unless `autotests = true`. An
    /// explicit table of the name replaces the discovered target whatever its
    /// path (`harness = false`, `test = false`, `required-features` and a
    /// moved `path` all do), so any table of the name, and any table
    /// without a readable name or path, answers no.
    pub(crate) fn is_plainly_built_test_root(&self, file: &Path) -> bool {
        if file.extension().is_none_or(|extension| extension != "rs")
            || file
                .parent()
                .and_then(Path::file_name)
                .is_none_or(|name| name != "tests")
            || !self.auto_discovers_target_root(file)
        {
            return false;
        }
        let (Some(root), Some(stem)) =
            (&self.root, file.file_stem().and_then(|stem| stem.to_str()))
        else {
            return false;
        };
        let Some(root) = snapshot_root(root) else {
            return false;
        };
        let Some(package_directory) = file.parent().and_then(Path::parent) else {
            return false;
        };
        let package_directory = lexical(&root.join(package_directory));
        let Some((package, _)) = nearest_package_snapshot(&root, &package_directory, true) else {
            return false;
        };
        let file_abs = lexical(&root.join(file));
        let Some(tests) = package.manifest.get("test") else {
            return true;
        };
        let Some(tests) = tests.as_array() else {
            return false;
        };
        // Edition 2015 turns discovery off once any `[[test]]` table exists,
        // unless `autotests = true` says otherwise; an edition this cannot
        // read (omitted reads as 2015, an inherited one is not resolved here)
        // answers no.
        let package_table = package.manifest.get("package");
        let modern_edition = package_table
            .and_then(|table| table.get("edition"))
            .and_then(toml::Value::as_str)
            .is_some_and(|edition| edition != "2015");
        let autotests_on = package_table
            .and_then(|table| table.get("autotests"))
            .and_then(toml::Value::as_bool)
            == Some(true);
        if !tests.is_empty() && !modern_edition && !autotests_on {
            return false;
        }
        tests.iter().all(|target| {
            let name = target.get("name").and_then(toml::Value::as_str);
            let path = target.get("path").and_then(toml::Value::as_str);
            name.is_some()
                && name != Some(stem)
                && path.is_none_or(|path| lexical(&package.directory.join(path)) != file_abs)
        })
    }

    /// Whether `file` (root-relative, `tests/<name>/main.rs`) is an
    /// integration test target Cargo discovers and runs through libtest
    /// (#19985). Discovery follows the rules of the flat `tests/<name>.rs`
    /// form ([`Self::is_plainly_built_test_root`]); on top of those, no target
    /// table of any kind may place its `path` on the file, because a table
    /// under another name (`harness = false`, `test = false`,
    /// `required-features`) then replaces the discovered target. A `path`
    /// that is not plain text answers no. The caller checks that the flat
    /// twin does not exist.
    pub(crate) fn is_plainly_built_main_rs_test_root(&self, file: &Path) -> bool {
        if file.file_name().is_none_or(|name| name != "main.rs") {
            return false;
        }
        let Some(directory) = file.parent() else {
            return false;
        };
        let (Some(tests), Some(name)) = (
            directory.parent(),
            directory.file_name().and_then(|name| name.to_str()),
        ) else {
            return false;
        };
        if !self.is_plainly_built_test_root(&tests.join(format!("{name}.rs"))) {
            return false;
        }
        let Some(root) = self.root.as_deref().and_then(snapshot_root) else {
            return false;
        };
        let Some(package_directory) = tests.parent() else {
            return false;
        };
        let package_directory = lexical(&root.join(package_directory));
        let Some((package, _)) = nearest_package_snapshot(&root, &package_directory, true) else {
            return false;
        };
        let file_abs = lexical(&root.join(file));
        let leaves_the_file = |target: &toml::Value| {
            target.get("path").is_none_or(|path| {
                path.as_str()
                    .is_some_and(|path| lexical(&package.directory.join(path)) != file_abs)
            })
        };
        package.manifest.get("lib").is_none_or(leaves_the_file)
            && ["bin", "test", "bench", "example"].iter().all(|kind| {
                package.manifest.get(*kind).is_none_or(|targets| {
                    targets
                        .as_array()
                        .is_some_and(|targets| targets.iter().all(leaves_the_file))
                })
            })
    }

    /// Whether `file` (root-relative) and every directory between the analysis
    /// root and it are real, not symbolic links (#19210). A link can land the
    /// file's bytes anywhere, so a reading that grants credit by where a file
    /// sits refuses one that cannot be confirmed (a missing file included).
    /// It reads the live filesystem, not the indexed source epoch: for a
    /// committed-epoch analysis of a dirty tree, the answer is about the
    /// checkout as it is now.
    pub(crate) fn path_has_no_symlink(&self, file: &Path) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        let mut current = lexical(root);
        for component in file.components() {
            let std::path::Component::Normal(part) = component else {
                return false;
            };
            current.push(part);
            if std::fs::symlink_metadata(&current)
                .is_ok_and(|metadata| metadata.file_type().is_symlink())
                || !current.exists()
            {
                return false;
            }
        }
        true
    }

    /// Whether `crate_root`, a root-relative file, is the library root its
    /// package's manifest names through `[lib] path` (RIPR-SPEC-0171 example
    /// 5). Default `src/lib.rs` roots stay with
    /// [`Self::is_default_target_root`]; this admits only a root the manifest
    /// moved there. Without manifest authority the answer is no.
    pub(crate) fn is_custom_lib_path_root(&self, crate_root: &Path) -> bool {
        if let Ok(memo) = self.custom_lib_path_roots.lock()
            && let Some(answer) = memo.get(crate_root)
        {
            return *answer;
        }
        let answer = self.read_custom_lib_path_root(crate_root);
        if let Ok(mut memo) = self.custom_lib_path_roots.lock() {
            memo.insert(crate_root.to_path_buf(), answer);
        }
        answer
    }

    fn read_custom_lib_path_root(&self, crate_root: &Path) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        let root = lexical(root);
        let crate_root = lexical(&root.join(crate_root));
        let Some(directory) = crate_root.parent() else {
            return false;
        };
        let Some((package, _)) = nearest_package(&root, directory) else {
            return false;
        };
        package
            .manifest
            .get("lib")
            .is_some_and(|lib| lib.get("path").is_some())
            && is_library_root(&package, &crate_root)
    }

    /// The library root and module directory of the package nearest `file`
    /// when they are not the default `src/lib.rs` and `src/`: a manifest
    /// `[lib] path` that stays inside the package (#14495), or a target path
    /// that resolves through a symlink inside the analysis root (#15909).
    /// `None` for a default library, an escaping or non-string path, a
    /// package without a library, a virtual or unreadable manifest, or
    /// absent manifest authority.
    pub(crate) fn custom_lib_path_root_of(&self, file: &Path) -> Option<CustomLibRoot> {
        let root = lexical(self.root.as_ref()?);
        let file = lexical(&root.join(file));
        let directory = file.parent()?.to_path_buf();
        if let Some(known) = self
            .custom_lib_roots
            .lock()
            .ok()
            .and_then(|known| known.get(&directory).cloned())
        {
            return known;
        }
        let answer = custom_lib_path_root_in(&root, &directory);
        if let Ok(mut known) = self.custom_lib_roots.lock() {
            known.insert(directory, answer.clone());
        }
        answer
    }

    /// Whether `crate_root` is a crate no other crate can depend on, so a
    /// macro it defines or exports stays in it: a binary root
    /// ([`Self::is_binary_target_root`]), an integration test, bench or
    /// example root that automatic discovery alone makes a root
    /// (directly in its directory or as `<name>/main.rs`), or one its manifest
    /// declares by `[[test]]`, `[[bench]]` or `[[example]]` `path` (ripgrep's
    /// `autotests = false` plus `[[test]] path = "tests/tests.rs"`, #5940).
    /// A test harness is a binary too, and Cargo has no dependency edge to
    /// an example, so nothing can name any of them as a dependency.
    pub(crate) fn is_non_importable_target_root(&self, crate_root: &Path) -> bool {
        self.is_binary_target_root(crate_root)
            || self.is_explicit_target_root(crate_root, &["test", "bench", "example"], false)
            || ((self.auto_discovers_target_root(crate_root)
                || self.auto_discovers_main_rs_target_root(crate_root))
                && !self.may_be_selected_library_root(crate_root))
    }

    /// Whether some package in the selected source epoch may name
    /// `crate_root` as its `[lib] path`, or the library inventory is unknown.
    /// Cargo lets a sibling package mount an integration test file as its
    /// library, and that library can export macros (#17106 review).
    fn may_be_selected_library_root(&self, crate_root: &Path) -> bool {
        let Some(read_root) = &self.root else {
            return true;
        };
        let file = lexical(&lexical(read_root).join(crate_root));
        self.library_roots
            .get_or_init(|| selected_library_roots(read_root))
            .as_ref()
            .is_none_or(|roots| roots.contains(&file))
    }

    /// #16197: whether `crate_root` (root-relative) is its package's library
    /// root and plain `cargo test` builds that library's unit tests as a
    /// libtest binary: the committed manifest is a real (non-virtual,
    /// non-`workspace`-redirected) package whose `[lib]` spells neither
    /// `test = false` nor `harness = false`. A missing, unreadable or
    /// virtual manifest, or absent manifest authority, answers no. Cargo
    /// metadata is not consulted, so this is a sufficient witness only; a
    /// `false` answer claims nothing.
    pub(crate) fn library_root_runs_unit_tests(&self, crate_root: &Path) -> bool {
        let Some(read_root) = &self.root else {
            return false;
        };
        let root = lexical(read_root);
        let file = lexical(&root.join(crate_root.strip_prefix("./").unwrap_or(crate_root)));
        let Some((directory, manifest)) = file
            .parent()
            .and_then(|parent| committed_package(read_root, &root, parent))
        else {
            return false;
        };
        if manifest
            .get("package")
            .and_then(toml::Value::as_table)
            .is_none_or(|package| package.contains_key("workspace"))
        {
            return false;
        }
        let lib = manifest.get("lib");
        let switched_off = |key: &str| {
            lib.and_then(|lib| lib.get(key))
                .is_some_and(|value| value.as_bool() != Some(true))
        };
        if switched_off("test") || switched_off("harness") {
            return false;
        }
        is_library_root(
            &Package {
                directory,
                manifest,
            },
            &file,
        )
    }

    /// An established binary root cannot export macros to another crate,
    /// even when an opaque invocation emits `#[macro_export]`. Read the
    /// selected source epoch, and refuse unknown or overlapping library
    /// declarations instead of inferring a crate kind from a directory name.
    pub(crate) fn is_binary_target_root(&self, crate_root: &Path) -> bool {
        self.is_explicit_target_root(crate_root, &["bin"], true)
    }

    /// Whether `file` lies in a package that builds a Cargo binary integration
    /// tests may invoke through `CARGO_BIN_EXE_*` (#21526 extends
    /// RIPR-SPEC-0166 beyond `src/main.rs` / `src/bin/**` source roots alone).
    pub(crate) fn package_has_invocable_binary(&self, file: &Path) -> bool {
        let Some(read_root) = &self.root else {
            return false;
        };
        let root_lex = lexical(read_root);
        let Some(package_dir) = self.package_directory(file) else {
            return false;
        };
        let package_dir = lexical(
            package_dir
                .strip_prefix(&root_lex)
                .unwrap_or(package_dir.as_path()),
        );
        let main_rs = root_lex.join(&package_dir).join("src/main.rs");
        if main_rs.is_file() && self.is_binary_target_root(&package_dir.join("src/main.rs")) {
            return true;
        }
        let package_lex = root_lex.join(&package_dir);
        if let Some((package, _)) = nearest_package(&root_lex, &package_lex)
            && let Some(bins) = package.manifest.get("bin").and_then(toml::Value::as_array)
        {
            for target in bins {
                if let Some(text) = target.get("path").and_then(toml::Value::as_str)
                    && Self::manifest_relative_path(&package.directory, text).is_some_and(|path| {
                        path != package.directory && self.is_binary_target_root(&path)
                    })
                {
                    return true;
                }
            }
        }
        let bin_dir = root_lex.join(&package_dir).join("src/bin");
        let Ok(entries) = std::fs::read_dir(bin_dir) else {
            return false;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|extension| extension.to_str()) != Some("rs") {
                continue;
            }
            let Ok(relative) = path.strip_prefix(read_root) else {
                continue;
            };
            if self.is_binary_target_root(relative) {
                return true;
            }
        }
        false
    }

    /// Resolve a manifest `path =` value relative to the package directory.
    fn manifest_relative_path(package_dir: &Path, text: &str) -> Option<PathBuf> {
        let path = Path::new(text);
        let mut joined = package_dir.to_path_buf();
        for part in path.components() {
            match part {
                Component::Normal(name) => joined.push(name),
                Component::CurDir => {}
                _ => return None,
            }
        }
        Some(joined)
    }

    /// Whether the nearest package manifest in the selected source epoch
    /// names `crate_root` as the `path` of a target in one of the `kinds`
    /// arrays (`bin`, `test`, `bench`, `example`), or, with
    /// `automatic_bins`, Cargo discovers it as a binary. A virtual or
    /// unreadable manifest, a `..` or absolute path, and a file some
    /// package may select as its `[lib]` answer no.
    fn is_explicit_target_root(
        &self,
        crate_root: &Path,
        kinds: &[&str],
        automatic_bins: bool,
    ) -> bool {
        let Some(read_root) = &self.root else {
            return false;
        };
        let root = lexical(read_root);
        let file = lexical(&root.join(crate_root));
        let Some((directory, manifest)) = file
            .parent()
            .and_then(|parent| committed_package(read_root, &root, parent))
        else {
            return false;
        };
        let Some(package) = manifest.get("package").and_then(toml::Value::as_table) else {
            return false;
        };
        if package.contains_key("workspace") {
            return false;
        }
        // Cargo permits a sibling package's [lib] path to name this physical
        // source too. Nearest/ancestor manifests alone cannot certify that
        // every interpretation is a non-importable binary.
        if self.may_be_selected_library_root(crate_root) {
            return false;
        }
        // Cargo accepts `./parse.rs`; a `..` or absolute path stays refused.
        let relative_path = |text: &str| {
            let path = Path::new(text);
            let mut joined = directory.to_path_buf();
            for part in path.components() {
                match part {
                    Component::Normal(name) => joined.push(name),
                    Component::CurDir => {}
                    _ => return None,
                }
            }
            (joined != directory).then_some(joined)
        };
        let explicit = kinds.iter().any(|kind| {
            manifest
                .get(*kind)
                .and_then(toml::Value::as_array)
                .is_some_and(|targets| {
                    targets.iter().any(|target| {
                        target
                            .get("path")
                            .and_then(toml::Value::as_str)
                            .and_then(relative_path)
                            .is_some_and(|path| path == file)
                    })
                })
        });
        if !automatic_bins {
            return explicit;
        }
        let autodiscovered_bin = |path: &Path| {
            path.extension().is_some_and(|extension| extension == "rs")
                && (path.parent() == Some(directory.join("src/bin").as_path())
                    || path.file_name().is_some_and(|name| name == "main.rs")
                        && path.parent().and_then(|parent| parent.parent())
                            == Some(directory.join("src/bin").as_path()))
        };
        let automatic = package
            .get("autobins")
            .is_none_or(|value| value.as_bool() == Some(true))
            && (file == directory.join("src/main.rs") || autodiscovered_bin(&file));
        explicit || automatic
    }

    /// Unit-test identity follows the discovery flag for this root's target
    /// kind. Disabling automatic binaries does not disable the default library
    /// (or vice versa). Keep the broader root predicate above unchanged for its
    /// other consumers, and retain its conservative moved-target checks.
    pub(crate) fn is_default_unit_target_root(&self, crate_root: &Path) -> bool {
        if crate_root
            .parent()
            .and_then(Path::file_name)
            .is_none_or(|name| name != "src")
        {
            return false;
        }
        let flag = match crate_root.file_name().and_then(|name| name.to_str()) {
            Some("lib.rs") => "autolib",
            Some("main.rs") => "autobins",
            _ => return false,
        };
        self.default_target_root_with_flags(crate_root, &[flag])
    }

    /// A direct automatic `src/bin/<name>.rs` root. Reuse the default
    /// binary's manifest admission, including its conservative moved-target
    /// refusals. Explicit targets with autodiscovery disabled stay unresolved.
    pub(crate) fn is_default_binary_root(&self, crate_root: &Path) -> bool {
        let Some(bin) = crate_root.parent().filter(|dir| dir.ends_with("src/bin")) else {
            return false;
        };
        let Some(src) = bin.parent() else {
            return false;
        };
        if crate_root.extension().is_none_or(|ext| ext != "rs")
            || !self.default_target_root_with_flags_snapshot(
                &src.join("main.rs"),
                &["autobins"],
                true,
            )
        {
            return false;
        }
        let (Some(root), Some(package_dir)) = (&self.root, src.parent()) else {
            return false;
        };
        let Some(root) = snapshot_root(root) else {
            return false;
        };
        let Some((package, _)) =
            nearest_package_snapshot(&root, &lexical(&root.join(package_dir)), true)
        else {
            return false;
        };
        let metadata = package.manifest.get("package");
        if let Some(enabled) = metadata.and_then(|package| package.get("autobins")) {
            return enabled.as_bool() == Some(true);
        }
        // Cargo's 2015 default disables discovery when *any* target is
        // manually declared. Unknown/inherited editions need an explicit flag.
        match metadata.and_then(|package| package.get("edition")) {
            Some(edition) if matches!(edition.as_str(), Some("2018" | "2021" | "2024")) => true,
            None => !["lib", "bin", "example", "test", "bench"]
                .iter()
                .any(|kind| package.manifest.get(*kind).is_some()),
            Some(edition) if edition.as_str() == Some("2015") => {
                !["lib", "bin", "example", "test", "bench"]
                    .iter()
                    .any(|kind| package.manifest.get(*kind).is_some())
            }
            Some(_) => false,
        }
    }

    fn default_target_root_with_flags(&self, crate_root: &Path, required_flags: &[&str]) -> bool {
        self.default_target_root_with_flags_snapshot(crate_root, required_flags, false)
    }

    fn default_target_root_with_flags_snapshot(
        &self,
        crate_root: &Path,
        required_flags: &[&str],
        snapshot: bool,
    ) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        let root = if snapshot {
            let Some(root) = snapshot_root(root) else {
                return false;
            };
            root
        } else {
            lexical(root)
        };
        let crate_root = lexical(&root.join(crate_root));
        let Some(directory) = crate_root.parent().and_then(Path::parent) else {
            return false;
        };
        let Some((package, _)) = nearest_package_snapshot(&root, directory, snapshot) else {
            return false;
        };
        if package.directory != directory {
            return false;
        }
        let manifest = &package.manifest;
        let flag_untrusted = |key: &str| {
            manifest
                .get("package")
                .and_then(|package| package.get(key))
                .is_some_and(|value| match value.as_bool() {
                    Some(enabled) => !enabled && required_flags.contains(&key),
                    None => true,
                })
        };
        if flag_untrusted("autolib") || flag_untrusted("autobins") {
            return false;
        }
        let names_path = |path: &toml::Value, default: &str| {
            path.as_str()
                .is_some_and(|text| lexical(Path::new(text)) == Path::new("src").join(default))
        };
        let lib_moved = manifest
            .get("lib")
            .and_then(|lib| lib.get("path"))
            .is_some_and(|path| !names_path(path, "lib.rs"));
        let target_moved = ["bin", "test", "bench", "example"].iter().any(|kind| {
            manifest.get(*kind).is_some_and(|targets| {
                targets.as_array().is_none_or(|targets| {
                    targets.iter().any(|target| {
                        target
                            .get("path")
                            .is_some_and(|path| !(*kind == "bin" && names_path(path, "main.rs")))
                    })
                })
            })
        });
        !lib_moved && !target_moved
    }

    /// Require the binary's manifest to bind the imported name to the indexed
    /// proc-macro library, rather than a registry or namesake dependency.
    pub(crate) fn binary_imports_macro(&self, file: &Path, macro_file: &Path, name: &str) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        let Some(root) = snapshot_root(root) else {
            return false;
        };
        let file = lexical(&root.join(file));
        let macro_absolute = lexical(&root.join(macro_file));
        let (Some(test_dir), Some(owner_dir)) = (file.parent(), macro_absolute.parent()) else {
            return false;
        };
        let Some((owner, _)) = nearest_package_snapshot(&root, owner_dir, true) else {
            return false;
        };
        if owner
            .manifest
            .get("lib")
            .and_then(|lib| lib.get("proc-macro").or_else(|| lib.get("proc_macro")))
            .and_then(toml::Value::as_bool)
            != Some(true)
        {
            return false;
        }
        resolve(&root, test_dir, owner_dir, &macro_absolute, true, false).is_some_and(|names| {
            names
                .iter()
                .any(|bound| bound == name.trim_start_matches("r#"))
        })
    }

    /// Whether the packages holding `files` (root-relative) depend on no
    /// crate outside them: every dependency of every table is a plain
    /// `path` dependency, directly or through `[workspace.dependencies]`,
    /// on another of those packages, none is a proc-macro library, and no
    /// `.cargo` configuration sits between them and the root. A renamed or
    /// outside crate could otherwise bring a trait under a name the source
    /// reads as the standard library's or the workspace's own (#8059
    /// review). Without manifest authority nothing is closed.
    pub(crate) fn is_dependency_closed<'a>(
        &self,
        files: impl IntoIterator<Item = &'a PathBuf>,
    ) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        let root = lexical(root);
        let mut packages: Vec<(Package, Vec<PathBuf>)> = Vec::new();
        let mut indexed = std::collections::BTreeSet::new();
        for file in files {
            let file = lexical(&root.join(file));
            indexed.insert(file.clone());
            let Some(directory) = file.parent() else {
                return false;
            };
            if packages
                .iter()
                .any(|(_, chain)| chain.first().is_some_and(|known| known == directory))
            {
                continue;
            }
            let Some(found) = nearest_package(&root, directory) else {
                return false;
            };
            if !packages
                .iter()
                .any(|(known, _)| known.directory == found.0.directory)
            {
                packages.push(found);
            }
        }
        let directories: Vec<&Path> = packages
            .iter()
            .map(|(package, _)| package.directory.as_path())
            .collect();
        packages.iter().all(|(package, chain)| {
            let manifest = &package.manifest;
            // A target `path` may put a crate root outside the package, and
            // a Rust file the index skipped (`fixtures/`, `node_modules/`)
            // may still be a module some root compiles (#8059 re-review).
            let moved = ["lib", "bin", "test", "bench", "example"]
                .iter()
                .any(|kind| {
                    manifest
                        .get(*kind)
                        .is_some_and(|targets| match targets.as_array() {
                            Some(targets) => {
                                targets.iter().any(|target| target.get("path").is_some())
                            }
                            None => targets.get("path").is_some(),
                        })
                });
            if moved || !rust_files_indexed(&package.directory, &indexed) {
                return false;
            }
            if manifest.get("lib").is_some_and(|lib| {
                lib.get("proc-macro").is_some() || lib.get("proc_macro").is_some()
            }) || chain.iter().any(|directory| {
                use crate::analysis::committed_source::exists_at;
                ["config.toml", "config"]
                    .iter()
                    .any(|name| exists_at(&directory.join(".cargo").join(name)))
            }) {
                return false;
            }
            let Some(manifests) = ancestor_manifests(chain) else {
                return false;
            };
            if manifests.iter().any(|(_, manifest)| {
                manifest.contains_key("patch") || manifest.contains_key("replace")
            }) {
                return false;
            }
            let workspace = manifests.iter().find_map(|(directory, manifest)| {
                manifest
                    .get("workspace")
                    .and_then(toml::Value::as_table)
                    .map(|workspace| (directory.as_path(), workspace))
            });
            all_dependency_tables(&package.manifest)
                .iter()
                .flat_map(|table| table.iter())
                .all(|(key, spec)| {
                    internal_path(key, spec, &package.directory, workspace)
                        .is_some_and(|target| directories.contains(&target.as_path()))
                })
        })
    }
}

/// Every manifest the tree listing finds under `read_root`, read through the
/// committed-source overlay, by root-relative directory (#17464). The listing is root-relative, so
/// no root spelling is compared (#19665). `None`
/// when the listing is incomplete (a symlink, a committed manifest missing
/// on disk, the entry limit) or a manifest cannot be read or parsed; a
/// manifest absent at the analyzed commit is left out.
fn read_tree_manifests(read_root: &Path) -> Option<TreeManifests> {
    let mut manifests = Vec::new();
    for relative in crate::analysis::workspace::target_manifest_directories(read_root)? {
        match read_manifest(read_root, &read_root.join(&relative), true) {
            Ok(Some(text)) => manifests.push((relative, text.parse::<toml::Table>().ok()?)),
            Ok(None) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    Some(manifests)
}

/// A negative inventory: extra roots only retain the conservative refusal.
/// An absent overlay entry is not a manifest in this source epoch; an unread
/// or malformed manifest leaves the inventory unknown. Library paths may
/// leave their declaring package, unlike the binary paths certified above.
fn selected_library_roots(read_root: &Path) -> Option<BTreeSet<PathBuf>> {
    // Roots are spelled from `read_root` itself, as every consumer compares
    // them against `lexical(read_root)` (#19665).
    let root = lexical(read_root);
    let mut roots = BTreeSet::new();
    for relative_directory in crate::analysis::workspace::target_manifest_directories(read_root)? {
        let directory = root.join(&relative_directory);
        let relative = relative_directory.join("Cargo.toml");
        let Some(bytes) =
            crate::analysis::committed_source::read_source_bytes(read_root, &relative).ok()?
        else {
            continue;
        };
        let manifest = std::str::from_utf8(&bytes)
            .ok()?
            .parse::<toml::Table>()
            .ok()?;
        if !manifest.contains_key("package") && !manifest.contains_key("project") {
            continue;
        }
        let path = match manifest.get("lib") {
            None => "src/lib.rs",
            Some(lib) => match lib.as_table()?.get("path") {
                None => "src/lib.rs",
                Some(path) => path.as_str()?,
            },
        };
        let declared = directory.join(path);
        if parent_step_crosses_symlink(&root, &declared) {
            return None;
        }
        roots.insert(lexical(&declared));
    }
    Some(roots)
}

/// Whether a `..` in `path` steps back out of a symbolic link. The inventory
/// admits in-root links that hold no manifest or Rust file (#17451), but
/// the OS resolves `link/..` to the link target's parent, which the lexical
/// spelling used for target identity does not name.
/// Only components below `root` are inspected: a symlinked ancestor of the
/// checkout (macOS `/var`) is resolved alike for every spelling.
fn parent_step_crosses_symlink(root: &Path, path: &Path) -> bool {
    let Ok(below) = path.strip_prefix(root) else {
        return path
            .components()
            .any(|component| component == std::path::Component::ParentDir);
    };
    let mut prefix = root.to_path_buf();
    let mut inside_link = false;
    for component in below.components() {
        if component == std::path::Component::ParentDir {
            if inside_link {
                return true;
            }
        } else if matches!(component, std::path::Component::Normal(_)) {
            prefix.push(component);
            inside_link |=
                std::fs::symlink_metadata(&prefix).is_ok_and(|meta| meta.file_type().is_symlink());
            continue;
        }
        prefix.push(component);
    }
    false
}

/// Whether every `.rs` file under `directory` is in `indexed`, the package's
/// own `target/` excepted. A symbolic link or an unreadable directory
/// answers no.
fn rust_files_indexed(directory: &Path, indexed: &std::collections::BTreeSet<PathBuf>) -> bool {
    let mut pending = vec![directory.to_path_buf()];
    while let Some(current) = pending.pop() {
        // #15753: a relative `--root .` makes the root package directory the
        // empty path, which `read_dir` refuses. Read it as `.`, the way
        // `snapshot_root` does; entry paths stay root-relative after
        // `lexical`, matching the indexed set.
        let readable = if current.as_os_str().is_empty() {
            Path::new(".")
        } else {
            current.as_path()
        };
        let Ok(entries) = crate::analysis::committed_source::read_dir_at(readable) else {
            return false;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                return false;
            };
            let Ok(kind) = entry.file_type() else {
                return false;
            };
            let path = lexical(&entry.path());
            if kind.is_symlink() {
                return false;
            }
            if kind.is_dir() {
                if !(current == directory
                    && entry.file_name() == "target"
                    && crate::analysis::committed_source::is_file_at(&readable.join("Cargo.toml")))
                {
                    pending.push(path);
                }
            } else if path.extension().is_some_and(|extension| extension == "rs")
                && !indexed.contains(&path)
            {
                return false;
            }
        }
    }
    true
}

/// Every dependency table of `manifest`, build dependencies and `[target.*]`
/// tables included.
fn all_dependency_tables(manifest: &toml::Table) -> Vec<&toml::Table> {
    const TABLES: &[&str] = &[
        "dependencies",
        "dev-dependencies",
        "dev_dependencies",
        "build-dependencies",
        "build_dependencies",
    ];
    let direct = TABLES
        .iter()
        .filter_map(|name| manifest.get(*name).and_then(toml::Value::as_table));
    let targets = manifest
        .get("target")
        .and_then(toml::Value::as_table)
        .into_iter()
        .flat_map(|targets| targets.values())
        .filter_map(toml::Value::as_table)
        .flat_map(|target| {
            TABLES
                .iter()
                .filter_map(|name| target.get(*name).and_then(toml::Value::as_table))
        });
    direct.chain(targets).collect()
}

/// The directory a plain, unrenamed `path` dependency entry names.
fn internal_path(
    key: &str,
    spec: &toml::Value,
    directory: &Path,
    workspace: Option<(&Path, &toml::Table)>,
) -> Option<PathBuf> {
    let spec = spec.as_table()?;
    let (source, base) = if spec.get("workspace").and_then(toml::Value::as_bool) == Some(true) {
        if spec.contains_key("package") || spec.contains_key("path") {
            return None;
        }
        let (directory, workspace) = workspace?;
        let inherited = workspace
            .get("dependencies")
            .and_then(toml::Value::as_table)?
            .get(key)?
            .as_table()?;
        (inherited, directory)
    } else {
        (spec, directory)
    };
    if ["git", "registry", "package"]
        .iter()
        .any(|field| source.contains_key(*field))
    {
        return None;
    }
    let path = source.get("path")?.as_str()?;
    Some(lexical(&base.join(path)))
}

impl MemberCrates {
    /// Whether `cargo test` runs the doc examples of the library whose crate
    /// root is `crate_root`, a root-relative `src/lib.rs` (#6648): the
    /// manifest keeps that file as its library root
    /// ([`Self::default_library_package`]), leaves `[lib] doctest` on and
    /// builds a Rust library a doctest can link (`lib`, `rlib` or
    /// `proc-macro`, or no `crate-type`). Without manifest authority, or with
    /// any value it cannot read, the answer is no.
    pub(crate) fn runs_library_doctests(&self, crate_root: &Path) -> bool {
        let Some(package) = self.default_library_package(crate_root) else {
            return false;
        };
        let Some(lib) = package.manifest.get("lib") else {
            return true;
        };
        let doctest_on = lib
            .get("doctest")
            .is_none_or(|value| value.as_bool() == Some(true));
        // Cargo still reads the underscore spellings.
        let key = |dashed: &str, underscored: &str| {
            [dashed, underscored]
                .into_iter()
                .filter_map(|name| lib.get(name))
                .collect::<Vec<_>>()
        };
        let linkable = key("crate-type", "crate_type").into_iter().all(|kinds| {
            kinds.as_array().is_some_and(|kinds| {
                kinds.iter().any(|kind| {
                    kind.as_str()
                        .is_some_and(|kind| matches!(kind, "lib" | "rlib"))
                })
            })
        });
        // A proc-macro crate exports no plain `pub fn` an example could
        // call, so it registers nothing.
        let not_proc_macro = key("proc-macro", "proc_macro")
            .into_iter()
            .all(|value| value.as_bool() == Some(false));
        doctest_on && linkable && not_proc_macro
    }
}

impl MemberCrates {
    /// Whether the manifest builds the library at `crate_root` only as a
    /// `cdylib` or `staticlib`. Cargo then passes it to no other target, so a
    /// path in a test that starts with its name leads elsewhere.
    pub(crate) fn library_links_to_no_target(&self, crate_root: &Path) -> bool {
        self.default_library_package(crate_root)
            .and_then(|package| {
                let kinds = package.manifest.get("lib")?.get("crate-type")?.as_array()?;
                Some(kinds.iter().all(|kind| {
                    kind.as_str()
                        .is_some_and(|kind| matches!(kind, "cdylib" | "staticlib"))
                }))
            })
            .unwrap_or(false)
    }

    /// The package whose library root is `crate_root`, a root-relative
    /// `src/lib.rs`, or `None` without manifest authority, for a moved root,
    /// or for any manifest value it cannot read. A `path` on a `[[test]]`,
    /// `[[bench]]`, `[[example]]` or `[[bin]]` target adds a crate beside the
    /// library and leaves the library's own doc examples alone, and a
    /// `[lib]` table is a target even with `autolib = false`
    /// (#22103).
    fn default_library_package(&self, crate_root: &Path) -> Option<Package> {
        let root = self.root.as_ref()?;
        // Target discovery and doctest settings must describe the same manifest
        // as the feature table, even for a fence without a feature gate.
        let snapshot = crate::analysis::committed_source::current_overlay().is_some();
        if !crate_root.ends_with(Path::new("src").join("lib.rs")) {
            return None;
        }
        let root = lexical(root);
        let crate_root = lexical(&root.join(crate_root));
        let directory = crate_root.parent().and_then(Path::parent)?;
        let (package, _) = nearest_package_snapshot(&root, directory, snapshot)?;
        let autolib_unreadable = package
            .manifest
            .get("package")
            .and_then(|table| table.get("autolib"))
            .is_some_and(|value| value.as_bool().is_none());
        if package.directory != directory
            || autolib_unreadable
            || !is_library_root(&package, &crate_root)
        {
            return None;
        }
        Some(package)
    }

    /// `package`'s `Cargo.toml` as the analysis reads sources: through the
    /// committed-source overlay when one is active, else the worktree file.
    /// `None` when it cannot be read or has no `[package]`.
    fn analyzed_manifest(&self, package: &Package) -> Option<toml::Table> {
        let root = self.root.as_ref()?;
        let relative = below_root(&package.directory, &lexical(root))?;
        let read_root = snapshot_root(root)?;
        let text = read_manifest(&read_root, &read_root.join(relative), true).ok()??;
        let manifest = text.parse::<toml::Table>().ok()?;
        manifest.get("package")?;
        Some(manifest)
    }

    /// The cargo features a plain `cargo test` of the library rooted at
    /// `crate_root` enables: the closure of the manifest's `[features]
    /// default = [..]` over plain feature names (RIPR-SPEC-0279, #12230).
    /// A `dep:name` or weak `name?/feature` entry adds nothing; a plain
    /// `name/feature` entry enables the optional dependency `name`, which
    /// credits `name` only where it is that dependency's implicit feature.
    /// The declared `default` feature itself is enabled. `None` when the
    /// package cannot be read, or its
    /// `default` or a followed feature entry is not an array of strings:
    /// the caller then resolves no feature gate.
    pub(crate) fn default_library_features(
        &self,
        crate_root: &Path,
    ) -> Option<std::collections::BTreeSet<String>> {
        let package = self.default_library_package(crate_root)?;
        self.package_default_features(&package)
    }

    /// The cargo features a plain `cargo test` enables for the package that
    /// owns `file` (root-relative): every target of a package, its test
    /// targets included, is built with the package's default feature
    /// closure (#8780). Whether `file` is compiled at all is the caller's
    /// question. `None` without manifest authority, for a file under no
    /// readable package, or for a feature table this cannot read.
    ///
    /// The owning package is selected where the analyzed sources are read
    /// (the committed-source overlay when one is active), like its feature
    /// table: an uncommitted nested manifest must not hide the analyzed
    /// commit's package, and an uncommitted deletion of one must not hand
    /// the test an outer package's defaults.
    pub(crate) fn default_test_features(
        &self,
        file: &Path,
    ) -> Option<std::collections::BTreeSet<String>> {
        let root = lexical(self.root.as_ref()?);
        let file = lexical(&root.join(file));
        // A member naming `package.workspace = ".."` (regex-syntax) still
        // owns its file and its own default feature closure (#17399).
        let (package, _) = nearest_owning_package_snapshot(&root, file.parent()?, true)?;
        let mut features = self.package_default_features(&package)?;
        if *self.native_host_test_build.get_or_init(|| {
            !crate::analysis::workspace::cargo_configuration_may_select_a_target(&root)
        }) {
            features.insert(crate::analysis::facts::NATIVE_HOST_TEST_BUILD.to_string());
        }
        Some(features)
    }

    /// Cargo features enabled on the library that owns `provider` when a plain
    /// `cargo test` at the analysis root compiles the crate of `consumer`
    /// (root-relative) and links that library. Both files must belong to a
    /// readable package under the root. When they share a package, this is
    /// [`Self::default_test_features`] of `provider`. Otherwise every
    /// test-visible dependency edge from the consumer's package whose `path`
    /// names the provider's directory is read (renames and workspace-inherited
    /// entries included); an optional edge counts only when the consumer's own
    /// default features activate it. The seeds from those edges expand through
    /// the provider's `[features]` table. `None` without manifest authority,
    /// when no such edge exists, or when a seed or feature entry cannot be
    /// read.
    pub(crate) fn library_features_for_test_consumer(
        &self,
        consumer: &Path,
        provider: &Path,
    ) -> Option<BTreeSet<String>> {
        let root = lexical(self.root.as_ref()?);
        let consumer = lexical(&root.join(consumer));
        let provider = lexical(&root.join(provider));
        let (consumer_pkg, consumer_chain) =
            nearest_owning_package_snapshot(&root, consumer.parent()?, true)?;
        let (provider_pkg, _) = nearest_owning_package_snapshot(&root, provider.parent()?, true)?;
        if consumer_pkg.directory == provider_pkg.directory {
            return self.default_test_features(&provider);
        }
        let manifests = ancestor_manifests_snapshot(&root, &consumer_chain, true)?;
        if manifests
            .iter()
            .any(|(_, manifest)| manifest.contains_key("patch") || manifest.contains_key("replace"))
        {
            return None;
        }
        let workspace = nearest_workspace(&manifests);
        let consumer_defaults = self.package_default_features(&consumer_pkg)?;
        let native_host_test_build = *self.native_host_test_build.get_or_init(|| {
            !crate::analysis::workspace::cargo_configuration_may_select_a_target(&root)
        });
        let mut seeds = Vec::new();
        let mut saw_edge = false;
        for table in test_dependency_tables_for_plain_host_test(
            &consumer_pkg.manifest,
            false,
            &consumer_defaults,
            native_host_test_build,
        ) {
            for (key, spec) in table {
                let Some(resolved) = resolved_path_dependency_spec(
                    key,
                    spec,
                    &consumer_pkg.directory,
                    workspace,
                    &provider_pkg,
                ) else {
                    continue;
                };
                saw_edge = true;
                if resolved.optional
                    && !optional_dependency_active(key, &consumer_defaults, &consumer_pkg.manifest)
                {
                    continue;
                }
                if resolved.uses_default_features {
                    seeds.push("default".to_string());
                }
                seeds.extend(resolved.features);
                for entry in consumer_defaults.iter() {
                    if let Some(feature) = consumer_pkg
                        .manifest
                        .get("features")
                        .and_then(|features| features.as_table())
                        .and_then(|table| table.get(entry))
                        .and_then(|entry| entry.as_array())
                    {
                        for member in feature {
                            let member = member.as_str()?;
                            if let Some((dependency, feature)) = member.split_once('/')
                                && dependency.trim_end_matches('?') == key
                            {
                                seeds.push(feature.to_string());
                            }
                        }
                    }
                }
            }
        }
        if !saw_edge {
            return None;
        }
        self.package_features_from_seeds(&provider_pkg, seeds)
    }

    /// Every feature of the package owning `file` (root-relative) that a
    /// plain `cargo test` anywhere in the analyzed tree may enable (#17464):
    /// a superset, so a feature outside it is provably off in that build and
    /// `cfg(not(feature = "x"))` is provably on. Seeded with `default` and
    /// with every feature a manifest in the tree may request of this package
    /// (Cargo unifies features across the packages it builds): the
    /// `features` of any dependency entry, dev and build dependencies and
    /// `[target.*]` tables included, whose `path` names the package (its own
    /// self dev-dependency too), or that inherits a `[workspace.dependencies]`
    /// entry naming it; and `name/feature` or `name?/feature` entries of a
    /// `[features]` list whose `name` is such a dependency. The closure then
    /// follows the package's own `[features]` lists, crediting every entry
    /// it meets (an optional dependency's implicit feature included).
    ///
    /// `None` (nothing is provably off) without manifest authority; for a
    /// package naming `package.workspace`, a build script (which may emit
    /// any `cfg`), or a `.cargo/config` between the package and the root
    /// (which may pass `--cfg` through `rustflags`); when the manifest
    /// inventory is not complete (a symlink, a committed manifest missing on
    /// disk, an unreadable or unparsable manifest); when any manifest has a
    /// `[patch]` or `[replace]`; or when a dependency `path` leaves the
    /// listed manifests (a package outside the tree may enable features
    /// too). Command-line `--features`, `--all-features` and `RUSTFLAGS` are
    /// outside the default build this answers for.
    pub(crate) fn features_possibly_enabled(&self, file: &Path) -> Option<BTreeSet<String>> {
        let directory = lexical(file.parent()?);
        if let Ok(memo) = self.possible_features.lock()
            && let Some(known) = memo.get(&directory)
        {
            return known.clone();
        }
        let computed = self.compute_features_possibly_enabled(file);
        if let Ok(mut memo) = self.possible_features.lock() {
            memo.insert(directory, computed.clone());
        }
        computed
    }

    fn compute_features_possibly_enabled(&self, file: &Path) -> Option<BTreeSet<String>> {
        let root = lexical(self.root.as_ref()?);
        let file = lexical(&root.join(file));
        let (package, chain) = nearest_package_snapshot(&root, file.parent()?, true)?;
        let read_root = snapshot_root(&root)?;
        let owner = below_root(&package.directory, &root)?.to_path_buf();
        let package_table = package.manifest.get("package")?.as_table()?;
        if package_table
            .get("build")
            .is_some_and(|build| build.as_bool() != Some(false))
        {
            return None;
        }
        if package_table.get("build").is_none() {
            match crate::analysis::committed_source::read_source_bytes(
                &read_root,
                &owner.join("build.rs"),
            ) {
                Ok(None) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                _ => return None,
            }
        }
        let package_index = chain.iter().position(|dir| *dir == package.directory)?;
        for directory in chain.iter().skip(package_index) {
            for name in ["config", "config.toml"] {
                let config = directory.join(".cargo").join(name);
                match crate::analysis::committed_source::entry_kind_at(&config) {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    _ => return None,
                }
            }
        }
        let manifests = self
            .tree_manifests
            .get_or_init(|| read_tree_manifests(&read_root).map(Arc::new))
            .clone()?;
        let manifests = manifests.as_slice();
        let listed: BTreeSet<PathBuf> = manifests.iter().map(|(dir, _)| dir.clone()).collect();
        if !listed.contains(&owner) {
            return None;
        }
        // A dependency `path` relative to its manifest's directory, as a
        // listed manifest directory; `None` when it leaves the listing.
        let resolve = |directory: &Path, spec: &toml::Value| -> Option<Option<PathBuf>> {
            let Some(path) = spec.as_table().and_then(|spec| spec.get("path")) else {
                return Some(None);
            };
            let target = lexical(&directory.join(path.as_str()?));
            listed.contains(&target).then_some(Some(target))
        };
        let string_items = |value: Option<&toml::Value>| -> Option<Vec<String>> {
            let Some(value) = value else {
                return Some(Vec::new());
            };
            value
                .as_array()?
                .iter()
                .map(|item| item.as_str().map(str::to_string))
                .collect()
        };
        let mut seeds = vec!["default".to_string()];
        // `[workspace.dependencies]` keys naming the package.
        let mut inherited = BTreeSet::new();
        for (directory, manifest) in manifests {
            if manifest.contains_key("patch") || manifest.contains_key("replace") {
                return None;
            }
            let Some(workspace) = manifest.get("workspace") else {
                continue;
            };
            let workspace = workspace.as_table()?;
            if workspace.contains_key("patch") || workspace.contains_key("replace") {
                return None;
            }
            let Some(dependencies) = workspace.get("dependencies") else {
                continue;
            };
            for (key, spec) in dependencies.as_table()? {
                if resolve(directory, spec)?.as_ref() == Some(&owner) {
                    inherited.insert(key.clone());
                    seeds.extend(string_items(spec.get("features"))?);
                }
            }
        }
        for (directory, manifest) in manifests {
            let mut naming = BTreeSet::new();
            for table in all_dependency_tables(manifest) {
                for (key, spec) in table {
                    let names_owner = resolve(directory, spec)?.as_ref() == Some(&owner)
                        || (inherited.contains(key)
                            && spec
                                .as_table()
                                .and_then(|spec| spec.get("workspace"))
                                .and_then(toml::Value::as_bool)
                                == Some(true));
                    if names_owner {
                        naming.insert(key.clone());
                        seeds.extend(string_items(spec.get("features"))?);
                    }
                }
            }
            let Some(features) = manifest.get("features") else {
                continue;
            };
            for entries in features.as_table()?.values() {
                for entry in string_items(Some(entries))? {
                    if let Some((dependency, feature)) = entry.split_once('/')
                        && naming.contains(dependency.trim_end_matches('?'))
                    {
                        seeds.push(feature.to_string());
                    }
                }
            }
        }
        let own = manifests
            .iter()
            .find(|(directory, _)| *directory == owner)
            .map(|(_, manifest)| manifest)?;
        let table = match own.get("features") {
            Some(table) => Some(table.as_table()?),
            None => None,
        };
        let mut enabled = BTreeSet::new();
        while let Some(name) = seeds.pop() {
            let name = name
                .strip_prefix("dep:")
                .unwrap_or(&name)
                .trim_end_matches('?')
                .to_string();
            // `name/feature` enables (at most) the optional dependency `name`.
            let name = match name.split_once('/') {
                Some((dependency, _)) => dependency.to_string(),
                None => name,
            };
            if !enabled.insert(name.clone()) {
                continue;
            }
            if let Some(entries) = table.and_then(|table| table.get(&name)) {
                seeds.extend(string_items(Some(entries))?);
            }
        }
        Some(enabled)
    }

    /// The closure of `package`'s `[features] default = [..]`; see
    /// [`Self::default_library_features`] for the rule.
    fn package_default_features(
        &self,
        package: &Package,
    ) -> Option<std::collections::BTreeSet<String>> {
        self.package_features_from_seeds(package, vec!["default".to_string()])
    }

    fn package_features_from_seeds(
        &self,
        package: &Package,
        seeds: Vec<String>,
    ) -> Option<std::collections::BTreeSet<String>> {
        // Read the feature table where the analyzed sources are read, so a dirty
        // manifest cannot add a default feature the analyzed commit lacks (#12368).
        let manifest = self.analyzed_manifest(package)?;
        let Some(table) = manifest.get("features") else {
            return Some(std::collections::BTreeSet::new());
        };
        let table = table.as_table()?;
        // `visited` bounds the walk so a list that names `default`
        // (directly or through a cycle) terminates; `enabled` is what the
        // walk credits, which includes a declared `default` feature.
        let implicit = implicit_dependency_features(&manifest, table);
        let mut enabled = std::collections::BTreeSet::new();
        let mut visited = std::collections::BTreeSet::new();
        let mut pending = seeds;
        while let Some(name) = pending.pop() {
            if !visited.insert(name.clone()) {
                continue;
            }
            // A name with no `[features]` entry is credited only as an
            // optional dependency's implicit feature (Cargo has no other
            // such feature, and drops the implicit one once any feature
            // list spells `dep:name`); it walks no further.
            let Some(entry) = table.get(&name) else {
                if implicit.contains(&name) {
                    enabled.insert(name);
                }
                continue;
            };
            enabled.insert(name.clone());
            for member in entry.as_array()? {
                let member = member.as_str()?;
                if member.starts_with("dep:") {
                    continue;
                }
                // `name/feature` enables the optional dependency `name`
                // (and so its implicit feature, if it has one); the weak
                // `name?/feature` enables nothing by itself.
                if let Some((dependency, _)) = member.split_once('/') {
                    if !dependency.ends_with('?') && implicit.contains(dependency) {
                        enabled.insert(dependency.to_string());
                    }
                    continue;
                }
                if !visited.contains(member) {
                    pending.push(member.to_string());
                }
            }
        }
        Some(enabled)
    }
}

impl MemberCrates {
    /// Whether `file` (root-relative) is a module of the library of a
    /// proc-macro package (`[lib] proc-macro = true`). Tests reach such code
    /// only through derive/attribute expansion, which ripr does not follow.
    ///
    /// Only library code qualifies: the file must sit under the library's
    /// source directory (`src/`, or the parent of `[lib] path`) and must not
    /// be a build script, `src/main.rs`, `src/bin/**`, or the file or
    /// directory of any explicit `[[bin]]`/`[[example]]`/`[[test]]`/
    /// `[[bench]]` target; `tests/`, `benches/` and `examples/` fall outside
    /// the library directory. The manifest is read through the committed
    /// source overlay, so a dirty `Cargo.toml` cannot change a committed-
    /// history finding. A missing, unreadable or virtual manifest, or
    /// absent manifest authority, answers no (fail closed).
    pub(crate) fn is_proc_macro_library_file(&self, file: &Path) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        let root = lexical(root);
        let file_abs = lexical(&root.join(file));
        let Some(directory) = file_abs.parent() else {
            return false;
        };
        let Some((package, manifest)) =
            committed_package(self.root.as_deref().unwrap_or(&root), &root, directory)
        else {
            return false;
        };
        let lib = manifest.get("lib");
        let proc_macro = lib
            .and_then(|lib| lib.get("proc-macro").or_else(|| lib.get("proc_macro")))
            .and_then(toml::Value::as_bool)
            == Some(true);
        if !proc_macro {
            return false;
        }
        let lib_dir = lib
            .and_then(|lib| lib.get("path"))
            .and_then(toml::Value::as_str)
            .map_or_else(
                || package.join("src"),
                |path| {
                    lexical(&package.join(path))
                        .parent()
                        .map_or_else(|| package.join("src"), Path::to_path_buf)
                },
            );
        if !file_abs.starts_with(&lib_dir) {
            return false;
        }
        let relative = |path: &str| lexical(&package.join(path));
        // `[lib] path` may sit in the package root, making the library
        // directory an ancestor of these target directories.
        if file_abs == relative("src/main.rs")
            || file_abs.starts_with(relative("src/bin"))
            || file_abs == relative("build.rs")
            || ["tests", "benches", "examples", "target"]
                .iter()
                .any(|dir| file_abs.starts_with(relative(dir)))
        {
            return false;
        }
        if let Some(build) = manifest
            .get("package")
            .and_then(|package| package.get("build"))
            .and_then(toml::Value::as_str)
            && file_abs == relative(build)
        {
            return false;
        }
        for kind in ["bin", "example", "test", "bench"] {
            let Some(targets) = manifest.get(kind).and_then(toml::Value::as_array) else {
                continue;
            };
            for target in targets {
                let Some(path) = target.get("path").and_then(toml::Value::as_str) else {
                    continue;
                };
                let target_path = relative(path);
                let target_dir = target_path.parent().map(Path::to_path_buf);
                if file_abs == target_path
                    || target_dir
                        .as_ref()
                        .is_some_and(|dir| *dir != lib_dir && file_abs.starts_with(dir))
                {
                    return false;
                }
            }
        }
        true
    }

    /// Whether `file` (root-relative) is the entry file of an explicit
    /// `[[bin]]`, `[[example]]`, `[[test]]` or `[[bench]]` target whose
    /// `path` the nearest package manifest names (#11123). Such a file roots
    /// a crate of its own, so a module tree rooted there is not part of any
    /// other target's crate. It says nothing about a file the manifest does
    /// not name: an undeclared orphan stays unplaced. The manifest is read
    /// through the committed-source overlay; a missing, unreadable or
    /// virtual manifest, or absent manifest authority, answers no.
    pub(crate) fn is_declared_target_entry(&self, file: &Path) -> bool {
        if let Ok(memo) = self.declared_target_entries.lock()
            && let Some(answer) = memo.get(file)
        {
            return *answer;
        }
        let answer = self.is_declared_entry_of(file, &["bin", "example", "test", "bench"]);
        if let Ok(mut memo) = self.declared_target_entries.lock() {
            memo.insert(file.to_path_buf(), answer);
        }
        answer
    }

    /// [`Self::is_declared_target_entry`] for `[[test]]` targets only: the
    /// file roots an integration-test crate Cargo builds for `cargo test`
    /// although it sits outside `tests/` (#15332).
    /// Only an entry `cargo test` builds and runs through libtest counts: an
    /// entry spelling `test = false`, `harness = false` or any
    /// `required-features` answers no, without consulting Cargo metadata.
    /// `root_package_only` further requires the declaring manifest to be the
    /// analysis root's own package: a member or nested package's entry has
    /// no package prefix of its own in the path-shape keys, so it must never
    /// read as the root package's integration test (#15332 review).
    pub(crate) fn is_declared_test_target_entry(
        &self,
        file: &Path,
        root_package_only: bool,
    ) -> bool {
        self.is_declared_entry_matching(file, &["test"], root_package_only, |target| {
            target.get("test").and_then(toml::Value::as_bool) != Some(false)
                && target.get("harness").and_then(toml::Value::as_bool) != Some(false)
                && target.get("required-features").is_none()
        })
    }

    /// Whether `file` (root-relative) is a `[[test]]` target entry
    /// ([`Self::is_declared_test_target_entry`], any package) that roots no
    /// other Cargo target (#15910). The nearest package manifest must not
    /// also name the file as its `[lib]`, a `[[bin]]`, `[[example]]` or
    /// `[[bench]]` `path`, or its build script, so a manifest can never turn
    /// production code into a test file by declaring it twice.
    pub(crate) fn is_declared_test_only_entry(&self, file: &Path) -> bool {
        if let Ok(memo) = self.declared_test_only_entries.lock()
            && let Some(answer) = memo.get(file)
        {
            return *answer;
        }
        let answer = self.is_declared_test_target_entry(file, false)
            && !self.is_declared_entry_of(file, &["bin", "example", "bench"])
            && !self.is_library_or_build_script_entry(file);
        if let Ok(mut memo) = self.declared_test_only_entries.lock() {
            memo.insert(file.to_path_buf(), answer);
        }
        answer
    }

    /// Whether the nearest package manifest names `file` as its `[lib]
    /// path` or its build script (`package.build`, or the default
    /// `build.rs`). A manifest that cannot be read answers yes, so the
    /// caller's exclusion fails closed.
    fn is_library_or_build_script_entry(&self, file: &Path) -> bool {
        let Some(root) = &self.root else {
            return true;
        };
        let root = lexical(root);
        let file_abs = lexical(&root.join(file));
        let Some((package, manifest)) = file_abs.parent().and_then(|directory| {
            committed_package(self.root.as_deref().unwrap_or(&root), &root, directory)
        }) else {
            return true;
        };
        let names = |path: &str| lexical(&package.join(path)) == file_abs;
        let library = manifest
            .get("lib")
            .and_then(|lib| lib.get("path"))
            .and_then(toml::Value::as_str)
            .is_some_and(names);
        let build_script = match manifest
            .get("package")
            .and_then(|package| package.get("build"))
        {
            Some(toml::Value::String(path)) => names(path),
            Some(toml::Value::Boolean(false)) => false,
            _ => names("build.rs"),
        };
        library || build_script
    }

    /// Whether `file` (root-relative, directly beside `bin_root`) can only be
    /// a module of the explicit `[[bin]]` target rooted at `bin_root` (#19001).
    /// The nearest package manifest turns `autobins` off, so Cargo discovers
    /// no `src/bin/*.rs` root of its own, and names `file` as no target path,
    /// library or build script. Any unreadable manifest answers no.
    pub(crate) fn is_flat_bin_module_of(&self, file: &Path, bin_root: &Path) -> bool {
        let Some(read_root) = &self.root else {
            return false;
        };
        let root = lexical(read_root);
        let file_abs = lexical(&root.join(file));
        if file.parent() != bin_root.parent()
            || !self.is_declared_entry_of(bin_root, &["bin"])
            || self.is_declared_entry_of(file, &["bin", "example", "test", "bench"])
            || self.is_library_or_build_script_entry(file)
        {
            return false;
        }
        file_abs
            .parent()
            .and_then(|directory| committed_package(read_root, &root, directory))
            .is_some_and(|(_, manifest)| {
                let autobins_off = manifest
                    .get("package")
                    .and_then(|package| package.get("autobins"))
                    .and_then(toml::Value::as_bool)
                    == Some(false);
                // A `[[bin]]` with no `path` whose name is the file's stem
                // makes Cargo root a target at `src/bin/<name>.rs` too.
                let stem = file.file_stem().and_then(|stem| stem.to_str());
                let inferred_bin_root = manifest
                    .get("bin")
                    .and_then(toml::Value::as_array)
                    .is_some_and(|targets| {
                        targets.iter().any(|target| {
                            target.get("path").is_none()
                                && target.get("name").and_then(toml::Value::as_str) == stem
                        })
                    });
                autobins_off && !inferred_bin_root
            })
    }

    fn is_declared_entry_of(&self, file: &Path, kinds: &[&str]) -> bool {
        self.is_declared_entry_matching(file, kinds, false, |_| true)
    }

    fn is_declared_entry_matching(
        &self,
        file: &Path,
        kinds: &[&str],
        root_package_only: bool,
        admits: impl Fn(&toml::Value) -> bool,
    ) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        let root = lexical(root);
        let file_abs = lexical(&root.join(file));
        let Some(directory) = file_abs.parent() else {
            return false;
        };
        let Some((package, manifest)) =
            committed_package(self.root.as_deref().unwrap_or(&root), &root, directory)
        else {
            return false;
        };
        if root_package_only && package != root {
            return false;
        }
        kinds.iter().any(|kind| {
            manifest
                .get(*kind)
                .and_then(toml::Value::as_array)
                .is_some_and(|targets| {
                    targets.iter().any(|target| {
                        target
                            .get("path")
                            .and_then(toml::Value::as_str)
                            .is_some_and(|path| lexical(&package.join(path)) == file_abs)
                            && admits(target)
                    })
                })
        })
    }
}

/// Most manifest text, in bytes, [`parse_manifest`] keeps. A manifest may be
/// up to 2 MiB, so a count alone would not bound memory; past this budget the
/// memo is cleared rather than grown, so a long-lived process stays bounded.
const PARSED_MANIFEST_MEMO_BYTES: usize = 8 * 1024 * 1024;

/// `text` parsed as a TOML table, or `None` when it does not parse.
///
/// Target placement asks the nearest manifest about every indexed file, once
/// per owner crate root, and a workspace root manifest can declare hundreds
/// of `[[example]]` targets (bevy's is 168 KB), so parsing it per question
/// dominated `ripr check` there (#17444). The memo is keyed by the exact
/// text, so a worktree read and a committed read of different bytes never
/// share an answer, and a parse failure is answered the same way every time.
fn parse_manifest(text: &str) -> Option<Arc<toml::Table>> {
    #[derive(Default)]
    struct Memo {
        bytes: usize,
        parsed: std::collections::HashMap<Box<str>, Option<Arc<toml::Table>>>,
    }
    static MEMO: OnceLock<Mutex<Memo>> = OnceLock::new();
    let memo = MEMO.get_or_init(Mutex::default);
    if let Ok(known) = memo.lock()
        && let Some(answer) = known.parsed.get(text)
    {
        return answer.clone();
    }
    let answer = text.parse::<toml::Table>().ok().map(Arc::new);
    if text.len() <= PARSED_MANIFEST_MEMO_BYTES
        && let Ok(mut known) = memo.lock()
    {
        if known.bytes + text.len() > PARSED_MANIFEST_MEMO_BYTES {
            known.parsed.clear();
            known.bytes = 0;
        }
        if known.parsed.insert(text.into(), answer.clone()).is_none() {
            known.bytes += text.len();
        }
    }
    answer
}

/// The nearest package manifest at or above `directory`, read through the
/// committed-source overlay. `None` for a virtual workspace, an unreadable
/// or unparsable manifest, or no manifest below `root`.
fn committed_package(
    read_root: &Path,
    root: &Path,
    directory: &Path,
) -> Option<(PathBuf, Arc<toml::Table>)> {
    for candidate in directory.ancestors() {
        let Some(relative) = below_root(candidate, root) else {
            break;
        };
        let relative = relative.join("Cargo.toml");
        match crate::analysis::committed_source::read_cargo_manifest(read_root, &relative) {
            Ok(Some(bytes)) => {
                let manifest = parse_manifest(&String::from_utf8(bytes).ok()?)?;
                manifest.get("package")?;
                return Some((candidate.to_path_buf(), manifest));
            }
            Ok(None) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    None
}

/// One package manifest: its directory and parsed table.
/// The implicit features Cargo creates for the package's optional
/// dependencies: one per `optional = true` entry of `[dependencies]` and
/// `[build-dependencies]` (target tables included), minus any name some
/// `[features]` list spells as `dep:name`, which turns the implicit feature
/// off. A default-feature name outside this set and the `[features]` table
/// names nothing Cargo would enable, so it is not credited.
fn implicit_dependency_features(
    manifest: &toml::Table,
    features: &toml::Table,
) -> std::collections::BTreeSet<String> {
    const SECTIONS: [&str; 2] = ["dependencies", "build-dependencies"];
    let mut tables: Vec<&toml::Table> = SECTIONS
        .iter()
        .filter_map(|section| manifest.get(*section).and_then(toml::Value::as_table))
        .collect();
    if let Some(targets) = manifest.get("target").and_then(toml::Value::as_table) {
        for target in targets.values().filter_map(toml::Value::as_table) {
            tables.extend(
                SECTIONS
                    .iter()
                    .filter_map(|section| target.get(*section).and_then(toml::Value::as_table)),
            );
        }
    }
    let mut names: std::collections::BTreeSet<String> = tables
        .into_iter()
        .flat_map(|table| table.iter())
        .filter(|(_, spec)| {
            spec.as_table()
                .and_then(|spec| spec.get("optional"))
                .and_then(toml::Value::as_bool)
                == Some(true)
        })
        .map(|(name, _)| name.clone())
        .collect();
    for entries in features.values().filter_map(toml::Value::as_array) {
        for entry in entries.iter().filter_map(toml::Value::as_str) {
            if let Some(suppressed) = entry.strip_prefix("dep:") {
                names.remove(suppressed);
            }
        }
    }
    names
}

struct Package {
    directory: PathBuf,
    manifest: Arc<toml::Table>,
}

impl Package {
    fn name(&self) -> Option<&str> {
        self.manifest.get("package")?.get("name")?.as_str()
    }

    /// The library's crate identifier: `[lib] name`, else the package name.
    fn library_identifier(&self) -> Option<String> {
        let lib = self
            .manifest
            .get("lib")
            .and_then(|lib| lib.get("name"))
            .and_then(toml::Value::as_str);
        lib.or_else(|| self.name()).map(normalized)
    }
}

fn resolve(
    root: &Path,
    test_dir: &Path,
    owner_dir: &Path,
    owner_root: &Path,
    snapshot: bool,
    library_edge: bool,
) -> Option<Vec<String>> {
    let (owner, owner_chain) = nearest_package_snapshot(root, owner_dir, snapshot)?;
    let (test, test_chain) = nearest_package_snapshot(root, test_dir, snapshot)?;
    let owner_name = owner.name()?;
    let library = owner.library_identifier()?;
    if !is_library_root(&owner, owner_root) {
        return None;
    }
    // Cargo configuration and manifests between either file and the root can
    // substitute the owner's package under a name Rust source never shows.
    let mentions = [normalized(owner_name), library.clone()];
    if snapshot
        && owner_chain
            .iter()
            .chain(&test_chain)
            .any(|directory| cargo_config_is_irregular(root, directory))
    {
        return None;
    }
    if owner_chain
        .iter()
        .chain(&test_chain)
        .any(|directory| mentions.iter().any(|name| config_mentions(directory, name)))
    {
        return None;
    }
    if test.directory == owner.directory {
        // A library edge is a dependency between two packages; the same
        // package needs no edge and is not this question (#11401).
        if library_edge {
            return None;
        }
        // A dependency keyed by the library's own name would shadow it,
        // unless the entry is the package itself: a package lists itself
        // among its dev-dependencies to turn its own features on for its
        // tests, and the name still means this library. A `[patch]` cannot
        // redirect such an entry, because it is a path and not a registry
        // dependency.
        let same_name: Vec<_> = test_dependency_tables(&test.manifest, false)
            .into_iter()
            .flatten()
            .filter(|(key, _)| normalized(key) == library)
            .collect();
        if same_name.is_empty() {
            return Some(vec![library]);
        }
        let manifests = ancestor_manifests_snapshot(root, &test_chain, snapshot)?;
        let workspace = nearest_workspace(&manifests);
        let itself = same_name.into_iter().all(|(key, spec)| {
            import_name(
                key,
                spec,
                &test.directory,
                workspace,
                &owner,
                owner_name,
                &library,
            )
            .is_some_and(|name| name == library)
        });
        return itself.then(|| vec![library]);
    }
    let manifests = ancestor_manifests_snapshot(root, &test_chain, snapshot)?;
    if manifests
        .iter()
        .any(|(_, manifest)| mentions.iter().any(|name| patches(manifest, name)))
    {
        return None;
    }
    let workspace = nearest_workspace(&manifests);
    let mut names = Vec::new();
    // Crate names some entry binds to another package. Target tables are
    // read without their predicates, so a name bound to the owner on one
    // target and elsewhere on another is ambiguous and admitted nowhere.
    let mut elsewhere = Vec::new();
    for table in test_dependency_tables(&test.manifest, library_edge) {
        for (key, spec) in table {
            match import_name(
                key,
                spec,
                &test.directory,
                workspace,
                &owner,
                owner_name,
                &library,
            ) {
                Some(name) => names.push(name),
                None => elsewhere.push(normalized(key)),
            }
        }
    }
    names.retain(|name| !elsewhere.contains(name));
    names.sort();
    names.dedup();
    Some(names)
}

/// The nearest `[workspace]` table and the directory of its manifest.
fn nearest_workspace(manifests: &[(PathBuf, Arc<toml::Table>)]) -> Option<(&Path, &toml::Table)> {
    manifests.iter().find_map(|(directory, manifest)| {
        manifest
            .get("workspace")
            .and_then(toml::Value::as_table)
            .map(|workspace| (directory.as_path(), workspace))
    })
}

/// [`MemberCrates::foreign_dependency_names`] for a source directory,
/// uncached. Manifests are read where the analyzed sources are read, so an
/// uncommitted dependency edit cannot reclassify a committed-source call.
fn foreign_dependency_names_in(root: &Path, directory: &Path) -> Option<ForeignDependencies> {
    let (package, chain) = nearest_package_snapshot(root, directory, true)?;
    let manifests = ancestor_manifests_snapshot(root, &chain, true)?;
    let workspace = manifests.iter().find_map(|(_, manifest)| {
        manifest
            .get("workspace")
            .and_then(toml::Value::as_table)
            .and_then(|workspace| workspace.get("dependencies"))
            .and_then(toml::Value::as_table)
    });
    // `Some(true)`: a registry or git entry. `Some(false)`: a path entry.
    let is_foreign = |spec: &toml::Value| match spec {
        toml::Value::String(_) => Some(true),
        toml::Value::Table(spec) if spec.contains_key("path") => Some(false),
        toml::Value::Table(spec) => ["version", "git", "registry"]
            .iter()
            .any(|field| spec.contains_key(*field))
            .then_some(true),
        _ => None,
    };
    // The entry a key resolves to: its own, or the workspace's when it
    // inherits.
    let effective = |key: &str, spec: &'_ toml::Value| -> Option<toml::Value> {
        let inherits = spec
            .as_table()
            .is_some_and(|spec| spec.get("workspace").and_then(toml::Value::as_bool) == Some(true));
        if inherits {
            workspace.and_then(|workspace| workspace.get(key)).cloned()
        } else {
            Some(spec.clone())
        }
    };
    // Every name the manifest binds, whatever it binds it to. `std`, `core`
    // and `alloc` are the sysroot crates only while none of these takes the
    // name.
    let mut declared: BTreeSet<String> = all_dependency_tables(&package.manifest)
        .into_iter()
        .flat_map(|table| table.keys())
        .map(|key| normalized(key))
        .collect();
    declared.extend(package.library_identifier());
    declared.extend(package.name().map(normalized));
    // Positive evidence comes only from tables a test target sees: a
    // `[build-dependencies]` entry names a crate for the build script alone.
    // `foreign` maps each import name to the package names a patch may use.
    let mut foreign: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for table in test_dependency_tables(&package.manifest, false) {
        for (key, spec) in table {
            let spec = effective(key, spec);
            if spec.as_ref().and_then(is_foreign) == Some(true) {
                let packages = foreign.entry(normalized(key)).or_default();
                packages.insert(normalized(key));
                packages.extend(
                    spec.as_ref()
                        .and_then(|spec| spec.get("package"))
                        .and_then(toml::Value::as_str)
                        .map(normalized),
                );
            }
        }
    }
    let mut elsewhere = BTreeSet::new();
    for table in all_dependency_tables(&package.manifest) {
        for (key, spec) in table {
            if effective(key, spec).as_ref().and_then(is_foreign) != Some(true) {
                elsewhere.insert(normalized(key));
            }
        }
    }
    elsewhere.extend(package.library_identifier());
    // A registry crate may re-export a package some `[patch]` redirects to
    // a workspace file, so no registry name is settled while any manifest
    // up to the root patches anything.
    let patches_anything = manifests.iter().any(|(_, manifest)| {
        manifest
            .get("patch")
            .and_then(toml::Value::as_table)
            .is_some_and(|sources| !sources.is_empty())
    });
    let foreign = foreign
        .into_iter()
        .filter(|(name, packages)| {
            !patches_anything
                && !elsewhere.contains(name)
                && !packages.iter().any(|package| {
                    manifests
                        .iter()
                        .any(|(_, manifest)| patches(manifest, package))
                        || chain
                            .iter()
                            .any(|directory| config_mentions(directory, package))
                })
        })
        .map(|(name, _)| name)
        .collect();
    let extern_prelude_paths = extern_prelude_paths(&package.manifest, &manifests);
    Some(ForeignDependencies {
        foreign,
        declared,
        extern_prelude_paths,
    })
}

/// Whether every target of the package with `manifest` is edition 2018 or
/// later, so a leading `::` starts in the extern prelude (#16078). The
/// edition is the package's own or, with `edition.workspace = true`, the
/// workspace's `[workspace.package]` one among `manifests`. A missing
/// edition is 2015; an unknown one, or any target that sets its own
/// edition, answers `false`.
fn extern_prelude_paths(manifest: &toml::Table, manifests: &[(PathBuf, Arc<toml::Table>)]) -> bool {
    let edition = manifest
        .get("package")
        .and_then(|package| package.get("edition"));
    let edition = match edition {
        Some(toml::Value::Table(spec))
            if spec.get("workspace").and_then(toml::Value::as_bool) == Some(true) =>
        {
            manifests.iter().find_map(|(_, manifest)| {
                manifest
                    .get("workspace")?
                    .get("package")?
                    .get("edition")?
                    .as_str()
            })
        }
        Some(edition) => edition.as_str(),
        None => None,
    };
    let target_sets_edition = ["lib", "bin", "test", "bench", "example"]
        .iter()
        .filter_map(|kind| manifest.get(*kind))
        .flat_map(|targets| match targets {
            toml::Value::Array(targets) => targets.iter().collect::<Vec<_>>(),
            target => vec![target],
        })
        .any(|target| target.get("edition").is_some());
    matches!(edition, Some("2018" | "2021" | "2024")) && !target_sets_edition
}

/// The import name a dependency entry gives the owner's library, when the
/// entry is a path dependency on the owner's package.
fn import_name(
    key: &str,
    spec: &toml::Value,
    test_directory: &Path,
    workspace: Option<(&Path, &toml::Table)>,
    owner: &Package,
    owner_name: &str,
    library: &str,
) -> Option<String> {
    let spec = spec.as_table()?;
    let (source, base) = if spec.get("workspace").and_then(toml::Value::as_bool) == Some(true) {
        // A `package` rename on the inheriting side is not allowed by Cargo;
        // fail closed if one appears.
        if spec.contains_key("package") || spec.contains_key("path") {
            return None;
        }
        let (directory, workspace) = workspace?;
        let inherited = workspace
            .get("dependencies")
            .and_then(toml::Value::as_table)?
            .get(key)?
            .as_table()?;
        (inherited, directory)
    } else {
        (spec, test_directory)
    };
    let path = source.get("path")?.as_str()?;
    if source.contains_key("git") || source.contains_key("registry") {
        return None;
    }
    if lexical(&base.join(path)) != owner.directory {
        return None;
    }
    match source.get("package").map(toml::Value::as_str) {
        Some(Some(package)) if normalized(package) == normalized(owner_name) => {
            Some(normalized(key))
        }
        Some(_) => None,
        None if normalized(key) == normalized(owner_name) => Some(library.to_string()),
        None => None,
    }
}

/// [`MemberCrates::custom_lib_path_root_of`] for a source directory, uncached.
fn custom_lib_path_root_in(root: &Path, directory: &Path) -> Option<CustomLibRoot> {
    // Read the manifest where the analyzed sources are read, so a dirty
    // `[lib] path` cannot move a committed-source root.
    let (package, _) = nearest_package_snapshot(root, directory, true)?;
    let declared = match package.manifest.get("lib").and_then(|lib| lib.get("path")) {
        Some(path) => lexical(Path::new(path.as_str()?)),
        None => {
            let autolib_off = package
                .manifest
                .get("package")
                .and_then(|table| table.get("autolib"))
                .and_then(toml::Value::as_bool)
                == Some(false);
            if autolib_off && !package.manifest.contains_key("lib") {
                return None;
            }
            Path::new("src").join("lib.rs")
        }
    };
    if !declared
        .components()
        .all(|part| matches!(part, std::path::Component::Normal(_)))
    {
        return None;
    }
    let target = package.directory.join(&declared);
    let target_dir = target.parent()?;
    // Git reports a change where a symlink points, while Cargo and rustc name
    // the target by the link (#15909), so read where the path lands. A link
    // that leaves the analysis root, or a path that does not resolve, keeps
    // the declared reading.
    let resolved = |path: &Path| -> Option<PathBuf> {
        let on_disk = |path: &Path| {
            // A relative analysis root reads as empty once made lexical.
            if path.as_os_str().is_empty() {
                Path::new(".").to_path_buf()
            } else {
                path.to_path_buf()
            }
        };
        let canonical_root = std::fs::canonicalize(on_disk(root)).ok()?;
        let relative = std::fs::canonicalize(on_disk(path))
            .ok()?
            .strip_prefix(&canonical_root)
            .ok()?
            .to_path_buf();
        Some(root.join(relative))
    };
    let crate_root = resolved(&target).unwrap_or_else(|| target.clone());
    let module_dir = resolved(target_dir).unwrap_or_else(|| target_dir.to_path_buf());
    let relative = |path: &Path| below_root(path, root).map(Path::to_path_buf);
    let answer = CustomLibRoot {
        package: relative(&package.directory)?,
        crate_root: relative(&crate_root)?,
        module_dir: relative(&module_dir)?,
        declared_root: relative(&target)?,
    };
    let default_dir = answer.package.join("src");
    (answer.crate_root != default_dir.join("lib.rs") || answer.module_dir != default_dir)
        .then_some(answer)
}

/// The nearest package manifest at or above `directory` inside `root`, plus
/// the directories from `directory` up to the root. A nearer manifest
/// without `[package]`, an unreadable or unparsable one, or one naming
/// `package.workspace` answers nothing.
fn nearest_package(root: &Path, directory: &Path) -> Option<(Package, Vec<PathBuf>)> {
    nearest_package_snapshot(root, directory, false)
}

fn nearest_package_snapshot(
    root: &Path,
    directory: &Path,
    snapshot: bool,
) -> Option<(Package, Vec<PathBuf>)> {
    nearest_owning_package_snapshot(root, directory, snapshot)
        .filter(|(package, _)| !names_explicit_workspace(package))
}

/// Whether the package manifest names `package.workspace`, an explicit
/// workspace root that the ancestor walk does not model.
fn names_explicit_workspace(package: &Package) -> bool {
    package
        .manifest
        .get("package")
        .and_then(|package| package.get("workspace"))
        .is_some()
}

/// The nearest package manifest at or above `directory`, like
/// [`nearest_package_snapshot`], but one naming `package.workspace` still
/// answers. The explicit workspace path only says which workspace the
/// package joins; the package that owns a file and its own `[features]`
/// table, which no workspace can inherit, are the same (#17399). Use this
/// only for a question the package's own manifest settles.
fn nearest_owning_package_snapshot(
    root: &Path,
    directory: &Path,
    snapshot: bool,
) -> Option<(Package, Vec<PathBuf>)> {
    let chain: Vec<PathBuf> = directory
        .ancestors()
        .take_while(|candidate| below_root(candidate, root).is_some())
        .map(Path::to_path_buf)
        .collect();
    for candidate in &chain {
        match read_manifest(root, candidate, snapshot) {
            Ok(Some(text)) => {
                let manifest = parse_manifest(&text)?;
                manifest.get("package")?;
                return Some((
                    Package {
                        directory: candidate.clone(),
                        manifest,
                    },
                    chain,
                ));
            }
            Ok(None) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    None
}

/// Every manifest from the first directory of `chain` up to the root.
fn ancestor_manifests(chain: &[PathBuf]) -> Option<Vec<(PathBuf, Arc<toml::Table>)>> {
    ancestor_manifests_snapshot(chain.last()?, chain, false)
}

fn ancestor_manifests_snapshot(
    root: &Path,
    chain: &[PathBuf],
    snapshot: bool,
) -> Option<Vec<(PathBuf, Arc<toml::Table>)>> {
    let mut manifests = Vec::new();
    for directory in chain {
        match read_manifest(root, directory, snapshot) {
            Ok(Some(text)) => manifests.push((directory.clone(), parse_manifest(&text)?)),
            Ok(None) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    Some(manifests)
}

fn snapshot_root(root: &Path) -> Option<PathBuf> {
    (if root.as_os_str().is_empty() {
        Path::new(".")
    } else {
        root
    })
    .canonicalize()
    .ok()
}

fn read_manifest(root: &Path, directory: &Path, snapshot: bool) -> std::io::Result<Option<String>> {
    if !snapshot {
        return crate::bounded_input::read_metadata_toml(directory.join("Cargo.toml")).map(Some);
    }
    let Some(read_root) = snapshot_root(root) else {
        return Err(std::io::Error::other("workspace root unavailable"));
    };
    let relative = below_root(directory, root)
        .ok_or_else(|| std::io::Error::other("manifest directory leaves the workspace root"))?
        .join("Cargo.toml");
    crate::analysis::committed_source::read_cargo_manifest(&read_root, &relative)?
        .map(|bytes| {
            // The committed object is as hostile as the worktree file: bound it
            // before the `toml` lexer multiplies its size (#11563).
            if bytes.len() as u64 > crate::bounded_input::MAX_METADATA_TOML_BYTES {
                return Err(std::io::Error::other(
                    "committed manifest exceeds the metadata TOML byte limit",
                ));
            }
            String::from_utf8(bytes).map_err(std::io::Error::other)
        })
        .transpose()
}

/// Whether the Cargo configuration in `directory` is anything but a regular
/// file or absent, in the analysed snapshot.
fn cargo_config_is_irregular(root: &Path, directory: &Path) -> bool {
    let Some(read_root) = snapshot_root(root) else {
        return true;
    };
    let Some(relative) = below_root(directory, root) else {
        return true;
    };
    let config_dir = relative.join(".cargo");
    if crate::analysis::committed_source::unsupported_head_object(&read_root, &config_dir) {
        return true;
    }
    match std::fs::symlink_metadata(read_root.join(&config_dir)) {
        Ok(metadata) if !metadata.is_dir() => return true,
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return true,
        _ => {}
    }
    ["config", "config.toml"].iter().any(|name| {
        let path = relative.join(".cargo").join(name);
        match crate::analysis::committed_source::lookup(&read_root, &path) {
            crate::analysis::committed_source::CommittedSourceRead::Worktree => {
                match std::fs::symlink_metadata(read_root.join(&path)) {
                    Ok(metadata) => !metadata.is_file(),
                    Err(error) => error.kind() != std::io::ErrorKind::NotFound,
                }
            }
            // `config_mentions` reads the committed text of an edited file, and
            // HEAD has no configuration where the tree has an uncommitted one.
            crate::analysis::committed_source::CommittedSourceRead::AbsentAtHead
            | crate::analysis::committed_source::CommittedSourceRead::Committed(_) => false,
        }
    })
}

/// Whether `owner_root` is the root file of `package`'s library: the file
/// `[lib] path` names, else `src/lib.rs` while `autolib` is on or a `[lib]`
/// table declares the target. A `[lib] path`
/// that is not a plain relative string, or that leaves the package, names no
/// root (RIPR-SPEC-0171 example 5: a custom `[lib] path` is a crate root as
/// much as `src/lib.rs`, and a dependent imports it by the library name).
fn is_library_root(package: &Package, owner_root: &Path) -> bool {
    let manifest = &package.manifest;
    // `autolib = false` disables only the implicit `src/lib.rs` target; a
    // `[lib]` table is still a configured target (Cargo's
    // `normalize_lib` keeps it in both discovery modes).
    let relative = match manifest.get("lib").and_then(|lib| lib.get("path")) {
        None => {
            let autolib_off = manifest
                .get("package")
                .and_then(|package| package.get("autolib"))
                .and_then(toml::Value::as_bool)
                == Some(false);
            // A `[lib]` table alone declares the target at its default path.
            if autolib_off && manifest.get("lib").is_none() {
                return false;
            }
            Path::new("src").join("lib.rs")
        }
        Some(path) => match path.as_str() {
            Some(text) => lexical(Path::new(text)),
            None => return false,
        },
    };
    let stays_inside = relative
        .components()
        .all(|part| matches!(part, std::path::Component::Normal(_)));
    stays_inside && owner_root == package.directory.join(relative)
}

struct ResolvedPathDependency {
    uses_default_features: bool,
    features: Vec<String>,
    optional: bool,
}

fn dependency_default_features(table: &toml::Table) -> Option<bool> {
    match table
        .get("default-features")
        .or_else(|| table.get("default_features"))?
    {
        toml::Value::Boolean(value) => Some(*value),
        _ => None,
    }
}

fn dependency_feature_list(value: Option<&toml::Value>) -> Option<Vec<String>> {
    match value {
        None => Some(Vec::new()),
        Some(toml::Value::Array(items)) => items
            .iter()
            .map(|item| item.as_str().map(str::to_string))
            .collect::<Option<_>>(),
        _ => None,
    }
}

fn resolved_path_dependency_spec(
    key: &str,
    spec: &toml::Value,
    consumer_directory: &Path,
    workspace: Option<(&Path, &toml::Table)>,
    provider: &Package,
) -> Option<ResolvedPathDependency> {
    let spec = spec.as_table()?;
    let owner_name = provider.name()?;
    let inherits_workspace = spec.get("workspace").and_then(toml::Value::as_bool) == Some(true);
    let (source, base) = if inherits_workspace {
        if spec.contains_key("package") || spec.contains_key("path") {
            return None;
        }
        let (directory, workspace) = workspace?;
        let inherited = workspace
            .get("dependencies")
            .and_then(toml::Value::as_table)?
            .get(key)?
            .as_table()?;
        (inherited, directory)
    } else {
        (spec, consumer_directory)
    };
    if source.contains_key("git") || source.contains_key("registry") {
        return None;
    }
    let path = source.get("path")?.as_str()?;
    if lexical(&base.join(path)) != provider.directory {
        return None;
    }
    match source.get("package").map(toml::Value::as_str) {
        Some(Some(package)) if normalized(package) == normalized(owner_name) => {}
        Some(_) => return None,
        None if normalized(key) == normalized(owner_name) => {}
        None => return None,
    }
    let uses_default_features = match (
        dependency_default_features(spec),
        inherits_workspace
            .then(|| dependency_default_features(source))
            .flatten(),
    ) {
        (Some(false), _) | (None, Some(false)) => false,
        (Some(true), _) | (None, Some(true)) => true,
        (None, None) => true,
    };
    let optional = spec.get("optional").and_then(toml::Value::as_bool) == Some(true);
    let mut features = dependency_feature_list(source.get("features"))?;
    if inherits_workspace {
        for feature in dependency_feature_list(spec.get("features"))? {
            if !features.contains(&feature) {
                features.push(feature);
            }
        }
    }
    Some(ResolvedPathDependency {
        uses_default_features,
        features,
        optional,
    })
}

fn optional_dependency_active(
    key: &str,
    consumer_defaults: &BTreeSet<String>,
    consumer_manifest: &toml::Table,
) -> bool {
    let key = normalized(key);
    if consumer_defaults.contains(&key) {
        return true;
    }
    let Some(features) = consumer_manifest
        .get("features")
        .and_then(toml::Value::as_table)
    else {
        return false;
    };
    consumer_defaults.iter().any(|feature| {
        features
            .get(feature)
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(toml::Value::as_str)
            .any(|entry| {
                if let Some((dependency, _)) = entry.split_once('/')
                    && !dependency.ends_with('?')
                    && normalized(dependency) == key
                {
                    return true;
                }
                entry
                    .strip_prefix("dep:")
                    .is_some_and(|dependency| normalized(dependency) == key)
            })
    })
}

fn test_dependency_tables(manifest: &toml::Table, library_edge: bool) -> Vec<&toml::Table> {
    let tables = if library_edge {
        LIBRARY_DEPENDENCY_TABLES
    } else {
        TEST_DEPENDENCY_TABLES
    };
    let direct = tables
        .iter()
        .filter_map(|name| manifest.get(*name).and_then(toml::Value::as_table));
    let targets = manifest
        .get("target")
        .and_then(toml::Value::as_table)
        .into_iter()
        .flat_map(|targets| targets.values())
        .filter_map(toml::Value::as_table)
        .flat_map(|target| {
            tables
                .iter()
                .filter_map(|name| target.get(*name).and_then(toml::Value::as_table))
        });
    direct.chain(targets).collect()
}

/// Like [`test_dependency_tables`], but `[target.*]` dependency tables are
/// included only when their key is active for a plain host `cargo test`
/// (#21894).
fn test_dependency_tables_for_plain_host_test<'a>(
    manifest: &'a toml::Table,
    library_edge: bool,
    consumer_defaults: &BTreeSet<String>,
    native_host_test_build: bool,
) -> Vec<&'a toml::Table> {
    let tables = if library_edge {
        LIBRARY_DEPENDENCY_TABLES
    } else {
        TEST_DEPENDENCY_TABLES
    };
    let mut out: Vec<&toml::Table> = tables
        .iter()
        .filter_map(|name| manifest.get(*name).and_then(toml::Value::as_table))
        .collect();
    let Some(target_section) = manifest.get("target").and_then(toml::Value::as_table) else {
        return out;
    };
    for (key, target) in target_section {
        let Some(target) = target.as_table() else {
            continue;
        };
        if !manifest_target_key_active_for_plain_host_test(
            key,
            consumer_defaults,
            native_host_test_build,
        ) {
            continue;
        }
        for name in tables {
            if let Some(table) = target.get(*name).and_then(toml::Value::as_table) {
                out.push(table);
            }
        }
    }
    out
}

pub(in crate::analysis) fn manifest_target_key_active_for_plain_host_test(
    key: &str,
    consumer_defaults: &BTreeSet<String>,
    native_host_test_build: bool,
) -> bool {
    if let Some(predicate) = key
        .strip_prefix("cfg(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        return super::doctests::cargo_target_cfg_predicate_is_active(
            predicate,
            consumer_defaults,
            native_host_test_build,
        );
    }
    native_host_test_build && host_target_triple_key_matches(key)
}

fn host_target_triple_key_matches(key: &str) -> bool {
    if cfg!(all(
        target_arch = "x86_64",
        target_os = "linux",
        target_env = "gnu"
    )) {
        return key == "x86_64-unknown-linux-gnu";
    }
    if cfg!(all(
        target_arch = "x86_64",
        target_os = "linux",
        target_env = "musl"
    )) {
        return key == "x86_64-unknown-linux-musl";
    }
    if cfg!(all(target_arch = "aarch64", target_os = "linux")) {
        return (cfg!(target_env = "gnu") && key == "aarch64-unknown-linux-gnu")
            || (cfg!(target_env = "musl") && key == "aarch64-unknown-linux-musl");
    }
    if cfg!(all(
        target_arch = "x86_64",
        target_os = "windows",
        target_env = "msvc"
    )) {
        return key == "x86_64-pc-windows-msvc";
    }
    if cfg!(all(target_arch = "aarch64", target_os = "macos")) {
        return key == "aarch64-apple-darwin";
    }
    if cfg!(all(target_arch = "x86_64", target_os = "macos")) {
        return key == "x86_64-apple-darwin";
    }
    false
}

/// `path` relative to `root` when it lies at or below it with only named
/// segments left over. `starts_with`/`strip_prefix` alone accept a relative
/// `root` of `..` against `../..`, so an escaping declared path would read as
/// contained and a manifest above the root would be read (#19173).
fn below_root<'a>(path: &'a Path, root: &Path) -> Option<&'a Path> {
    let relative = path.strip_prefix(root).ok()?;
    relative
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
        .then_some(relative)
}

/// `path` with `.` dropped and `..` folded into its parent, without touching
/// the file system.
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                // Only a named segment folds: a retained leading `..` (a
                // relative analysis root such as `../..`) must not be
                // popped by the next `..` (#18935).
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else {
                    out.push(component);
                }
            }
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests;
