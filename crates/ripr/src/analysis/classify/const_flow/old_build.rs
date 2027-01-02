//! #21255: whether the names a test uses led to the changed constant's reader
//! before the diff too. With `pub use self::tw::scale;` rewritten to
//! `pub use self::rates::scale;` beside the constant, an unedited reader
//! answers a test that another function answered before, and the test may have
//! passed.
//!
//! The answer is the ordinary name lookup, asked of the old files with the new
//! tests in them. That index is wanted only for a diff that touches an import,
//! a module or an item a test of the constant may go through, and built only
//! by the first question that reads it (#23812). The kinds of item
//! `routes` passes over (`extern crate`, `macro_rules!`, types) need no look: the
//! lookup follows none of them to a reader today.
//!
//! #22119: a changed function asks the same thing in `turns_to`. With the same
//! re-export rewritten, a test of `scale` ran another function before the diff,
//! so it says nothing about the edit of this one.

use super::admission::{call_paths, enclosing, is_inert, test_calls_the_readers, tokens};
use crate::analysis::classify::call_identity::{integration_test_root, prime_call_identity_shapes};
use crate::analysis::classify::owner_pin::targeted_free_call_reaches_owner;
use crate::analysis::classify::related_tests::normalize_path;
use crate::analysis::classify::{EditedFiles, OwnerPinSyntax};
use crate::analysis::diff::{ChangedFile, reconstruct_old_source};
use crate::analysis::facts::DoctestSources;
use crate::analysis::facts::cfg_predicates::attributes_require_test;
use crate::analysis::facts::{FunctionContainer, FunctionSummary, RustIndex, TestSummary};
use crate::analysis::rust_index::build_analysis_index_from_loaded_files;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use crate::analysis::syntax::ra::has_test_attribute;
use crate::analysis::{cancellation, committed_source, seam_cache};
use ra_ap_syntax::{
    AstNode, SyntaxNode, ast,
    ast::{HasAttrs, HasName},
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// The diff's files, `None` when they are not all known, and the project they
/// belong to as it was before them.
#[derive(Clone, Debug, Default)]
pub(super) struct OldBuild {
    root: PathBuf,
    files: Arc<Option<Vec<ChangedFile>>>,
    deleted: Arc<Vec<PathBuf>>,
    /// Where each file the diff renames stood before, by its path now.
    old_paths: Arc<BTreeMap<PathBuf, PathBuf>>,
    primed: Arc<OnceLock<Primed>>,
}

#[derive(Debug)]
struct Primed {
    changed: Changed,
    /// Set when a test of a changed constant, or of a function in a changed
    /// file, may go through one of them. The index itself is built by the
    /// first question that reads it (#23812).
    old: Option<OldProject>,
}

impl Primed {
    /// The old project, for a question that is about to read it.
    ///
    /// A build that failed fails every probe that asks, not only the first:
    /// a later probe answered as if there were no old project would keep a
    /// test the old project rules out.
    fn old_project(&self) -> Option<&(RustIndex, OwnerPinSyntax)> {
        let old = self.old.as_ref()?;
        #[cfg(test)]
        count_old_project(&old.root, |counts| counts.2 += 1);
        match old.built.get_or_init(|| old.build()) {
            Ok(built) => built.as_ref(),
            Err(failure) => std::panic::resume_unwind(Box::new(failure.clone())),
        }
    }
}

/// The project before the diff: what `prime` read of it, and its index once
/// a question has asked for it.
///
/// The index is a second index of the whole workspace. `prime` used to build
/// it before any probe was queued; most runs that want it never read it, and
/// on a large workspace it held a third more memory for the whole of
/// classification. `prime` now keeps only what the build reads of the project
/// as it is (each file's shared text, the old text of the changed files, the
/// doc examples) and the thread context it would have built in. The first
/// question builds the index from those, so the answer is the one `prime`
/// would have built.
struct OldProject {
    root: PathBuf,
    /// Taken by the one build.
    inputs: Mutex<Option<OldInputs>>,
    context: BuildContext,
    /// `Err` when the build panicked or had no thread or pool to run on.
    built: OnceLock<Result<Option<(RustIndex, OwnerPinSyntax)>, String>>,
}

impl std::fmt::Debug for OldProject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OldProject")
            .field(
                "built",
                &self.built.get().map(|built| matches!(built, Ok(Some(_)))),
            )
            .finish_non_exhaustive()
    }
}

/// What a parallel pass captures of its thread before it hands work on, as
/// `prime` found it.
struct BuildContext {
    token: Option<cancellation::AnalysisCancellationToken>,
    overlay: Option<Arc<committed_source::CommittedSourceOverlay>>,
    cache_base_answers: seam_cache::CacheBaseAnswerScope,
}

/// The files of the old project, under the paths they had.
struct OldInputs {
    sources: Vec<(PathBuf, OldSource)>,
    doctests: DoctestSources,
}

enum OldSource {
    /// A file the diff leaves alone: the text the index holds, shared.
    Unchanged(Arc<str>),
    /// A changed file as it was, with the tests it has now.
    Edited(String),
}

impl OldProject {
    fn new(root: &Path, inputs: OldInputs) -> Self {
        #[cfg(test)]
        count_old_project(root, |counts| counts.0 += 1);
        Self {
            root: root.to_path_buf(),
            inputs: Mutex::new(Some(inputs)),
            context: BuildContext {
                token: cancellation::current_token(),
                overlay: committed_source::current_overlay(),
                cache_base_answers: seam_cache::current_cache_base_answer_scope(),
            },
            built: OnceLock::new(),
        }
    }

    /// Build the index for the first question that reads it.
    ///
    /// The asking thread is a classification worker. Building an index is
    /// parallel work, and a worker that waits for parallel work on its own
    /// pool takes a sibling probe meanwhile, which may ask for this same
    /// index. So the build runs on a thread and a pool of its own, with the
    /// stack and the scopes of a classification worker, and the asking
    /// thread only waits for it.
    fn build(&self) -> Result<Option<(RustIndex, OwnerPinSyntax)>, String> {
        let started = std::time::Instant::now();
        let inputs = match self.inputs.lock() {
            Ok(mut inputs) => inputs.take(),
            Err(_) => None,
        };
        let Some(inputs) = inputs else {
            return Err(
                "the old project's inputs were taken by a failed build; re-run the check"
                    .to_string(),
            );
        };
        let context = &self.context;
        let work = Mutex::new(Some(move || {
            cancellation::with_optional_token(context.token.as_ref(), || {
                committed_source::with_overlay(context.overlay.clone(), || {
                    build_old_index(&self.root, inputs)
                })
            })
        }));
        let on_own_pool = || {
            let _run_memo = crate::analysis::syntax::run_memo::enter();
            seam_cache::with_cache_base_answer_scope(&context.cache_base_answers, || {
                let worker = |thread: rayon::ThreadBuilder| {
                    let _run_memo = crate::analysis::syntax::run_memo::enter();
                    seam_cache::with_cache_base_answer_scope(&context.cache_base_answers, || {
                        thread.run()
                    });
                };
                let pool = rayon::ThreadPoolBuilder::new()
                    .stack_size(OLD_INDEX_STACK_BYTES)
                    .thread_name(|worker| format!("ripr-old-index-{worker}"));
                // No pool is a failed build: the shared pool's workers may
                // not have the stack these readers recurse on, and may be
                // the ones waiting for this answer.
                pool.build_scoped(worker, |pool| pool.install(|| run_once(&work)))
                    .map_err(|error| {
                        format!("no pool to index the project before the diff on: {error}; re-run the check once the host has threads to spare")
                    })
            })
        };
        let built = std::thread::scope(|threads| {
            let thread = std::thread::Builder::new()
                .name("ripr-old-index".to_string())
                .stack_size(OLD_INDEX_STACK_BYTES)
                .spawn_scoped(threads, on_own_pool);
            match thread {
                Ok(thread) => thread
                    .join()
                    .map_err(|payload| {
                        let said = payload
                            .downcast_ref::<String>()
                            .map(String::as_str)
                            .or_else(|| payload.downcast_ref::<&str>().copied())
                            .unwrap_or("no message");
                        format!("indexing the project before the diff panicked: {said}")
                    })
                    .and_then(|built| built),
                Err(error) => Err(format!(
                    "no thread to index the project before the diff on: {error}; re-run the check once the host has threads to spare"
                )),
            }
        });
        #[cfg(test)]
        if matches!(built, Ok(Some(_))) {
            count_old_project(&self.root, |counts| counts.1 += 1);
        }
        crate::analysis::resource_cost::trace_latency_phase(
            "old_project_index",
            match &built {
                Ok(Some(_)) => "built_on_first_read",
                Ok(None) => "first_read_not_built",
                Err(_) => "first_read_failed",
            },
            started.elapsed(),
        );
        built
    }
}

/// For each project root: how many runs wanted the old project, how many
/// built its index, and how many questions read it.
#[cfg(test)]
static OLD_PROJECTS: Mutex<BTreeMap<PathBuf, (usize, usize, usize)>> = Mutex::new(BTreeMap::new());

#[cfg(test)]
fn count_old_project(root: &Path, count: impl FnOnce(&mut (usize, usize, usize))) {
    if let Ok(mut projects) = OLD_PROJECTS.lock() {
        count(projects.entry(root.to_path_buf()).or_default());
    }
}

/// The project roots whose old-project build panics, for the test of a
/// build that fails.
#[cfg(test)]
static FAILING_BUILDS: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// Make the build of `root`'s old project panic from here on.
#[cfg(test)]
pub(in crate::analysis::classify) fn fail_old_project_build(root: &Path) {
    if let Ok(mut failing) = FAILING_BUILDS.lock() {
        failing.insert(root.to_path_buf());
    }
}

/// How many runs on `root` wanted the old project, and how many of them
/// built its index.
#[cfg(test)]
pub(in crate::analysis::classify) fn old_projects_wanted_and_built(root: &Path) -> (usize, usize) {
    let (wanted, built, _) = old_project_counts(root);
    (wanted, built)
}

/// How many questions on `root` read the old project.
#[cfg(test)]
pub(in crate::analysis::classify) fn old_project_reads(root: &Path) -> usize {
    old_project_counts(root).2
}

#[cfg(test)]
fn old_project_counts(root: &Path) -> (usize, usize, usize) {
    OLD_PROJECTS
        .lock()
        .ok()
        .and_then(|projects| projects.get(root).copied())
        .unwrap_or_default()
}

/// Run the work `slot` holds, if it still holds it.
fn run_once<T>(slot: &Mutex<Option<impl FnOnce() -> Option<T>>>) -> Option<T> {
    let work = slot.lock().ok()?.take()?;
    work()
}

/// The stack of a classification worker (`CLASSIFY_WORKER_STACK_BYTES` in
/// `language/rust`, which this module cannot name): the build scans the old
/// project with the readers classification recurses through.
const OLD_INDEX_STACK_BYTES: usize = 16 * 1024 * 1024;

/// What the diff gives otherwise than before, outside the tests.
#[derive(Debug, Default)]
struct Changed {
    /// The names, or [`ANY`].
    names: BTreeSet<String>,
    /// Each changed `use`: its file, the modules around it, and its name.
    imports: BTreeSet<(PathBuf, Vec<String>, String)>,
    /// The names that led to another item before: an item that is gone or now
    /// has another path or attribute, or a new one beside a glob import. A name
    /// that is only new led nowhere, so no test ran through it.
    turned: BTreeSet<String>,
    /// The name and the path of each import that goes through one of `turned`.
    imports_through: Vec<(String, Vec<String>)>,
    /// The folders of the packages whose library starts at another file now.
    moved_roots: Vec<PathBuf>,
}

impl OldBuild {
    pub(super) fn new(
        root: &Path,
        files: Option<Vec<ChangedFile>>,
        deleted: Vec<PathBuf>,
        old_paths: BTreeMap<PathBuf, PathBuf>,
    ) -> Self {
        Self {
            root: root.to_path_buf(),
            files: Arc::new(files),
            deleted: Arc::new(deleted),
            old_paths: Arc::new(old_paths),
            primed: Arc::default(),
        }
    }

    /// Where the file at `path` stood before the diff.
    fn old_path<'a>(&'a self, path: &'a Path) -> &'a Path {
        self.old_paths.get(path).map_or(path, PathBuf::as_path)
    }

    /// Read the old files, and keep what an index of the old project is built
    /// from when a function that mentions one of `constants` may have been
    /// reached otherwise. The first probe that asks builds it, on a pool of
    /// its own ([`OldProject::build`]).
    pub(super) fn prime(&self, constants: &[String], index: &RustIndex) {
        self.primed.get_or_init(|| {
            let started = std::time::Instant::now();
            // #23812: the old project's index is a second whole-workspace
            // index. The trace says whether this run may want one, and why.
            let report = |status: &str| {
                crate::analysis::resource_cost::trace_latency_phase(
                    "old_project_index",
                    status,
                    started.elapsed(),
                );
            };
            let known = self.files.as_deref();
            let Some((files, mut changed)) =
                known.and_then(|files| Some((files, changed_names(files, index)?)))
            else {
                report("not_read_diff_unknown");
                return Primed {
                    changed: Changed {
                        names: [ANY.to_string()].into(),
                        ..Changed::default()
                    },
                    old: None,
                };
            };
            changed.imports_through = imports_through(&changed.turned, index);
            changed.moved_roots = moved_library_roots(&self.root, files, &self.deleted, index);
            let mentions = |function: &FunctionSummary| {
                constants.iter().any(|name| function.body.contains(name))
            };
            let edited =
                |function: &FunctionSummary| files.iter().any(|file| file.path == function.file);
            let reason = if !constants.is_empty() && changed.names.contains(ANY) {
                Some("wanted_constant_any_name")
            } else if !constants.is_empty()
                && !changed.names.is_empty()
                && !changed.names.is_disjoint(&names_around(&mentions, index))
            {
                Some("wanted_constant_changed_name")
            } else if changed.turned.is_empty() {
                None
            } else if changed.turned.contains(ANY) {
                Some("wanted_turned_any_name")
            } else if !changed.imports_through.is_empty() {
                Some("wanted_turned_import")
            } else if !changed.turned.is_disjoint(&names_around(&edited, index)) {
                Some("wanted_turned_name_on_the_way")
            } else {
                None
            };
            let old = reason
                .and_then(|_| old_inputs(files, &self.old_paths, index))
                .map(|inputs| OldProject::new(&self.root, inputs));
            report(match (reason, &old) {
                (Some(reason), Some(_)) => reason,
                (Some(_), None) => "wanted_not_readable",
                (None, _) => "not_wanted",
            });
            Primed { changed, old }
        });
    }

    /// Whether each call of `test` that reaches one of `readers` reached it in
    /// the old project too.
    pub(super) fn leads_to(
        &self,
        test: &TestSummary,
        readers: &[&FunctionSummary],
        index: &RustIndex,
    ) -> bool {
        let Some(primed) = self.primed.get() else {
            return false;
        };
        let changed = &primed.changed;
        if changed.names.is_empty() {
            return true;
        }
        let Some(mut names) = names_in(test, index) else {
            return false;
        };
        names.insert(ANY.to_string());
        for reader in readers {
            names.extend(names_to(reader));
        }
        if names.is_disjoint(&changed.names) {
            return true;
        }
        if changed.imports_beside(test, &names, index) {
            return false;
        }
        let Some((old, syntax)) = primed.old_project() else {
            return false;
        };
        let tests = old.tests();
        let test = if index.doctest_source(test).is_some() {
            // `build_old_index` brings its text along: it is a crate of its own.
            test
        } else {
            let mut same = tests.iter().filter(|old| {
                old.file == self.old_path(&test.file)
                    && old.name == test.name
                    && old.body == test.body
            });
            let (Some(test), None) = (same.next(), same.next()) else {
                return false;
            };
            test
        };
        let functions = old.functions();
        let mut before = Vec::new();
        for reader in readers {
            let mut named = functions
                .iter()
                .filter(|old| old.file == self.old_path(&reader.file) && old.name == reader.name);
            let (Some(reader), None) = (named.next(), named.next()) else {
                return false;
            };
            before.push(reader);
        }
        test_calls_the_readers(test, &before, old, syntax)
    }

    /// Whether a call of `test` that reaches `owner` now led to another item
    /// before the diff. `syntax` belongs to `index`, the project as it is. A
    /// project that cannot be read as it was turns no call.
    pub(super) fn turns_to(
        &self,
        test: &TestSummary,
        owner: &FunctionSummary,
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> bool {
        let Some(primed) = self.primed.get() else {
            return false;
        };
        let changed = &primed.changed;
        if changed.turned.is_empty() && changed.moved_roots.is_empty()
            || !matches!(owner.item.container, FunctionContainer::Free)
        {
            return false;
        }
        let Some(prefixes) = call_paths(&test.body, &owner.name) else {
            return false;
        };
        let reaches_now = |prefix: &Option<String>| {
            targeted_free_call_reaches_owner(test, owner, prefix.as_deref(), index, syntax)
        };
        // The new root may bring every name by another way.
        let by_crate_name =
            index.doctest_source(test).is_some() || integration_test_root(index, &test.file);
        let own_root = |package: &PathBuf| by_crate_name && owner.file.starts_with(package);
        if changed.moved_roots.iter().any(own_root) {
            return prefixes.iter().any(reaches_now);
        }
        let mut names = names_to(owner);
        names.insert(ANY.to_string());
        names.extend(names_in(test, index).unwrap_or_default());
        for (name, path) in &changed.imports_through {
            if name == ANY || *name == owner.name || path.last() == Some(&owner.name) {
                names.extend(path.iter().cloned());
            }
        }
        if names.is_disjoint(&changed.turned) {
            return false;
        }
        // A test that spells the module of a renamed file by its new name could
        // not run on the old project, so what its call led to there is unknown.
        let old_file = self.old_path(&owner.file);
        let old_modules = module_path(old_file);
        let mut spelled = names_in(test, index).unwrap_or_default();
        spelled
            .extend((prefixes.iter().flatten()).flat_map(|prefix| prefix.split("::").map(plain)));
        if module_path(&owner.file)
            .iter()
            .any(|module| !old_modules.contains(module) && spelled.contains(module))
        {
            return false;
        }
        let Some((old, old_syntax)) = primed.old_project() else {
            return false;
        };
        let tests = old.tests();
        let old_test = if index.doctest_source(test).is_some() {
            test
        } else {
            let mut same = tests.iter().filter(|old| {
                old.file == self.old_path(&test.file)
                    && old.name == test.name
                    && old.body == test.body
            });
            let (Some(test), None) = (same.next(), same.next()) else {
                return false;
            };
            test
        };
        let functions = old.functions();
        let mut named = functions
            .iter()
            .filter(|old| old.file == old_file && old.name == owner.name);
        let (Some(old_owner), None) = (named.next(), named.next()) else {
            return false;
        };
        prefixes.iter().any(|prefix| {
            reaches_now(prefix)
                && !targeted_free_call_reaches_owner(
                    old_test,
                    old_owner,
                    prefix.as_deref(),
                    old,
                    old_syntax,
                )
        })
    }
}

impl Changed {
    /// Whether an import of one of `names`, or a glob, changed in the module of
    /// `test` or in one around it, which `use super::name` goes through. A test
    /// in a test-only module is in the old project with the imports it has now;
    /// any other has the old ones beside it, which is not what it says today.
    fn imports_beside(
        &self,
        test: &TestSummary,
        names: &BTreeSet<String>,
        index: &RustIndex,
    ) -> bool {
        if index.doctest_source(test).is_some()
            || !self.imports.iter().any(|(file, _, _)| *file == test.file)
        {
            return false;
        }
        let Some(source) = index
            .files()
            .get(&test.file)
            .and_then(|facts| parse_clean_source_file_memoized(&facts.source))
        else {
            return true;
        };
        source
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Fn::cast)
            .filter(|function| {
                function
                    .name()
                    .is_some_and(|name| name.text() == test.name.as_str())
                    && function.attrs().next().is_some()
                    && !stands_in_a_test_only_module(function.syntax())
            })
            .any(|function| {
                let around = enclosing(function.syntax());
                self.imports.iter().any(|(file, modules, name)| {
                    *file == test.file && around.ends_with(modules) && names.contains(name)
                })
            })
    }
}

/// The names on the way from any test to a function that `wanted` picks.
fn names_around(wanted: &dyn Fn(&FunctionSummary) -> bool, index: &RustIndex) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut readers = BTreeSet::new();
    for function in index.functions().iter() {
        if wanted(function) {
            names.extend(names_to(function));
            readers.insert(function.name.clone());
        }
    }
    let mut seen = BTreeSet::new();
    for test in index.tests().iter() {
        if readers.iter().any(|name| test.body.contains(name))
            && (index.doctest_source(test).is_some() || seen.insert(&test.file))
        {
            names.extend(names_in(test, index).unwrap_or_default());
        }
    }
    names
}

/// The names that the paths of the source `test` stands in go through.
fn names_in(test: &TestSummary, index: &RustIndex) -> Option<BTreeSet<String>> {
    match index.doctest_source(test) {
        Some(source) => qualifiers(source),
        None => qualifiers(&index.files().get(&test.file)?.source),
    }
}

/// The name and the path of each import that goes through one of `turned`.
fn imports_through(turned: &BTreeSet<String>, index: &RustIndex) -> Vec<(String, Vec<String>)> {
    let mut found = Vec::new();
    if turned.is_empty() {
        return found;
    }
    for (_, facts) in index.files().iter() {
        if !turned.iter().any(|name| facts.source.contains(name)) {
            continue;
        }
        for route in routes(&facts.source).into_iter().flatten() {
            let Some(path) = route.item.strip_prefix("use ") else {
                continue;
            };
            let path: Vec<String> = path.split("::").map(plain).collect();
            if path.iter().any(|name| turned.contains(name)) {
                found.push((plain(&route.name), path));
            }
        }
    }
    found
}

/// The name of `function` and of the modules its file stands for.
fn names_to(function: &FunctionSummary) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = module_path(&function.file).into_iter().collect();
    names.insert(plain(&function.name));
    names
}

/// Stands for every name: a glob import or a macro call may give any.
const ANY: &str = "*";

fn plain(name: impl AsRef<str>) -> String {
    name.as_ref().trim_start_matches("r#").to_string()
}

/// The modules a file path spells below its source root, the crate's own root
/// file as none.
fn module_path(file: &Path) -> Vec<String> {
    let path = normalize_path(file);
    let path = path.trim_end_matches(".rs");
    let below = path.rsplit_once("src/").map_or(path, |(_, below)| below);
    let mut modules: Vec<String> = below.split('/').map(plain).collect();
    if matches!(
        modules.last().map(String::as_str),
        Some("lib" | "main" | "mod")
    ) {
        modules.pop();
    }
    modules
}

/// What stands before a `::` in the paths of `source`.
fn qualifiers(source: &str) -> Option<BTreeSet<String>> {
    let parse = parse_clean_source_file_memoized(source)?;
    let root = parse.tree();
    Some(
        root.syntax()
            .descendants()
            .filter_map(ast::Path::cast)
            .filter(|path| {
                path.syntax().parent().is_some_and(|around| {
                    ast::Path::can_cast(around.kind())
                        || ast::UseTree::cast(around).is_some_and(|tree| {
                            tree.use_tree_list().is_some() || tree.star_token().is_some()
                        })
                })
            })
            .filter_map(|path| Some(plain(path.segment()?.name_ref()?.text())))
            .collect(),
    )
}

/// Whether `file` is in no build but that of the tests: an integration test, or
/// a file with a test-only gate, at its `mod`, of its own or of a file that
/// mounts it. A name such as `load_test.rs` says nothing.
fn is_test_only(file: &Path, index: &RustIndex) -> bool {
    let gates_itself = |file: &Path| {
        index
            .files()
            .get(file)
            .and_then(|facts| parse_clean_source_file_memoized(&facts.source))
            .is_some_and(|parse| is_gated(parse.tree().syntax()))
    };
    integration_test_root(index, file)
        || gates_itself(file)
        || index.files().get(file).is_some_and(|facts| {
            let mounts = &facts.role_provenance;
            mounts.earliest_unresolved_reason.is_none()
                && mounts
                    .edges
                    .iter()
                    .any(|edge| edge.requires_test || gates_itself(&edge.parent))
        })
}

/// The changed files that are product code, with their old text.
fn old_sources(files: &[ChangedFile], index: &RustIndex) -> Option<BTreeMap<PathBuf, String>> {
    let mut old = BTreeMap::new();
    for file in files {
        // A fixture or a template is no file of the build.
        let Some(facts) = index.files().get(&file.path) else {
            continue;
        };
        if !is_test_only(&file.path, index) {
            old.insert(
                file.path.clone(),
                reconstruct_old_source(&facts.source, file)?,
            );
        }
    }
    Some(old)
}

/// The names that a changed file gives by another item than before. A module or
/// an import that is gone stands for every name, since a `use` in any file may
/// have gone through it. So does one that is new beside a glob import, which may
/// have given its name before.
fn changed_names(files: &[ChangedFile], index: &RustIndex) -> Option<Changed> {
    let mut changed = Changed::default();
    let sources = old_sources(files, index)?;
    let mut own_modules = BTreeMap::new();
    for (path, before) in &sources {
        let source = &index.files().get(path)?.source;
        // The assertion that holds today may have been another one.
        if !std_macros_of(before).is_subset(&std_macros_of(source))
            || before.trim().is_empty() && brought_macros_before(path, &sources, index)
        {
            return None;
        }
        let (Some(old), Some(new)) = (routes(before), routes(source)) else {
            // Outside `src` it is as good as a fixture.
            if path.components().any(|part| part.as_os_str() == "src") {
                return None;
            }
            continue;
        };
        for route in old.symmetric_difference(&new) {
            // No test calls a type through a `use` of the type, and none calls
            // the standard library to reach the workspace.
            if is_standard(&route.item, &mut own_modules, index) {
                continue;
            }
            let led_on = route.item.starts_with("mod")
                || route.item.starts_with("use")
                    && route.name.starts_with(|ch: char| !ch.is_uppercase());
            let beside_glob = || {
                let mut known = old.iter().chain(&new);
                known.any(|other| other.name == ANY && other.modules == route.modules)
            };
            if route.item.starts_with("use") {
                let import = (path.clone(), route.modules.clone(), route.name.clone());
                changed.imports.insert(import);
            }
            let moved = led_on && (old.contains(route) || beside_glob());
            if old.contains(route) || beside_glob() {
                changed.turned.insert(route.name.clone());
            }
            changed.names.insert(if moved {
                ANY.to_string()
            } else {
                route.name.clone()
            });
        }
    }
    Some(changed)
}

/// The folders of the packages whose library starts at another file than before.
/// Not one the diff adds, and not one whose first file was only renamed.
fn moved_library_roots(
    root: &Path,
    files: &[ChangedFile],
    deleted: &[PathBuf],
    index: &RustIndex,
) -> Vec<PathBuf> {
    let mut moved = Vec::new();
    for file in files {
        if file
            .path
            .file_name()
            .is_none_or(|name| name != "Cargo.toml")
        {
            continue;
        }
        let Some(package) = file.path.parent() else {
            continue;
        };
        let roots = committed_source::read_source_bytes(root, &file.path)
            .ok()
            .flatten()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|after| {
                let before = reconstruct_old_source(&after, file)?;
                Some((library_root(&before)?, library_root(&after)?))
            });
        let Some((before, after)) = roots else {
            continue;
        };
        let before = package.join(before);
        if before != package.join(after)
            && (index.files().get(&before).is_some() || deleted.contains(&before))
        {
            moved.push(package.to_path_buf());
        }
    }
    moved
}

/// The file the library of the package `manifest` describes starts at, when it
/// says so or names a package. Cargo takes `src/lib.rs` by itself.
fn library_root(manifest: &str) -> Option<String> {
    let manifest = toml::from_str::<toml::Value>(manifest).ok()?;
    let named = manifest
        .get("lib")
        .and_then(|library| library.get("path"))
        .and_then(toml::Value::as_str);
    match named {
        Some(path) => Some(path.to_string()),
        None => manifest
            .get("package")
            .is_some()
            .then(|| "src/lib.rs".to_string()),
    }
}

/// Whether the project had a `#[macro_use]` module of the name that the new file
/// `path` stands for. The file it had then is gone, with what it brought.
fn brought_macros_before(
    path: &Path,
    sources: &BTreeMap<PathBuf, String>,
    index: &RustIndex,
) -> bool {
    let Some(name) = module_path(path).pop() else {
        return false;
    };
    let ending = format!(" mod {name}");
    index.files().iter().any(|(file, facts)| {
        let before = sources.get(file).map_or(&*facts.source, String::as_str);
        before.contains("macro_use")
            && std_macros_of(before)
                .iter()
                .any(|item| item.replace("r#", "").ends_with(&ending))
    })
}

/// The macros and imports of `source`, outside its tests, with the name of a
/// standard macro that decides whether an assertion holds. A `#[macro_use]`
/// module or crate may bring one, so it counts by its name and attributes.
fn std_macros_of(source: &str) -> BTreeSet<String> {
    let Some(parse) = parse_clean_source_file_memoized(source) else {
        return BTreeSet::new();
    };
    let decides = |name: &str| {
        let name = name.trim_start_matches("r#");
        matches!(name, "assert" | "assert_eq" | "assert_ne" | "format")
    };
    let brings = |item: &dyn HasAttrs, name: String| {
        let attributes: Vec<String> = item
            .attrs()
            .filter(|attribute| !is_inert(attribute))
            .map(|attribute| tokens(attribute.syntax()).join(" "))
            .collect();
        attributes
            .iter()
            .any(|attribute| attribute.contains("macro_use"))
            .then(|| format!("{} {name}", attributes.join(" ")))
    };
    let given = |node: SyntaxNode| {
        if let Some(module) = ast::Module::cast(node.clone()) {
            return brings(&module, format!("mod {}", module.name()?.text()));
        }
        if let Some(import) = ast::ExternCrate::cast(node.clone()) {
            return brings(
                &import,
                format!("extern crate {}", import.name_ref()?.text()),
            );
        }
        let decisive = if let Some(rules) = ast::MacroRules::cast(node.clone()) {
            decides(rules.name()?.text())
        } else {
            let tree = ast::UseTree::cast(node.clone())?;
            if tree.use_tree_list().is_some() || tree.star_token().is_some() {
                return None;
            }
            match tree.rename() {
                Some(rename) => decides(rename.name()?.text()),
                // Modules and functions are called `format` too.
                None => {
                    let name = tree.path()?.segment()?.name_ref()?;
                    name.text() != "format" && decides(name.text())
                }
            }
        };
        decisive.then(|| tokens(&node).join(" "))
    };
    let root = parse.tree();
    root.syntax()
        .descendants()
        .filter_map(|node| Some((given(node.clone())?, node)))
        .filter(|(_, node)| !node.ancestors().any(|around| is_gated(&around)))
        .map(|(item, _)| item)
        .collect()
}

/// Whether `item` is a `use` of the standard library. A module of the
/// workspace may have the name of one of its crates; `own_modules` keeps the
/// answer for each.
fn is_standard(item: &str, own_modules: &mut BTreeMap<String, bool>, index: &RustIndex) -> bool {
    let Some(path) = item.strip_prefix("use ") else {
        return false;
    };
    let root = path.trim_start_matches("::").split("::").next();
    root.filter(|root| matches!(*root, "std" | "core" | "alloc"))
        .is_some_and(|root| {
            !*own_modules.entry(root.to_string()).or_insert_with(|| {
                let modules = [format!("mod {root}"), format!("mod r#{root}")];
                let mut files = index.files().iter();
                files.any(|(_, facts)| modules.iter().any(|name| facts.source.contains(name)))
            })
        })
}

/// What the index of the project before the diff is built from, read while
/// the project as it is stands: the files with the tests they have after the
/// diff, and the doc examples.
fn old_inputs(
    files: &[ChangedFile],
    old_paths: &BTreeMap<PathBuf, PathBuf>,
    index: &RustIndex,
) -> Option<OldInputs> {
    let old = old_sources(files, index)?;
    let mut sources = Vec::new();
    for (path, facts) in index.files().iter() {
        let source = match old.get(path) {
            // The diff adds the file.
            Some(before) if before.trim().is_empty() => continue,
            Some(before) => OldSource::Edited(
                with_tests_of(before, &facts.source).unwrap_or_else(|| before.clone()),
            ),
            None => OldSource::Unchanged(Arc::clone(&facts.source)),
        };
        let path = old_paths.get(path).unwrap_or(path);
        sources.push((path.clone(), source));
    }
    Some(OldInputs {
        sources,
        doctests: index.doctest_sources(),
    })
}

/// The project before the diff, with the tests it has after it.
fn build_old_index(root: &Path, inputs: OldInputs) -> Option<(RustIndex, OwnerPinSyntax)> {
    #[cfg(test)]
    if FAILING_BUILDS
        .lock()
        .is_ok_and(|failing| failing.contains(root))
    {
        std::panic::resume_unwind(Box::new("a test fails this build".to_string()));
    }
    let sources = inputs
        .sources
        .into_iter()
        .map(|(path, source)| {
            let bytes = match source {
                OldSource::Unchanged(text) => text.as_bytes().to_vec(),
                OldSource::Edited(text) => text.into_bytes(),
            };
            (path, bytes)
        })
        .collect::<Vec<_>>();
    let mut old = build_analysis_index_from_loaded_files(root, &sources, &[])
        .ok()?
        .index;
    old.adopt_doctests(inputs.doctests);
    // Nothing is edited in the old project, so a followed name counts there.
    let syntax = OwnerPinSyntax::default().with_edited_files(EditedFiles::none());
    syntax.prime_workspace_macro_scan(&old);
    prime_call_identity_shapes(&old);
    Some((old, syntax))
}

/// `before` with the tests of `after` in place of its own, each in the module
/// it stands in. A test in a module that `before` lacks is left out.
fn with_tests_of(before: &str, after: &str) -> Option<String> {
    let old = parse_clean_source_file_memoized(before)?.tree();
    let new = parse_clean_source_file_memoized(after)?.tree();
    // Where the text of `before` changes: a removed range, or a place to add.
    let mut edits: Vec<(usize, usize, String)> = tests_in(old.syntax())
        .iter()
        .map(|item| {
            let range = item.text_range();
            (range.start().into(), range.end().into(), String::new())
        })
        .collect();
    for item in tests_in(new.syntax()) {
        let place = enclosing(&item);
        let end = if let Some((module_name, around)) = place.split_first() {
            let mut modules = old
                .syntax()
                .descendants()
                .filter_map(ast::Module::cast)
                .filter(|module| {
                    module
                        .name()
                        .is_some_and(|name| name.text() == *module_name)
                        && enclosing(module.syntax()) == around
                })
                .filter_map(|module| module.item_list()?.syntax().last_token());
            match (modules.next(), modules.next()) {
                (Some(brace), None) => brace.text_range().start().into(),
                _ => continue,
            }
        } else {
            before.len()
        };
        edits.push((end, end, format!("\n{}\n", item.text())));
    }
    // Stable, so the tests of one module keep their order.
    edits.sort_by_key(|(start, end, _)| (*start, *end));
    let mut text = String::new();
    let mut at = 0;
    for (start, end, added) in edits {
        // A module that is a test itself is gone with all it holds.
        if start < at {
            continue;
        }
        text.push_str(before.get(at..start)?);
        text.push_str(&added);
        at = end;
    }
    text.push_str(before.get(at..)?);
    Some(text)
}

/// Whether `item` stands in no body, `impl` or trait.
fn stands_in_a_module(item: &SyntaxNode) -> bool {
    item.parent().is_some_and(|around| {
        ast::ItemList::can_cast(around.kind()) || ast::SourceFile::can_cast(around.kind())
    })
}

/// Whether `item` is gated on a test build before it or, for a module or a
/// file, inside it.
fn is_gated(item: &SyntaxNode) -> bool {
    let body = ast::Module::cast(item.clone()).and_then(|module| module.item_list());
    let inner = body.iter().flat_map(|body| body.syntax().children());
    let attributes = item.children().chain(inner).filter_map(ast::Attr::cast);
    attributes_require_test(attributes.map(|attribute| attribute.syntax().text().to_string()))
}

/// Whether a module around `item` is gated on a test build. A gate of the item
/// itself leaves the imports beside it in every build.
fn stands_in_a_test_only_module(item: &SyntaxNode) -> bool {
    item.ancestors().skip(1).any(|around| is_gated(&around))
}

/// The outermost items under `file` that only a test build has.
fn tests_in(file: &SyntaxNode) -> Vec<SyntaxNode> {
    let mut found: Vec<SyntaxNode> = Vec::new();
    for item in file.descendants().filter_map(ast::Item::cast) {
        let node = item.syntax();
        let inside = |outer: &SyntaxNode| outer.text_range().contains_range(node.text_range());
        if !stands_in_a_module(node) || found.last().is_some_and(inside) {
            continue;
        }
        if is_gated(node)
            || matches!(&item, ast::Item::Fn(function) if has_test_attribute(function))
        {
            found.push(node.clone());
        }
    }
    found
}

/// One way a module gives a name: a declaration or one leaf of a `use`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Route {
    name: String,
    /// The keyword of the item and the path of a `use`, or the text of a
    /// macro call.
    item: String,
    modules: Vec<String>,
    /// Those of the item and of all around it.
    attributes: Vec<String>,
}

/// The names each module of `source` gives outside test-only items.
fn routes(source: &str) -> Option<BTreeSet<Route>> {
    let parse = parse_clean_source_file_memoized(source)?;
    let root = parse.tree();
    let mut found = BTreeSet::new();
    for item in root.syntax().descendants().filter_map(ast::Item::cast) {
        let node = item.syntax();
        // An item of a body, or a macro in an expression, names nothing outside.
        if !stands_in_a_module(node) {
            continue;
        }
        let attributes: Vec<ast::Attr> = node
            .ancestors()
            .flat_map(|around| {
                around
                    .children()
                    .filter_map(ast::Attr::cast)
                    .collect::<Vec<_>>()
            })
            .collect();
        let text = |attribute: &ast::Attr| attribute.syntax().text().to_string();
        if attributes_require_test(attributes.iter().map(text)) {
            continue;
        }
        let modules = enclosing(node);
        let attributes: Vec<String> = attributes
            .iter()
            .filter(|attribute| !is_inert(attribute) && !is_header(attribute))
            .map(text)
            .collect();
        let mut give = |name: String, item: String| {
            found.insert(Route {
                name,
                item,
                modules: modules.clone(),
                attributes: attributes.clone(),
            });
        };
        let mut declare = |name: Option<ast::Name>, item: &str| {
            if let Some(name) = name {
                give(plain(name.text()), item.to_string());
            }
        };
        match &item {
            // A body that moves to a file may give other names there.
            ast::Item::Module(module) => {
                let item = module.item_list().map_or("mod", |_| "mod {}");
                declare(module.name(), item);
            }
            ast::Item::Fn(function) => declare(function.name(), "fn"),
            ast::Item::Const(constant) => declare(constant.name(), "const"),
            ast::Item::Static(value) => declare(value.name(), "static"),
            ast::Item::Use(import) => {
                for leaf in leaves(&import.use_tree()?, "")? {
                    give(leaf.name, format!("use {}", leaf.path));
                }
            }
            // `thread_local!` and `lazy_static!` declare no function.
            ast::Item::MacroCall(call) => {
                let called = call.path().and_then(|path| path.segment());
                let called = called.and_then(|name| Some(plain(name.name_ref()?.text())));
                if !matches!(called.as_deref(), Some("thread_local" | "lazy_static")) {
                    give(ANY.to_string(), tokens(call.syntax()).join(" "));
                }
            }
            _ => {}
        }
    }
    Some(found)
}

/// An attribute of the whole file that leaves the file in every build.
fn is_header(attribute: &ast::Attr) -> bool {
    attribute
        .syntax()
        .parent()
        .is_some_and(|file| ast::SourceFile::can_cast(file.kind()))
        && match attribute.meta() {
            Some(ast::Meta::CfgMeta(_)) => false,
            Some(ast::Meta::CfgAttrMeta(adds)) => !adds
                .metas()
                .any(|meta| matches!(meta, ast::Meta::CfgMeta(_))),
            _ => true,
        }
}

struct Leaf {
    name: String,
    path: String,
}

/// The names one `use` tree brings, under `prefix`.
fn leaves(tree: &ast::UseTree, prefix: &str) -> Option<Vec<Leaf>> {
    let own = tree.path().map(|path| {
        path.syntax()
            .text()
            .to_string()
            .split_whitespace()
            .collect::<String>()
    });
    let path = [Some(prefix.to_string()), own]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("::");
    if let Some(list) = tree.use_tree_list() {
        let mut found = Vec::new();
        for tree in list.use_trees() {
            found.extend(leaves(&tree, &path)?);
        }
        return Some(found);
    }
    if tree.star_token().is_some() {
        return Some(vec![Leaf {
            name: ANY.to_string(),
            path,
        }]);
    }
    let path = path.trim_end_matches("::self").to_string();
    let name = match tree.rename() {
        Some(rename) => match rename.name() {
            Some(name) => plain(name.text()),
            None => return Some(Vec::new()),
        },
        None => plain(path.rsplit("::").next()?),
    };
    Some(vec![Leaf { name, path }])
}

#[cfg(test)]
mod tests;
